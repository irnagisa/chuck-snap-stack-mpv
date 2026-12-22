// mpv プロセス管理・IPC コマンド

use std::{
    io::{BufRead, BufReader, Write},
    process::{Child, Command, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

/// mpv を起動してから IPC ソケットができるまで待つ長さ。重い処理の最中は起動に数秒かかる
const STARTUP_TIMEOUT: Duration = Duration::from_secs(15);
/// IPC の接続が切れても mpv が動いていれば繋ぎ直す。短い間に切れ続けたらこの回数で諦める
const RECONNECT_ATTEMPTS: u32 = 5;
/// 1 回の繋ぎ直しで接続を試し続ける長さ
const RECONNECT_WINDOW: Duration = Duration::from_secs(5);
/// これより長く繋がっていた接続が切れたときは、繋ぎ直しの残り回数を元に戻す
const STABLE_CONNECTION: Duration = Duration::from_secs(30);
/// 送信が詰まったときに諦めるまでの長さ (mpv が固まっていても呼び出し側を止め続けない)
#[cfg_attr(not(unix), allow(dead_code))]
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);
/// 送信に失敗したとき、繋ぎ直した新しい接続ができるのを待つ長さ
const RESEND_WAIT: Duration = Duration::from_secs(2);

#[cfg(unix)]
use std::os::unix::net::UnixStream;

/// プラットフォーム別の IPC ストリーム型。
/// Unix: UnixStream (UNIX ドメインソケット)
/// Windows: File (Named Pipe を File として開く)
#[cfg(unix)]
type IpcStream = UnixStream;
#[cfg(windows)]
type IpcStream = std::fs::File;

use serde_json::{json, Value};
use tauri::{Emitter, Manager};

use super::loudness;
use super::settings::SharedAppSettings;
use crate::db::DbState;

/// プロセス固有の IPC ソケットパスを返す (Unix)。
/// オーナーのみアクセス可能な専用ディレクトリ (0700) を作成し、
/// その中にソケットを配置することで他プロセスからの盗聴・改ざんを防ぐ。
#[cfg(unix)]
fn mpv_socket_path() -> String {
    use std::sync::OnceLock;
    static SOCKET_PATH: OnceLock<String> = OnceLock::new();
    SOCKET_PATH
        .get_or_init(|| {
            let token: u64 = rand::random();
            let tmpdir = std::env::var("TMPDIR")
                .unwrap_or_else(|_| std::env::temp_dir().to_string_lossy().into_owned());
            let sock_dir = format!(
                "{}/mpv-chuck-{}-{token:016x}",
                tmpdir.trim_end_matches('/'),
                std::process::id()
            );
            // オーナー専用ディレクトリ (0700) を作成して他ユーザーからアクセス不可にする
            {
                let _ = std::fs::create_dir_all(&sock_dir);
                use std::os::unix::fs::PermissionsExt;
                let _ = std::fs::set_permissions(
                    &sock_dir,
                    std::fs::Permissions::from_mode(0o700),
                );
            }
            format!("{sock_dir}/mpv.sock")
        })
        .clone()
}

/// プロセス固有の Named Pipe パスを返す (Windows)。
/// Named Pipe は接続を閉じると自動消滅するためファイル削除不要。
#[cfg(windows)]
fn mpv_socket_path() -> String {
    use std::sync::OnceLock;
    static PIPE_PATH: OnceLock<String> = OnceLock::new();
    PIPE_PATH
        .get_or_init(|| {
            let token: u64 = rand::random();
            format!(r"\\.\pipe\mpv-chuck-{}-{:016x}", std::process::id(), token)
        })
        .clone()
}

/// mpv の --input-ipc-server に渡す文字列を返す。
/// Unix: ソケットファイルの絶対パスをそのまま渡す。
/// Windows: mpv は内部で \\.\pipe\ プレフィックスを自動付加するため、
///          名前部分のみ渡してプレフィックスの二重付与を防ぐ。
fn mpv_ipc_arg() -> String {
    #[cfg(unix)]
    {
        mpv_socket_path()
    }
    #[cfg(windows)]
    {
        let path = mpv_socket_path();
        path.strip_prefix(r"\\.\pipe\")
            .unwrap_or(&path)
            .to_string()
    }
}

/// IPC エンドポイントが利用可能かどうかを確認する。
/// Unix: ソケットファイルの存在確認。
/// Windows: Named Pipe への接続試行で確認。
fn ipc_ready() -> bool {
    #[cfg(unix)]
    {
        std::path::Path::new(&mpv_socket_path()).exists()
    }
    #[cfg(windows)]
    {
        std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(mpv_socket_path())
            .is_ok()
    }
}

/// IPC エンドポイントに接続し IpcStream を返す。
#[cfg(unix)]
fn connect_ipc() -> Result<IpcStream, String> {
    UnixStream::connect(mpv_socket_path()).map_err(|e| format!("IPC 接続失敗: {e}"))
}

#[cfg(windows)]
fn connect_ipc() -> Result<IpcStream, String> {
    std::fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(mpv_socket_path())
        .map_err(|e| format!("IPC 接続失敗: {e}"))
}

/// 接続できるまで `timeout` の間だけ試し直す。
/// ソケットのファイルができてから mpv が接続を受け付けるまでの間や、重くて応答が遅れたときに 1 回で諦めない
fn connect_ipc_retry(timeout: Duration) -> Result<IpcStream, String> {
    let deadline = Instant::now() + timeout;
    loop {
        match connect_ipc() {
            Ok(stream) => return Ok(stream),
            Err(e) if Instant::now() >= deadline => return Err(e),
            Err(_) => std::thread::sleep(Duration::from_millis(100)),
        }
    }
}

// ----- 共有状態 -----

pub struct MpvState {
    process: Option<Child>,
    /// モニタ/リーダースレッドの世代番号。mpv 再起動時にインクリメントし、旧スレッドを終了させる。
    /// Arc<AtomicU32> にすることでリーダースレッドがロックなしに世代チェックできる。
    generation: Arc<AtomicU32>,
    /// 送信専用の永続 IPC ライタ。
    writer: Option<Arc<Mutex<IpcStream>>>,
    /// 再生している (一時停止でもアイドルでもない) か。変換を再生中に休ませるのに使う (`transcode`)。
    /// mpv を起動し直しても同じものを使い続ける
    playing: Arc<AtomicBool>,
    /// 再生している動画 (`play` に渡された id)。音量の補正をすぐ反映するのに使う
    current_video_id: Option<i64>,
}

pub type SharedMpvState = Arc<Mutex<MpvState>>;

impl MpvState {
    pub fn new() -> SharedMpvState {
        Arc::new(Mutex::new(MpvState {
            process: None,
            generation: Arc::new(AtomicU32::new(0)),
            writer: None,
            playing: Arc::new(AtomicBool::new(false)),
            current_video_id: None,
        }))
    }
}

/// mpv が再生しているか (一時停止・アイドル・未起動なら false) を読むためのフラグ
pub fn playing_flag(state: &SharedMpvState) -> Result<Arc<AtomicBool>, String> {
    Ok(Arc::clone(&state.lock().map_err(|e| e.to_string())?.playing))
}

// ----- IPC ヘルパー -----

/// 永続ライタへコマンドを送信する（レスポンス不要）。
fn send_cmd(writer: &Arc<Mutex<IpcStream>>, cmd: Value) -> Result<(), String> {
    let mut w = writer.lock().map_err(|e| e.to_string())?;
    let msg = cmd.to_string() + "\n";
    w.write_all(msg.as_bytes()).map_err(|e| e.to_string())
}

/// 今の接続へコマンドを送る。送れなかったときは、リーダーが繋ぎ直して新しい接続に替わるのを
/// 少し待って 1 度だけ送り直す (重い処理で接続が一度切れても操作を失わない)
async fn send_to_mpv(state: &SharedMpvState, cmd: Value) -> Result<(), String> {
    let current = |state: &SharedMpvState| -> Result<Option<Arc<Mutex<IpcStream>>>, String> {
        Ok(state.lock().map_err(|e| e.to_string())?.writer.clone())
    };
    let writer = current(state)?.ok_or("mpv が起動していません")?;
    let err = match send_cmd(&writer, cmd.clone()) {
        Ok(()) => return Ok(()),
        Err(e) => e,
    };
    log::warn!("[send] 送信失敗 ({err}) → 繋ぎ直しを待って送り直す");
    let deadline = Instant::now() + RESEND_WAIT;
    while Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(100)).await;
        match current(state)? {
            Some(w) if !Arc::ptr_eq(&w, &writer) => return send_cmd(&w, cmd),
            Some(_) => {}
            None => break,
        }
    }
    Err(err)
}

/// mpv のプロセスがまだ動いているか
fn process_alive(state: &SharedMpvState) -> bool {
    state
        .lock()
        .ok()
        .and_then(|mut s| s.process.as_mut().map(|c| matches!(c.try_wait(), Ok(None))))
        .unwrap_or(false)
}

/// 一時接続でコマンドを送信しレスポンスを読む（一回限りの問い合わせ用）。
/// Unix: UnixStream の set_read_timeout で 2 秒タイムアウト。
/// Windows: std::fs::File (Named Pipe) は set_read_timeout 非対応のため
///          別スレッドで実行し std::sync::mpsc::Receiver::recv_timeout で 2 秒を保証する。
fn send_ipc(cmd: Value) -> Result<Value, String> {
    #[cfg(unix)]
    {
        let stream = connect_ipc()?;
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .map_err(|e| e.to_string())?;
        send_ipc_on(stream, cmd)
    }
    #[cfg(windows)]
    {
        let stream = connect_ipc()?;
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            tx.send(send_ipc_on(stream, cmd)).ok();
        });
        rx.recv_timeout(Duration::from_secs(2))
            .map_err(|_| "mpv IPC タイムアウト (2秒)".to_string())
            .and_then(|r| r)
    }
}

/// 既存の IpcStream にコマンドを送信しレスポンスを読む。
fn send_ipc_on(mut stream: IpcStream, cmd: Value) -> Result<Value, String> {
    let msg = cmd.to_string() + "\n";
    stream.write_all(msg.as_bytes()).map_err(|e| e.to_string())?;

    let mut reader = BufReader::new(&stream);
    loop {
        let mut line = String::new();
        reader.read_line(&mut line).map_err(|e| e.to_string())?;
        if line.is_empty() {
            return Err("mpv からの応答なし".to_string());
        }
        let val: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
        if val.get("error").is_some() {
            return Ok(val);
        }
        // {"event": ...} 行はスキップ
    }
}

// ----- ループ -----

/// mpv の loop-file に渡す値
fn loop_file_value(enabled: bool) -> &'static str {
    if enabled { "inf" } else { "no" }
}

/// ループの設定を変えるコマンド
fn loop_cmd(enabled: bool) -> Value {
    json!({"command": ["set_property", "loop-file", loop_file_value(enabled)]})
}

/// mpv から届いた loop-file の値がループ中を表すか (OFF は false か "no"、ON は "inf" か残り回数)
fn is_loop_on(data: &Value) -> bool {
    match data {
        Value::Bool(b) => *b,
        Value::String(s) => s != "no",
        Value::Number(n) => n.as_f64().is_some_and(|n| n != 0.0),
        _ => false,
    }
}

// ----- プロパティ監視リーダー -----

/// mpv IPC に接続し、observe_property でプロパティを購読する。
/// プロパティ変化と end-file イベントを Tauri イベントとして emit するリーダースレッドを起動し、
/// 送信専用の永続ライタを返す。
fn connect_and_start_reader(
    state: SharedMpvState,
    gen_counter: Arc<AtomicU32>,
    current_gen: u32,
    app: tauri::AppHandle,
) -> Result<Arc<Mutex<IpcStream>>, String> {
    let stream = connect_ipc_retry(Duration::from_secs(3))?;
    start_reader(stream, state, gen_counter, current_gen, app, RECONNECT_ATTEMPTS)
}

/// 繋いだ接続でプロパティを購読し、リーダースレッドを起動して送信用のライタを返す。
/// `reconnects_left` は接続が切れたときに繋ぎ直してよい残り回数
fn start_reader(
    stream: IpcStream,
    state: SharedMpvState,
    gen_counter: Arc<AtomicU32>,
    current_gen: u32,
    app: tauri::AppHandle,
    reconnects_left: u32,
) -> Result<Arc<Mutex<IpcStream>>, String> {
    // 送信が詰まっても呼び出し側 (Tauri コマンド) を止め続けない。
    // SO_SNDTIMEO は送信にだけ効くので、同じソケットを読むリーダーには影響しない
    #[cfg(unix)]
    stream
        .set_write_timeout(Some(WRITE_TIMEOUT))
        .map_err(|e| e.to_string())?;
    let read_stream = stream.try_clone().map_err(|e| e.to_string())?;
    let writer = Arc::new(Mutex::new(stream));
    let playing = Arc::clone(&state.lock().map_err(|e| e.to_string())?.playing);

    // プロパティ購読コマンドを送信
    {
        let mut w = writer.lock().map_err(|e| e.to_string())?;
        for cmd in &[
            json!({"command": ["observe_property", 1, "playback-time"]}),
            json!({"command": ["observe_property", 2, "pause"]}),
            json!({"command": ["observe_property", 3, "duration"]}),
            json!({"command": ["observe_property", 4, "idle-active"]}),
            json!({"command": ["observe_property", 5, "loop-file"]}),
        ] {
            let msg = cmd.to_string() + "\n";
            w.write_all(msg.as_bytes()).map_err(|e| e.to_string())?;
        }
    }

    let writer_clone = Arc::clone(&writer);

    // リーダースレッド: mpv からのイベント行を受信して Tauri イベントに変換する
    std::thread::spawn(move || {
        let connected_at = Instant::now();
        let mut reader = BufReader::new(read_stream);
        // playback-time は ~200ms に1回だけ emit してスロットリング
        let mut last_playback_emit_ms: u64 = 0;
        // 再生しているか (`playing`) は pause と idle-active から決める。どちらも購読した直後に今の値が届く
        let mut paused = false;
        let mut idle = true;
        // 新しい世代のリーダーが値を持つので、古い世代は playing に触らない
        let set_playing = |paused: bool, idle: bool| {
            if gen_counter.load(Ordering::Acquire) == current_gen {
                playing.store(!paused && !idle, Ordering::Release);
            }
        };
        loop {
            // 行はバイト列で読む。read_line は UTF-8 でない行 (ファイル名など) をエラーにし、
            // それを切断と取り違えてしまう
            let mut line = Vec::new();
            match reader.read_until(b'\n', &mut line) {
                Ok(0) => {
                    log::debug!("[reader gen={current_gen}] EOF 受信");
                    break;
                }
                Ok(_) => {}
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    log::warn!("[reader gen={current_gen}] read error: {e}");
                    break;
                }
            }

            // 世代チェック: mpv が再起動された場合は古いスレッドを終了
            // AtomicU32 でロックなしにチェックできる（ホットパス最適化）
            if gen_counter.load(Ordering::Acquire) != current_gen {
                return;
            }

            let val: Value = match serde_json::from_slice(&line) {
                Ok(v) => v,
                Err(_) => continue,
            };

            match val.get("event").and_then(|e| e.as_str()) {
                Some("property-change") => {
                    match val["name"].as_str().unwrap_or("") {
                        "playback-time" => {
                            if let Some(t) = val["data"].as_f64() {
                                let now_ms = SystemTime::now()
                                    .duration_since(UNIX_EPOCH)
                                    .map(|d| d.as_millis() as u64)
                                    .unwrap_or(0);
                                if now_ms.saturating_sub(last_playback_emit_ms) >= 200 {
                                    last_playback_emit_ms = now_ms;
                                    let _ = app.emit("mpv://playback-time", t);
                                }
                            }
                        }
                        "pause" => {
                            paused = val["data"].as_bool().unwrap_or(false);
                            set_playing(paused, idle);
                            let _ = app.emit("mpv://pause", paused);
                        }
                        "idle-active" => {
                            idle = val["data"].as_bool().unwrap_or(false);
                            set_playing(paused, idle);
                        }
                        // mpv のウィンドウのキー (既定は L) で切り替えたときも画面に反映する
                        "loop-file" => {
                            let _ = app.emit("mpv://loop", is_loop_on(&val["data"]));
                        }
                        "duration" => {
                            if let Some(d) = val["data"].as_f64() {
                                let _ = app.emit("mpv://duration", d);
                            }
                        }
                        _ => {}
                    }
                }
                Some("end-file") => {
                    // reason: "eof" | "stop" | "quit" | "error" | "redirect" | "unknown"
                    let reason = val["reason"].as_str().unwrap_or("unknown").to_string();
                    log::debug!("[reader gen={current_gen}] end-file reason={reason}");
                    let _ = app.emit("mpv://end-file", reason);
                }
                _ => {}
            }
        }

        // 接続が切れた。繋ぎ直すまでは再生していない扱い
        set_playing(true, true);
        let reconnects_left = if connected_at.elapsed() >= STABLE_CONNECTION {
            RECONNECT_ATTEMPTS
        } else {
            reconnects_left
        };
        on_disconnect(state, gen_counter, current_gen, app, reconnects_left);
    });

    Ok(writer_clone)
}

/// IPC の接続が切れたときの後始末。
/// mpv がまだ動いていれば (重くて接続が落ちただけなら) 繋ぎ直して、新しいリーダーとライタに替える。
/// mpv が終わっていたか繋ぎ直せなかったら、プロセスを片付けて `mpv://closed` を送る
fn on_disconnect(
    state: SharedMpvState,
    gen_counter: Arc<AtomicU32>,
    current_gen: u32,
    app: tauri::AppHandle,
    reconnects_left: u32,
) {
    let is_current = || gen_counter.load(Ordering::Acquire) == current_gen;
    if !is_current() {
        log::debug!("[reader gen={current_gen}] generation 変化 → 後始末をスキップ");
        return;
    }

    if reconnects_left > 0 {
        let deadline = Instant::now() + RECONNECT_WINDOW;
        while Instant::now() < deadline {
            // ユーザーが閉じた・別の動画で起動し直したときは何もしない
            if !is_current() {
                return;
            }
            // mpv が終わっていれば繋ぎ直さない (ウィンドウを閉じた・落ちた)
            if !process_alive(&state) {
                break;
            }
            if let Ok(stream) = connect_ipc() {
                match start_reader(
                    stream,
                    Arc::clone(&state),
                    Arc::clone(&gen_counter),
                    current_gen,
                    app.clone(),
                    reconnects_left - 1,
                ) {
                    Ok(writer) => {
                        // 世代の確認とライタの差し替えは同じロックの中で行う (play / quit_mpv と競合させない)
                        if let Ok(mut s) = state.lock() {
                            if is_current() {
                                s.writer = Some(writer);
                                log::warn!(
                                    "[reader gen={current_gen}] IPC を繋ぎ直した (残り {} 回)",
                                    reconnects_left - 1
                                );
                            }
                        }
                        return;
                    }
                    Err(e) => log::warn!("[reader gen={current_gen}] 繋ぎ直し失敗: {e}"),
                }
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }

    // 繋ぎ直せなかった: ソケット参照をクリアし、プロセスの回収はバックグラウンドへ
    let child_opt = state.lock().ok().and_then(|mut s| {
        if gen_counter.load(Ordering::Acquire) != current_gen {
            return None;
        }
        s.writer = None;
        s.process.take()
    });
    if let Some(mut child) = child_opt {
        // 動いたままだと操作できない窓が残るので止める (もう終わっていれば kill は何もしない)
        std::thread::spawn(move || {
            let _ = child.kill();
            let _ = child.wait();
        });
    }
    // 新しい mpv が起動していなければ closed を送る
    if is_current() {
        log::debug!("[reader gen={current_gen}] mpv://closed 送信");
        #[cfg(unix)]
        let _ = std::fs::remove_file(mpv_socket_path());
        let _ = app.emit("mpv://closed", ());
    }
}

// ----- ウィンドウサイズ制約 -----

/// 動画ウィンドウのサイズ制約を適用する。
/// ディスプレイ寸法を一度だけ取得し、dwidth が確定するまでポーリングする。
/// gen_counter/current_gen を渡すことで、古い play() 呼び出しから起動した
/// スレッドが新しい mpv に誤ったスケールを適用しないようにする。
fn apply_window_size_constraints(gen_counter: Arc<AtomicU32>, current_gen: u32) {
    // ディスプレイ寸法は起動中に変わらないため一度だけ取得する
    let disp_w = match send_ipc(json!({"command": ["get_property", "display-width"]})) {
        Ok(v) => v["data"].as_f64().unwrap_or(0.0),
        Err(e) => { log::warn!("[window-constraints] display-width 取得失敗: {e}"); 0.0 }
    };
    let disp_h = match send_ipc(json!({"command": ["get_property", "display-height"]})) {
        Ok(v) => v["data"].as_f64().unwrap_or(0.0),
        Err(e) => { log::warn!("[window-constraints] display-height 取得失敗: {e}"); 0.0 }
    };
    if disp_w <= 0.0 || disp_h <= 0.0 {
        log::warn!("[window-constraints] ディスプレイ寸法が取得できません (w={disp_w}, h={disp_h}) → スキップ");
        return;
    }

    // macOS メニューバー等のシステム UI 分を除いた有効高さ
    let usable_h = disp_h - 28.0;

    // dwidth が確定するまで待つ（最大 2 秒）
    for _ in 0..10 {
        // 世代チェック: 新しい play() が呼ばれていたら即終了
        if gen_counter.load(Ordering::Acquire) != current_gen {
            return;
        }

        std::thread::sleep(Duration::from_millis(200));

        let w = send_ipc(json!({"command": ["get_property", "dwidth"]}))
            .ok()
            .and_then(|v| v["data"].as_f64())
            .unwrap_or(0.0);
        if w == 0.0 {
            continue;
        }

        let h = send_ipc(json!({"command": ["get_property", "dheight"]}))
            .ok()
            .and_then(|v| v["data"].as_f64())
            .unwrap_or(0.0);
        if h == 0.0 {
            break;
        }

        // 世代チェック: dwidth/dheight 取得後にも確認
        if gen_counter.load(Ordering::Acquire) != current_gen {
            return;
        }

        // 75% 以上を確保するスケール（両辺とも 75% 以上になるよう大きい方を採用）
        let min_scale = (0.75 * disp_w / w).max(0.75 * usable_h / h);
        // 95% を超えないスケール（両辺とも 95% 以下になるよう小さい方を採用）
        let max_scale = (0.95 * disp_w / w).min(0.95 * usable_h / h);
        // 75% を基準とし、いずれかの辺が 95% を超えるなら 95% を上限とする
        let scale = min_scale.min(max_scale);
        let _ = send_ipc(json!({"command": ["set_property", "window-scale", scale]}));
        break;
    }
}

/// 起動しかけた mpv を止める。操作できない mpv の窓を残さないため
fn abandon_start(state: &SharedMpvState, current_gen: u32) {
    let child = state.lock().ok().and_then(|mut s| {
        if s.generation.load(Ordering::SeqCst) != current_gen {
            return None;
        }
        s.writer = None;
        s.process.take()
    });
    if let Some(mut child) = child {
        std::thread::spawn(move || {
            let _ = child.kill();
            let _ = child.wait();
        });
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(mpv_socket_path());
}

// ----- Tauri コマンド -----

// ----- 音量の補正 -----

/// 動画にかける音量の補正 (dB)。測っていなければ (揃える設定のとき) 測る必要があるかも返す
fn gain_for(db_state: &DbState, settings: &SharedAppSettings, video_id: i64) -> Result<(f64, bool), String> {
    let policy = loudness::Policy::from_settings(settings)?;
    let conn = db_state.conn_read()?;
    let info = loudness::volume_info_for(&conn, video_id, policy)?;
    Ok((info.total_gain_db, policy.normalize && info.loudness.is_none()))
}

/// mpv の音声フィルタを、補正 `gain` (dB) のものに付け替えるコマンド
fn gain_cmd(gain: f64) -> Value {
    json!({"command": ["set_property", "af", loudness::af_for_gain(gain)]})
}

/// `video_id` を再生しているなら、補正をすぐ反映する
pub fn apply_gain_if_current(state: &SharedMpvState, video_id: i64, gain: f64) {
    let writer = match state.lock() {
        Ok(s) if s.current_video_id == Some(video_id) => s.writer.clone(),
        _ => None,
    };
    if let Some(writer) = writer {
        if let Err(e) = send_cmd(&writer, gain_cmd(gain)) {
            log::debug!("[mpv] 音量の補正を反映できませんでした: {e}");
        }
    }
}

/// 設定が変わったときに、再生中の動画の補正を計算し直して反映する
pub fn reapply_gain(state: &SharedMpvState, db_state: &DbState, settings: &SharedAppSettings) {
    let Some(video_id) = state.lock().ok().and_then(|s| s.current_video_id) else { return };
    match gain_for(db_state, settings, video_id) {
        Ok((gain, _)) => apply_gain_if_current(state, video_id, gain),
        Err(e) => log::debug!("[mpv] 音量の補正を計算できませんでした: {e}"),
    }
}

/// まだ音量を測っていない動画を再生し始めたとき、裏で測って (まだ再生していれば) 反映する
fn measure_in_background(app: tauri::AppHandle, video_id: i64) {
    tauri::async_runtime::spawn(async move {
        let db_state = app.state::<DbState>();
        let settings = app.state::<SharedAppSettings>();
        let mpv_state = app.state::<SharedMpvState>();
        if let Err(e) = loudness::measure_and_save(&db_state, &settings, video_id).await {
            log::debug!("[mpv] 再生中の動画の音量を測れませんでした ({video_id}): {e}");
            return;
        }
        if let Ok((gain, _)) = gain_for(&db_state, &settings, video_id) {
            apply_gain_if_current(&mpv_state, video_id, gain);
        }
        let _ = app.emit("loudness://measured", video_id);
    });
}

/// 動画を再生する。
/// mpv が起動済み (永続ライタあり) なら loadfile で切り替え、
/// 未起動 or 接続失敗なら mpv を (再) 起動して IPC リーダーを接続する。
/// `video_id` を渡すと、その動画の音量の補正 (動画どうしの差をならす・手での補正) をかける。
/// `looping` は画面のループの設定。mpv が動いていない間に変えたものもここで反映される
#[tauri::command]
pub async fn play(
    app: tauri::AppHandle,
    state: tauri::State<'_, SharedMpvState>,
    settings: tauri::State<'_, SharedAppSettings>,
    db_state: tauri::State<'_, DbState>,
    path: String,
    video_id: Option<i64>,
    looping: bool,
) -> Result<(), String> {
    let mpv_path = settings.lock().map_err(|e| e.to_string())?.mpv_path.clone();
    let (gain, needs_measure) = match video_id {
        Some(id) => gain_for(&db_state, &settings, id).unwrap_or_else(|e| {
            log::debug!("[play] 音量の補正を読めませんでした: {e}");
            (0.0, false)
        }),
        None => (0.0, false),
    };
    state.lock().map_err(|e| e.to_string())?.current_video_id = video_id;
    if needs_measure {
        if let Some(id) = video_id {
            measure_in_background(app.clone(), id);
        }
    }

    // ソケットが存在する（mpv 起動済み）なら永続 writer で loadfile を送信する。
    // send_ipc (新規コネクション) を使うと 2 秒タイムアウト時に正常動作中の mpv を
    // 誤って再起動してしまう。送れなかったときは繋ぎ直しを少し待って送り直し、
    // それでも駄目なら (mpv が終わっている) 再起動フローに進む。
    let has_writer = state.lock().map_err(|e| e.to_string())?.writer.is_some();
    if has_writer {
        if ipc_ready() {
            log::debug!("[play] mpv 起動中 → loadfile replace: {path}");
            // 前の動画の補正のまま始まらないよう、先に付け替える (接続が切れていたら繋ぎ直した先へ送る)
            if let Err(e) = send_to_mpv(state.inner(), gain_cmd(gain)).await {
                log::debug!("[play] 音量の補正を送れませんでした ({e})");
            }
            if let Err(e) = send_to_mpv(state.inner(), loop_cmd(looping)).await {
                log::debug!("[play] ループの設定を送れませんでした ({e})");
            }
            match send_to_mpv(state.inner(), json!({"command": ["loadfile", path, "replace"]})).await {
                Ok(()) => {
                    log::debug!("[play] loadfile 送信成功");
                    return Ok(());
                }
                Err(e) => {
                    log::debug!("[play] loadfile 送信失敗 ({e}) → 再起動");
                }
            }
        } else {
            log::debug!("[play] ソケット消失 → 再起動");
        }
    } else {
        log::debug!("[play] mpv 未起動 → 新規起動");
    }

    // ソケットファイルと古いプロセスを片付ける
    // generation を先にインクリメントして EOF ハンドラの誤発火を防ぐ
    #[cfg(unix)]
    let _ = std::fs::remove_file(mpv_socket_path());
    let (old_child, gen_counter) = {
        let mut s = state.lock().map_err(|e| e.to_string())?;
        s.writer = None;
        s.generation.fetch_add(1, Ordering::SeqCst);
        // 新しい mpv のリーダーが pause / idle-active を受け取るまでは再生していない扱い
        s.playing.store(false, Ordering::Release);
        let gen_counter = Arc::clone(&s.generation);
        (s.process.take(), gen_counter)
    };
    if let Some(mut child) = old_child {
        let _ = child.kill();
        // wait() はブロッキングのためバックグラウンドスレッドで実行し async を妨げない
        tokio::task::spawn_blocking(move || {
            let _ = child.wait();
        });
    }

    // mpv 起動
    log::debug!("[play] mpv 起動");
    let ipc_server_arg = format!("--input-ipc-server={}", mpv_ipc_arg());
    let loop_arg = format!("--loop-file={}", loop_file_value(looping));
    let af = loudness::af_for_gain(gain);
    let af_arg = (!af.is_empty()).then(|| format!("--af={af}"));
    let mut child = Command::new(&mpv_path)
        .args(af_arg.as_deref())
        .args([
            "--idle",
            "--no-terminal",
            // 使えるときはハードウェアデコード (macOS は VideoToolbox) にして、変換などで CPU が埋まっていても再生を詰まらせない
            "--hwdec=auto-safe",
            "--autofit-smaller=75%x75%",
            "--autofit-larger=95%x95%",
            "--cache=yes",
            "--demuxer-max-bytes=150MiB",
            "--demuxer-max-back-bytes=50MiB",
            &loop_arg,
            &ipc_server_arg,
            &path,
        ])
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("メディアプレイヤーの起動に失敗しました ({})", e.kind()))?;

    // stderr を別スレッドでログ出力
    if let Some(stderr) = child.stderr.take() {
        std::thread::spawn(move || {
            let reader = BufReader::new(stderr);
            for line in reader.lines().map_while(Result::ok) {
                log::debug!("[mpv stderr] {line}");
            }
        });
    }

    {
        let mut s = state.lock().map_err(|e| e.to_string())?;
        s.process = Some(child);
    }

    let current_gen = gen_counter.load(Ordering::SeqCst);

    // ソケットが ready になるまで待つ。重い処理の最中は数秒かかるので長めに待ち、
    // mpv が途中で終わったらすぐ諦める
    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        tokio::time::sleep(Duration::from_millis(100)).await;
        if ipc_ready() {
            break;
        }
        // 待っている間に別の動画で起動し直された・閉じられた
        if gen_counter.load(Ordering::SeqCst) != current_gen {
            return Err("mpv の起動を中止しました".to_string());
        }
        if !process_alive(state.inner()) {
            abandon_start(state.inner(), current_gen);
            log::error!("[play] ソケットができる前に mpv が終了しました");
            return Err("mpv が起動直後に終了しました".to_string());
        }
        if Instant::now() >= deadline {
            abandon_start(state.inner(), current_gen);
            log::error!("[play] ソケット待機タイムアウト ({STARTUP_TIMEOUT:?})");
            return Err(
                "mpv が起動しましたが IPC ソケットの準備がタイムアウトしました。\
                 mpv が正しくインストールされているか確認してください。"
                    .to_string(),
            );
        }
    }

    // IPC 接続・プロパティ購読・リーダースレッド起動
    let state_arc = Arc::clone(state.inner());
    let app_clone = app.clone();
    let gen_counter_clone = Arc::clone(&gen_counter);
    let writer = tokio::task::spawn_blocking(move || {
        connect_and_start_reader(state_arc, gen_counter_clone, current_gen, app_clone)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r.map_err(|e| { log::error!("[play] IPC 接続失敗: {e}"); e }));
    let writer = match writer {
        Ok(w) => w,
        Err(e) => {
            abandon_start(state.inner(), current_gen);
            return Err(e);
        }
    };

    log::debug!("[play] IPC 接続成功 gen={current_gen}");
    state.lock().map_err(|e| e.to_string())?.writer = Some(writer);

    let gen_for_constraints = Arc::clone(&gen_counter);
    tokio::task::spawn_blocking(move || {
        apply_window_size_constraints(gen_for_constraints, current_gen)
    });

    Ok(())
}

/// 一時停止 / 再開をトグルする。
#[tauri::command]
pub async fn pause_resume(state: tauri::State<'_, SharedMpvState>) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["cycle", "pause"]})).await
}

/// 再生位置を指定秒数に移動する。
#[tauri::command]
pub async fn seek(state: tauri::State<'_, SharedMpvState>, seconds: f64) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["set_property", "playback-time", seconds]})).await
}

/// 現在の再生位置（秒）を返す（デバッグ・フォールバック用）。
/// send_ipc はブロッキング I/O のため spawn_blocking でラップする。
#[tauri::command]
pub async fn get_playback_time(
    _state: tauri::State<'_, SharedMpvState>,
) -> Result<f64, String> {
    tokio::task::spawn_blocking(|| {
        let val = send_ipc(json!({"command": ["get_property", "playback-time"]}))?;
        val["data"]
            .as_f64()
            .ok_or_else(|| "再生位置の取得失敗".to_string())
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r)
}

/// 現在位置から相対的にシークする。
#[tauri::command]
pub async fn relative_seek(
    state: tauri::State<'_, SharedMpvState>,
    seconds: f64,
) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["seek", seconds, "relative"]})).await
}

/// 音量を delta 分だけ増減する。
#[tauri::command]
pub async fn adjust_volume(
    state: tauri::State<'_, SharedMpvState>,
    delta: f64,
) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["add", "volume", delta]})).await
}

/// フルスクリーンをトグルする。
#[tauri::command]
pub async fn toggle_fullscreen(
    state: tauri::State<'_, SharedMpvState>,
) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["cycle", "fullscreen"]})).await
}

/// ループ再生を設定する。
#[tauri::command]
pub async fn set_loop(
    state: tauri::State<'_, SharedMpvState>,
    enabled: bool,
) -> Result<(), String> {
    send_to_mpv(state.inner(), loop_cmd(enabled)).await
}

/// 再生速度を設定する (0.1 〜 10.0)。
#[tauri::command]
pub async fn set_playback_speed(
    state: tauri::State<'_, SharedMpvState>,
    speed: f64,
) -> Result<(), String> {
    let speed = speed.clamp(0.1, 10.0);
    send_to_mpv(state.inner(), json!({"command": ["set_property", "speed", speed]})).await
}

/// 現在フレームのスクリーンショットを指定パスに保存する。
#[tauri::command]
pub async fn take_screenshot(
    state: tauri::State<'_, SharedMpvState>,
    output_path: String,
) -> Result<(), String> {
    super::utils::validate_image_output_path(&output_path)?;
    send_to_mpv(state.inner(), json!({"command": ["screenshot-to-file", output_path, "video"]})).await
}

/// A-B ループの A 点を現在の再生位置に設定する。
#[tauri::command]
pub async fn set_ab_loop_a(state: tauri::State<'_, SharedMpvState>) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["ab-loop"]})).await
}

/// A-B ループの B 点を現在の再生位置に設定する（A 点設定後に呼び出す）。
#[tauri::command]
pub async fn set_ab_loop_b(state: tauri::State<'_, SharedMpvState>) -> Result<(), String> {
    send_to_mpv(state.inner(), json!({"command": ["ab-loop"]})).await
}

/// A-B ループをクリアする。
#[tauri::command]
pub async fn clear_ab_loop(state: tauri::State<'_, SharedMpvState>) -> Result<(), String> {
    // ab-loop-a と ab-loop-b を "no" に設定してクリア
    send_to_mpv(state.inner(), json!({"command": ["set_property", "ab-loop-a", "no"]})).await?;
    send_to_mpv(state.inner(), json!({"command": ["set_property", "ab-loop-b", "no"]})).await
}

/// 字幕ファイルをロードする。
#[tauri::command]
pub async fn load_subtitle(
    state: tauri::State<'_, SharedMpvState>,
    path: String,
) -> Result<(), String> {
    super::utils::validate_path(&path)?;
    send_to_mpv(state.inner(), json!({"command": ["sub-add", path, "select"]})).await
}

/// mpv を終了する。
#[tauri::command]
pub async fn quit_mpv(state: tauri::State<'_, SharedMpvState>) -> Result<(), String> {
    let (writer_opt, child_opt) = {
        let mut s = state.lock().map_err(|e| e.to_string())?;
        // generation をインクリメントしてリーダースレッドが mpv://closed を
        // emit しないようにする（ユーザー操作による明示的な終了のため不要）
        s.generation.fetch_add(1, Ordering::SeqCst);
        s.playing.store(false, Ordering::Release);
        (s.writer.take(), s.process.take())
    };

    if let Some(writer) = writer_opt {
        let _ = send_cmd(&writer, json!({"command": ["quit"]}));
    }

    #[cfg(unix)]
    let _ = std::fs::remove_file(mpv_socket_path());

    if let Some(mut child) = child_opt {
        // ["quit"] IPC でウィンドウは即座に閉じる。プロセス回収はバックグラウンドで行い
        // フロントエンドをブロックしない。3 秒以内に終了しない場合は強制終了する。
        tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(3);
            loop {
                match child.try_wait() {
                    Ok(Some(_)) => return,
                    Ok(None) => {
                        if std::time::Instant::now() >= deadline {
                            let _ = child.kill();
                            let _ = child.wait();
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(50));
                    }
                    Err(_) => {
                        let _ = child.kill();
                        let _ = child.wait();
                        return;
                    }
                }
            }
        });
    }

    Ok(())
}

/// アプリ終了時に mpv プロセスを同期的に強制終了する。
/// IPC quit を試みた後、3 秒以内に終了しなければ SIGKILL を送る。
pub fn kill_on_exit(state: &SharedMpvState) {
    let (writer_opt, child_opt) = {
        let Ok(mut s) = state.lock() else { return };
        s.generation.fetch_add(1, Ordering::SeqCst);
        s.playing.store(false, Ordering::Release);
        (s.writer.take(), s.process.take())
    };

    if let Some(writer) = writer_opt {
        let _ = send_cmd(&writer, json!({"command": ["quit"]}));
    }
    #[cfg(unix)]
    let _ = std::fs::remove_file(mpv_socket_path());

    if let Some(mut child) = child_opt {
        let deadline = std::time::Instant::now() + Duration::from_secs(3);
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if std::time::Instant::now() >= deadline {
                        let _ = child.kill();
                        let _ = child.wait();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(_) => {
                    let _ = child.kill();
                    let _ = child.wait();
                    break;
                }
            }
        }
    }
}
