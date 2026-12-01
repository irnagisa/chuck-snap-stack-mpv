// 再生中に変換 (ffmpeg) を休ませる。設定 `transcode_during_playback` に従い、
// mpv が再生しているあいだ ffmpeg に SIGSTOP / SIGCONT を送る

use std::process::Child;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tauri::Emitter;

use super::settings::{SharedAppSettings, TranscodeDuringPlayback};

/// 状態を見直す間隔
const TICK: Duration = Duration::from_millis(100);
/// 控えめ (Throttle) のときの 1 周期。前半は動かし、後半は止める
const THROTTLE_PERIOD_MS: u128 = 1000;
const THROTTLE_RUN_MS: u128 = 500;

/// ffmpeg を止めておくべきか。`elapsed_ms` は見張りを始めてからの時間 (Throttle の周期に使う)
fn should_stop(policy: TranscodeDuringPlayback, playing: bool, elapsed_ms: u128) -> bool {
    match policy {
        _ if !playing => false,
        TranscodeDuringPlayback::Continue => false,
        TranscodeDuringPlayback::Pause => true,
        TranscodeDuringPlayback::Throttle => elapsed_ms % THROTTLE_PERIOD_MS >= THROTTLE_RUN_MS,
    }
}

/// 実行中の ffmpeg を見張り、再生中は設定に従って止める。drop すると止めていた ffmpeg を動かして見張りを終える。
///
/// シグナルは `child` の枠に Child が入っているあいだだけ送る。枠から取り出した (= wait する) あとの
/// pid は別のプロセスに使い回され得るため。
pub(super) struct PlaybackGovernor {
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl PlaybackGovernor {
    pub(super) fn start(
        app: tauri::AppHandle,
        child: Arc<Mutex<Option<Child>>>,
        playing: Arc<AtomicBool>,
        settings: SharedAppSettings,
        cancel: Arc<AtomicBool>,
    ) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let handle = cfg!(unix).then(|| {
            let stop = Arc::clone(&stop);
            std::thread::spawn(move || watch(app, child, playing, settings, cancel, stop))
        });
        Self { stop, handle }
    }
}

impl Drop for PlaybackGovernor {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn watch(
    app: tauri::AppHandle,
    child: Arc<Mutex<Option<Child>>>,
    playing: Arc<AtomicBool>,
    settings: SharedAppSettings,
    cancel: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
) {
    let started = Instant::now();
    let mut stopped = false;
    // 「再生中のため止めている」をフロントエンドに知らせた状態 (Pause のときだけ)
    let mut held = false;
    loop {
        // キャンセル時も動かす。止めたままだと進み具合の出力が来ず、読む側がキャンセルに気づけない
        if stop.load(Ordering::SeqCst) || cancel.load(Ordering::SeqCst) {
            if stopped {
                send_signal(&child, Signal::Cont);
            }
            break;
        }
        let policy = settings.lock().map(|s| s.transcode_during_playback).unwrap_or_default();
        let is_playing = playing.load(Ordering::Acquire);
        let want = should_stop(policy, is_playing, started.elapsed().as_millis());
        if want != stopped && send_signal(&child, if want { Signal::Stop } else { Signal::Cont }) {
            stopped = want;
        }
        let now_held = stopped && policy == TranscodeDuringPlayback::Pause;
        if now_held != held {
            held = now_held;
            let _ = app.emit("transcode://held", held);
        }
        std::thread::sleep(TICK);
    }
    if held {
        let _ = app.emit("transcode://held", false);
    }
}

#[derive(Clone, Copy)]
enum Signal {
    Stop,
    Cont,
}

/// 枠にいる ffmpeg にシグナルを送る。送れたら true
#[cfg(unix)]
fn send_signal(child: &Mutex<Option<Child>>, signal: Signal) -> bool {
    let Ok(slot) = child.lock() else { return false };
    let Some(child) = slot.as_ref() else { return false };
    let Ok(pid) = libc::pid_t::try_from(child.id()) else { return false };
    let sig = match signal {
        Signal::Stop => libc::SIGSTOP,
        Signal::Cont => libc::SIGCONT,
    };
    // SAFETY: kill は引数を読むだけ。pid は wait していない子プロセスなので別のプロセスを指さない
    unsafe { libc::kill(pid, sig) == 0 }
}

#[cfg(not(unix))]
fn send_signal(_child: &Mutex<Option<Child>>, _signal: Signal) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    use TranscodeDuringPlayback::*;

    #[test]
    fn never_stops_when_not_playing() {
        for policy in [Continue, Throttle, Pause] {
            for ms in [0, 250, 600, 999] {
                assert!(!should_stop(policy, false, ms), "{policy:?} {ms}");
            }
        }
    }

    #[test]
    fn continue_keeps_running_during_playback() {
        assert!(!should_stop(Continue, true, 0));
        assert!(!should_stop(Continue, true, 700));
    }

    #[test]
    fn pause_stops_during_playback() {
        assert!(should_stop(Pause, true, 0));
        assert!(should_stop(Pause, true, 700));
    }

    #[test]
    fn throttle_runs_half_of_each_period() {
        assert!(!should_stop(Throttle, true, 0));
        assert!(!should_stop(Throttle, true, 499));
        assert!(should_stop(Throttle, true, 500));
        assert!(should_stop(Throttle, true, 999));
        assert!(!should_stop(Throttle, true, 1000));
        assert!(should_stop(Throttle, true, 1600));
    }

    #[cfg(unix)]
    #[test]
    fn signals_only_a_child_still_in_the_slot() {
        use std::process::Command;
        let slot = Mutex::new(Some(Command::new("sleep").arg("5").spawn().unwrap()));
        assert!(send_signal(&slot, Signal::Stop));
        assert!(send_signal(&slot, Signal::Cont));
        let mut child = slot.lock().unwrap().take().unwrap();
        child.kill().unwrap();
        child.wait().unwrap();
        // 取り出したあとは送らない
        assert!(!send_signal(&slot, Signal::Stop));
    }
}
