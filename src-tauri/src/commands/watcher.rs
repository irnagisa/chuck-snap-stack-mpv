use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use tauri::Emitter;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use super::utils::{is_hidden_below, is_hidden_name, media_type_for_file, normalize_path_str};

pub type SharedWatcherState = Arc<Mutex<HashMap<String, RecommendedWatcher>>>;

pub fn new_watcher_state() -> SharedWatcherState {
    Arc::new(Mutex::new(HashMap::new()))
}

/// notify (OS 通知) から得るパスは macOS では NFD 分解形の可能性があるため、
/// DB との突合前に NFC へ正規化する (normalize_path_str のドキュメント参照)。
fn normalize_event_path(p: &std::path::Path) -> String {
    normalize_path_str(&p.to_string_lossy())
}

fn event_title(p: &std::path::Path) -> String {
    normalize_path_str(p.file_stem().and_then(|s| s.to_str()).unwrap_or(""))
}

#[derive(Clone, serde::Serialize)]
pub struct FileEventPayload {
    pub path: String,
    pub title: String,
}

#[derive(Clone, serde::Serialize)]
pub struct WatchDirRenamedPayload {
    pub old_dir: String,
    pub new_dir: String,
}

#[derive(Clone, serde::Serialize)]
pub struct RenameEventPayload {
    pub old_path: String,
    pub new_path: String,
    pub title: String,
}

/// 書き込み中のファイルを確かめに行く間隔
const POLL_INTERVAL: Duration = Duration::from_millis(500);
/// サイズと更新日時がこの間変わらなければ、書き込みが終わったとみなす
const STABLE_FOR: Duration = Duration::from_secs(3);

/// 書き込みが終わったかを見分けるためのファイルの状態
#[derive(Clone, Copy, PartialEq, Debug)]
struct FileSig {
    len: u64,
    modified: Option<SystemTime>,
}

fn file_sig(p: &Path) -> Option<FileSig> {
    let meta = std::fs::metadata(p).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(FileSig { len: meta.len(), modified: meta.modified().ok() })
}

struct Pending {
    sig: Option<FileSig>,
    stable_since: Instant,
}

/// 現れたばかりで、まだ書き込み (コピー・ダウンロード) が続いているかもしれないファイル。
/// できた瞬間に取り込むと途中のサイズ・長さ・サムネイルが残るので、
/// サイズと更新日時が `STABLE_FOR` の間変わらなくなってから取り込む
#[derive(Default)]
struct PendingCreates {
    items: HashMap<PathBuf, Pending>,
}

impl PendingCreates {
    /// 待つ対象に入れる。もう入っていれば待ち直す
    fn add(&mut self, p: PathBuf, now: Instant) {
        self.items.insert(p, Pending { sig: None, stable_since: now });
    }

    fn remove(&mut self, p: &Path) {
        self.items.remove(p);
    }

    fn contains(&self, p: &Path) -> bool {
        self.items.contains_key(p)
    }

    fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// フォルダの名前が変わったら、その中で待っているファイルも新しいパスで待ち続ける
    fn rename_prefix(&mut self, old_dir: &Path, new_dir: &Path) {
        let moved: Vec<PathBuf> =
            self.items.keys().filter(|p| p.starts_with(old_dir)).cloned().collect();
        for old in moved {
            if let (Some(item), Ok(rel)) = (self.items.remove(&old), old.strip_prefix(old_dir)) {
                self.items.insert(new_dir.join(rel), item);
            }
        }
    }

    /// 書き込みが終わったファイルを取り出す。無くなったファイルは黙って外す。
    /// 空のファイルは書き込みが始まっていないだけかもしれないので、中身が入るまで待つ
    fn poll(&mut self, now: Instant, stat: impl Fn(&Path) -> Option<FileSig>) -> Vec<PathBuf> {
        let mut ready = Vec::new();
        self.items.retain(|p, item| {
            let Some(sig) = stat(p) else { return false };
            if item.sig != Some(sig) {
                item.sig = Some(sig);
                item.stable_since = now;
                return true;
            }
            if sig.len > 0 && now.duration_since(item.stable_since) >= STABLE_FOR {
                ready.push(p.clone());
                return false;
            }
            true
        });
        ready.sort();
        ready
    }
}

/// 名前の変更・移動の片側だけが届いたとき、もう片側を待つ時間。
/// FSEvents (macOS) と Windows は変更前と変更後のパスを別々に、続けて送ってくる
const PAIR_WINDOW: Duration = Duration::from_secs(1);

/// フロントエンドへイベントを送る (テストでは送った内容を集める)
type EmitFn<'a> = dyn Fn(&str, serde_json::Value) + 'a;

fn is_media(p: &Path) -> bool {
    media_type_for_file(p).is_some()
}

/// 1 つの監視フォルダに届く OS のイベントを、フロントエンドに送るイベントに直す。
///
/// 名前の変更・移動の届き方は OS で違う:
/// - macOS (FSEvents): 変更前と変更後のパスが別々の `RenameMode::Any` で続けて届く。どちらの側かは、
///   そのパスにファイルがあるかで見分ける
/// - Windows: `From` (変更前) と `To` (変更後) が続けて届く
/// - Linux (inotify): `From` と `To` に続いて、組になった `Both` も届く
///
/// 片側を組にできなければ、監視フォルダの外との移動 (ゴミ箱へ入れたときも含む) として扱う。
/// 隠しフォルダ (`.Trashes` など) の中は監視フォルダの外と同じに扱う。監視フォルダがドライブのいちばん上だと、
/// ゴミ箱へ入れたファイルはドライブの `.Trashes` へ移るだけなので、名前の変更として組になってしまうため
/// フォルダの名前を変えても中のファイルのイベントは届かないので、フォルダごと付け替える
struct WatchState {
    watched_dir: String,
    dir_removed_emitted: bool,
    pending: PendingCreates,
    /// 名前の変更・移動で消えた側。変更後の側が届くのを待っている
    rename_sources: Vec<(PathBuf, Instant)>,
    /// `From` / `To` から組にしたもの。続けて届く同じ組の `Both` (Linux) を二重に扱わないため
    recent_pairs: Vec<(PathBuf, PathBuf, Instant)>,
    last_poll: Instant,
}

impl WatchState {
    fn new(watched_dir: &str, now: Instant) -> Self {
        Self {
            watched_dir: watched_dir.to_string(),
            dir_removed_emitted: false,
            pending: PendingCreates::default(),
            rename_sources: Vec::new(),
            recent_pairs: Vec::new(),
            last_poll: now,
        }
    }

    /// 時間がたつと決まること (書き込みの終わり・名前の変更の片側の期限切れ) を待っているか
    fn is_waiting(&self) -> bool {
        !self.pending.is_empty() || !self.rename_sources.is_empty() || !self.recent_pairs.is_empty()
    }

    fn is_watched_dir(&self, p: &Path) -> bool {
        normalize_event_path(p) == self.watched_dir
    }

    /// 隠しフォルダの中・隠しファイル。監視フォルダの外と同じに扱う
    fn is_hidden(&self, p: &Path) -> bool {
        is_hidden_below(Path::new(&self.watched_dir), Path::new(&normalize_event_path(p)))
    }

    fn on_event(&mut self, event: notify::Event, now: Instant, emit: &EmitFn) {
        use notify::event::{ModifyKind, RenameMode};
        match event.kind {
            EventKind::Create(_) => {
                // FSEvents は前に起きたことの印もまとめて付けてくるので、名前を変えて今は無いパスにも
                // 作成が届く。今あるファイルだけを待つ
                let arrived: Vec<&PathBuf> =
                    event.paths.iter().filter(|p| is_media(p) && !self.is_hidden(p) && p.is_file()).collect();
                for p in arrived {
                    self.pending.add(p.clone(), now);
                }
            }
            EventKind::Remove(_) => {
                // 監視ディレクトリ自体が削除されたか確認
                let dir_removed = event.paths.iter().any(|p| self.is_watched_dir(p));
                if dir_removed {
                    if !self.dir_removed_emitted {
                        self.dir_removed_emitted = true;
                        emit("watch-dir-removed", serde_json::json!(self.watched_dir));
                    }
                } else {
                    let removed: Vec<&PathBuf> = event.paths.iter().filter(|p| !self.is_hidden(p)).collect();
                    for p in removed {
                        if is_media(p) {
                            self.emit_removed_if_gone(p, emit);
                        } else if matches!(event.kind, EventKind::Remove(notify::event::RemoveKind::Folder)) {
                            self.emit_dir_removed_if_gone(p, emit);
                        }
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::Both)) => {
                if let [old, new] = event.paths.as_slice() {
                    if self.is_watched_dir(old) {
                        // 監視ディレクトリ自体がリネーム/移動された場合
                        let payload =
                            WatchDirRenamedPayload { old_dir: normalize_event_path(old), new_dir: normalize_event_path(new) };
                        emit("watch-dir-renamed", serde_json::json!(payload));
                        return;
                    }
                    let already = self.recent_pairs.iter().any(|(o, n, _)| o == old && n == new);
                    if !already {
                        self.rename_sources.retain(|(p, _)| p != old);
                        self.on_pair(old, new, now, emit);
                    }
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::From)) => {
                for p in &event.paths {
                    self.on_rename_source(p, now);
                }
            }
            EventKind::Modify(ModifyKind::Name(RenameMode::To)) => {
                for p in &event.paths {
                    self.on_rename_dest(p, now, emit);
                }
            }
            EventKind::Modify(ModifyKind::Name(_)) => {
                // macOS: どちらの側かはパスにまだ何かあるかで決める
                for p in &event.paths {
                    if p.exists() {
                        self.on_rename_dest(p, now, emit);
                    } else {
                        self.on_rename_source(p, now);
                    }
                }
            }
            _ => {}
        }
    }

    fn on_rename_source(&mut self, p: &Path, now: Instant) {
        if self.is_watched_dir(p) {
            return;
        }
        self.rename_sources.push((p.to_path_buf(), now));
    }

    fn on_rename_dest(&mut self, p: &Path, now: Instant, emit: &EmitFn) {
        if self.is_watched_dir(p) {
            return;
        }
        // 変更前の側は直前に届いている。一番新しいものと組にする
        let source = match self.rename_sources.last() {
            Some((_, at)) if now.duration_since(*at) <= PAIR_WINDOW => self.rename_sources.pop().map(|(p, _)| p),
            _ => None,
        };
        match source {
            Some(old) => {
                self.recent_pairs.push((old.clone(), p.to_path_buf(), now));
                self.on_pair(&old, p, now, emit);
            }
            None => self.on_arrived(p, now),
        }
    }

    /// 変更前と変更後が分かった名前の変更・移動
    fn on_pair(&mut self, old: &Path, new: &Path, now: Instant, emit: &EmitFn) {
        match (self.is_hidden(old), self.is_hidden(new)) {
            (true, true) => return,
            // 隠しフォルダへ移した (ゴミ箱へ入れた): 外へ移したのと同じ
            (false, true) => return self.on_moved_out(old, emit),
            // 隠しフォルダから出てきた (ゴミ箱から戻した): 外から入ってきたのと同じ
            (true, false) => return self.on_arrived(new, now),
            (false, false) => {}
        }
        if new.is_dir() {
            self.pending.rename_prefix(old, new);
            let payload =
                WatchDirRenamedPayload { old_dir: normalize_event_path(old), new_dir: normalize_event_path(new) };
            emit("video-dir-renamed", serde_json::json!(payload));
            self.resolve_sources_moved_with_dir(old, new, now, emit);
            return;
        }
        let (old_media, new_media) = (is_media(old), is_media(new));
        if self.pending.contains(old) {
            // まだ取り込んでいないファイル: 新しい名前で書き込みの終わりを待つ
            // (メディアでない名前になったら待つのをやめる)
            self.pending.remove(old);
            if new_media {
                self.pending.add(new.to_path_buf(), now);
            }
        } else if old_media && new_media {
            let payload = RenameEventPayload {
                old_path: normalize_event_path(old),
                new_path: normalize_event_path(new),
                title: event_title(new),
            };
            emit("video-file-renamed", serde_json::json!(payload));
        } else if new_media {
            // メディアでない名前 (ダウンロード中の .part など) から付け替えられた: 新しく現れたファイル
            self.pending.add(new.to_path_buf(), now);
        } else if old_media {
            // メディアでない拡張子にリネームされた場合は削除扱い
            self.emit_removed_if_gone(old, emit);
        }
    }

    /// フォルダへ移したすぐ後にそのフォルダの名前を変えると、移した先 (変更後の側) のイベントを処理するときには
    /// もうそのパスに無いので、変更前の側だと思ってしまう。フォルダの名前の変更が分かったら新しいフォルダの下で
    /// 探し直し、見つかれば直前に届いた変更前の側と組にする (FSEvents は組の 2 つを続けて送ってくる)
    fn resolve_sources_moved_with_dir(&mut self, old_dir: &Path, new_dir: &Path, now: Instant, emit: &EmitFn) {
        let mut i = 0;
        while i < self.rename_sources.len() {
            let Ok(rel) = self.rename_sources[i].0.strip_prefix(old_dir) else {
                i += 1;
                continue;
            };
            let moved = new_dir.join(rel);
            if !moved.exists() {
                i += 1;
                continue;
            }
            self.rename_sources.remove(i);
            if i > 0 {
                let (source, _) = self.rename_sources.remove(i - 1);
                i -= 1;
                self.recent_pairs.push((source.clone(), moved.clone(), now));
                self.on_pair(&source, &moved, now, emit);
            } else {
                self.on_arrived(&moved, now);
            }
        }
    }

    /// 監視フォルダの外へ移したもの (変更後の側が隠しフォルダの中だった・組にならなかった)
    fn on_moved_out(&mut self, p: &Path, emit: &EmitFn) {
        // フォルダかどうかはもう調べられないので、メディアでなければフォルダとして扱う (中に何も無ければ何も変わらない)
        if is_media(p) {
            self.emit_removed_if_gone(p, emit);
        } else {
            self.emit_dir_removed_if_gone(p, emit);
        }
    }

    /// 監視フォルダの外から入ってきたもの。フォルダなら中のメディアをすべて取り込む
    fn on_arrived(&mut self, p: &Path, now: Instant) {
        if self.is_hidden(p) {
            return;
        }
        if p.is_dir() {
            let walk = walkdir::WalkDir::new(p).into_iter();
            for entry in walk.filter_entry(|e| e.depth() == 0 || !is_hidden_name(e.file_name())).filter_map(Result::ok) {
                if entry.file_type().is_file() && is_media(entry.path()) {
                    self.pending.add(entry.into_path(), now);
                }
            }
        } else if is_media(p) && p.is_file() {
            self.pending.add(p.to_path_buf(), now);
        }
    }

    /// 消えたことを伝える。ただしパスにファイルがまだあるときは伝えない。
    /// FSEvents は短い間の作成・削除をまとめて送ってくるので、置き換えられた・作り直されたファイルにも
    /// 削除が届く。そのまま消すとタグや評価まで消えてしまう
    fn emit_removed_if_gone(&mut self, p: &Path, emit: &EmitFn) {
        if p.exists() {
            return;
        }
        self.pending.remove(p);
        emit("video-file-removed", serde_json::json!(normalize_event_path(p)));
    }

    /// フォルダが消えた (外へ移した・ゴミ箱へ入れた) ことを伝える。中のファイルのイベントは届かない
    fn emit_dir_removed_if_gone(&mut self, p: &Path, emit: &EmitFn) {
        if p.exists() || self.is_watched_dir(p) {
            return;
        }
        let dir = p.to_path_buf();
        self.pending.items.retain(|q, _| !q.starts_with(&dir));
        emit("video-dir-removed", serde_json::json!(normalize_event_path(p)));
    }

    /// 時間がたって決まったことを送る
    fn tick(&mut self, now: Instant, emit: &EmitFn) {
        // 組にならなかった変更前の側: 監視フォルダの外へ移した (ゴミ箱へ入れたときも)
        let (expired, kept): (Vec<_>, Vec<_>) = std::mem::take(&mut self.rename_sources)
            .into_iter()
            .partition(|(_, at)| now.duration_since(*at) > PAIR_WINDOW);
        self.rename_sources = kept;
        for (p, _) in expired {
            // 隠しフォルダの中から外へ移したもの: もともと取り込んでいない
            if !self.is_hidden(&p) {
                self.on_moved_out(&p, emit);
            }
        }
        self.recent_pairs.retain(|(_, _, at)| now.duration_since(*at) <= PAIR_WINDOW);

        if !self.pending.is_empty() && now.duration_since(self.last_poll) >= POLL_INTERVAL {
            self.last_poll = now;
            for p in self.pending.poll(now, file_sig) {
                let payload = FileEventPayload { path: normalize_event_path(&p), title: event_title(&p) };
                emit("video-file-created", serde_json::json!(payload));
            }
        }
    }
}

fn run_event_loop(
    emit: &EmitFn,
    watched_dir: &str,
    rx: &std::sync::mpsc::Receiver<notify::Result<notify::Event>>,
) {
    let mut state = WatchState::new(watched_dir, Instant::now());
    loop {
        // 時間がたつと決まることを待っているときだけ、間隔を空けて様子を見に行く
        let event = if state.is_waiting() {
            match rx.recv_timeout(POLL_INTERVAL) {
                Ok(ev) => Some(ev),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            }
        } else {
            match rx.recv() {
                Ok(ev) => Some(ev),
                Err(_) => break,
            }
        };
        if let Some(Ok(event)) = event {
            state.on_event(event, Instant::now(), emit);
        }
        state.tick(Instant::now(), emit);
    }
}

#[tauri::command]
pub async fn start_watching(
    state: tauri::State<'_, SharedWatcherState>,
    app_handle: tauri::AppHandle,
    path: String,
) -> Result<(), String> {
    let canonical = normalize_path_str(
        &tokio::fs::canonicalize(&path)
            .await
            .map_err(|e| format!("パスの正規化に失敗しました ({path}): {e}"))?
            .to_string_lossy(),
    );

    {
        let guard = state.lock().map_err(|e| e.to_string())?;
        if guard.contains_key(&canonical) {
            return Ok(());
        }
    }

    let (tx, rx) = std::sync::mpsc::channel();
    let mut watcher = notify::recommended_watcher(tx).map_err(|e| e.to_string())?;
    watcher
        .watch(
            std::path::Path::new(&canonical),
            RecursiveMode::Recursive,
        )
        .map_err(|e| e.to_string())?;

    state
        .lock()
        .map_err(|e| e.to_string())?
        .insert(canonical.clone(), watcher);

    let handle = app_handle.clone();
    let watched_dir = canonical;
    std::thread::spawn(move || {
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let emit = |name: &str, payload: serde_json::Value| {
                let _ = handle.emit(name, payload);
            };
            run_event_loop(&emit, &watched_dir, &rx);
        }));
        if let Err(e) = result {
            let msg = e.downcast_ref::<&str>().copied()
                .or_else(|| e.downcast_ref::<String>().map(|s| s.as_str()))
                .unwrap_or("不明なエラー");
            log::error!("[watcher] イベント処理スレッドがパニックしました (path={}): {msg}", watched_dir);
        }
    });

    Ok(())
}

#[tauri::command]
pub async fn stop_watching(
    state: tauri::State<'_, SharedWatcherState>,
    path: String,
) -> Result<(), String> {
    let canonical = tokio::fs::canonicalize(&path)
        .await
        .map(|p| normalize_path_str(&p.to_string_lossy()));
    let mut guard = state.lock().map_err(|e| e.to_string())?;
    // 正規化パスで検索し、見つからない場合は元パスでも試みる
    let removed = if let Ok(ref c) = canonical {
        guard.remove(c).is_some()
    } else {
        false
    };
    if !removed {
        guard.remove(&path);
    }
    Ok(())
}

#[tauri::command]
pub async fn get_watching_paths(
    state: tauri::State<'_, SharedWatcherState>,
) -> Result<Vec<String>, String> {
    let guard = state.lock().map_err(|e| e.to_string())?;
    Ok(guard.keys().cloned().collect())
}

/// パスを正規化 (シンボリックリンク解決) して返す。解決できない場合は元パスをそのまま返す。
/// フロントエンドが監視フォルダのパスを `start_watching` で使う形 (監視の一覧のキー) にそろえるのに使う
#[tauri::command]
pub async fn canonicalize_path(path: String) -> String {
    tokio::fs::canonicalize(&path)
        .await
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use notify::event::{CreateKind, ModifyKind, RenameMode};
    use std::cell::RefCell;

    /// 一時フォルダに本物のファイルを置き、OS ごとの届き方を真似たイベントを WatchState に渡す
    struct Harness {
        dir: PathBuf,
        state: WatchState,
        t0: Instant,
        sent: RefCell<Vec<(String, serde_json::Value)>>,
    }

    impl Harness {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("watch_state_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let t0 = Instant::now();
            let state = WatchState::new(&normalize_event_path(&dir), t0);
            Self { dir, state, t0, sent: RefCell::default() }
        }
        fn path(&self, rel: &str) -> PathBuf {
            self.dir.join(rel)
        }
        fn write(&self, rel: &str) {
            let p = self.path(rel);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, b"data").unwrap();
        }
        fn mv(&self, from: &str, to: &str) {
            std::fs::rename(self.path(from), self.path(to)).unwrap();
        }
        fn at(&self, ms: u64) -> Instant {
            self.t0 + Duration::from_millis(ms)
        }
        fn event(&mut self, ms: u64, kind: EventKind, rels: &[&str]) {
            let mut ev = notify::Event::new(kind);
            for r in rels {
                ev = ev.add_path(self.path(r));
            }
            let now = self.at(ms);
            let sent = &self.sent;
            self.state.on_event(ev, now, &|n: &str, v: serde_json::Value| sent.borrow_mut().push((n.to_string(), v)));
        }
        fn tick(&mut self, ms: u64) {
            let now = self.at(ms);
            let sent = &self.sent;
            self.state.tick(now, &|n: &str, v: serde_json::Value| sent.borrow_mut().push((n.to_string(), v)));
        }
        fn names(&self) -> Vec<String> {
            self.sent.borrow().iter().map(|(n, _)| n.clone()).collect()
        }
        fn payload(&self, name: &str) -> serde_json::Value {
            self.sent.borrow().iter().find(|(n, _)| n == name).map(|(_, v)| v.clone()).unwrap()
        }
        fn norm(&self, rel: &str) -> String {
            normalize_event_path(&self.path(rel))
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    const ANY: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::Any));
    const FROM: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::From));
    const TO: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::To));
    const BOTH: EventKind = EventKind::Modify(ModifyKind::Name(RenameMode::Both));
    const CREATE: EventKind = EventKind::Create(CreateKind::File);

    #[test]
    fn macos_rename_becomes_one_rename() {
        let mut h = Harness::new("mac_rename");
        h.write("a.mp4");
        h.mv("a.mp4", "b.mp4");
        // FSEvents は前の作成の印も付けて送ってくる
        h.event(0, CREATE, &["a.mp4"]);
        h.event(0, ANY, &["a.mp4"]);
        h.event(0, ANY, &["b.mp4"]);
        h.tick(5000);
        assert_eq!(h.names(), ["video-file-renamed"]);
        let p = h.payload("video-file-renamed");
        assert_eq!(p["old_path"], h.norm("a.mp4"));
        assert_eq!(p["new_path"], h.norm("b.mp4"));
    }

    #[test]
    fn linux_from_to_both_becomes_one_rename() {
        let mut h = Harness::new("linux_rename");
        h.write("a.mp4");
        h.mv("a.mp4", "b.mp4");
        h.event(0, FROM, &["a.mp4"]);
        h.event(0, TO, &["b.mp4"]);
        h.event(0, BOTH, &["a.mp4", "b.mp4"]);
        h.tick(5000);
        assert_eq!(h.names(), ["video-file-renamed"]);
    }

    #[test]
    fn moved_out_or_to_trash_becomes_remove_after_window() {
        let mut h = Harness::new("trash");
        h.write("a.mp4");
        std::fs::remove_file(h.path("a.mp4")).unwrap();
        h.event(0, ANY, &["a.mp4"]);
        h.tick(500);
        assert!(h.names().is_empty(), "変更後の側を待っている間は送らない");
        h.tick(1500);
        assert_eq!(h.names(), ["video-file-removed"]);
    }

    #[test]
    fn folder_rename_moves_the_folder_and_keeps_waiting_files() {
        let mut h = Harness::new("dir_rename");
        h.write("sub/old.mp4");
        h.write("sub/copying.mp4");
        h.event(0, CREATE, &["sub/copying.mp4"]);
        h.mv("sub", "sub2");
        h.event(100, ANY, &["sub"]);
        h.event(100, ANY, &["sub2"]);
        let p = h.payload("video-dir-renamed");
        assert_eq!(p["old_dir"], h.norm("sub"));
        assert_eq!(p["new_dir"], h.norm("sub2"));
        // 書き込みを待っていたファイルは新しいパスで取り込む
        h.tick(600);
        h.tick(4000);
        assert_eq!(h.names(), ["video-dir-renamed", "video-file-created"]);
        assert_eq!(h.payload("video-file-created")["path"], h.norm("sub2/copying.mp4"));
    }

    #[test]
    fn folder_moved_out_or_to_trash_becomes_dir_removed() {
        let mut h = Harness::new("dir_trash");
        h.write("sub/a.mp4");
        std::fs::remove_dir_all(h.path("sub")).unwrap();
        h.event(0, ANY, &["sub"]);
        h.tick(2000);
        assert_eq!(h.names(), ["video-dir-removed"]);
        assert_eq!(h.payload("video-dir-removed"), serde_json::json!(h.norm("sub")));
    }

    #[test]
    fn file_moved_into_a_folder_that_is_then_renamed() {
        let mut h = Harness::new("move_then_dir_rename");
        h.write("m.mp4");
        std::fs::create_dir_all(h.path("sub")).unwrap();
        h.mv("m.mp4", "sub/m.mp4");
        h.mv("sub", "sub2");
        // 処理する時点では sub/m.mp4 はもう無い
        h.event(0, ANY, &["m.mp4"]);
        h.event(0, ANY, &["sub/m.mp4"]);
        h.event(0, ANY, &["sub"]);
        h.event(0, ANY, &["sub2"]);
        h.tick(5000);
        assert_eq!(h.names(), ["video-dir-renamed", "video-file-renamed"]);
        let p = h.payload("video-file-renamed");
        assert_eq!(p["old_path"], h.norm("m.mp4"));
        assert_eq!(p["new_path"], h.norm("sub2/m.mp4"));
    }

    #[test]
    fn folder_moved_in_imports_media_inside() {
        let mut h = Harness::new("dir_in");
        h.write("in/x.mp4");
        h.write("in/deep/y.flac");
        h.write("in/notes.txt");
        h.event(0, ANY, &["in"]);
        h.tick(500);
        h.tick(4000);
        let mut created: Vec<String> = h
            .sent
            .borrow()
            .iter()
            .filter(|(n, _)| n == "video-file-created")
            .map(|(_, v)| v["path"].as_str().unwrap().to_string())
            .collect();
        created.sort();
        assert_eq!(created, [h.norm("in/deep/y.flac"), h.norm("in/x.mp4")]);
    }

    #[test]
    fn download_renamed_from_part_waits_and_creates() {
        let mut h = Harness::new("part");
        h.write("v.mp4.part");
        h.mv("v.mp4.part", "v.mp4");
        h.event(0, ANY, &["v.mp4.part"]);
        h.event(0, ANY, &["v.mp4"]);
        h.tick(500);
        assert!(h.names().is_empty());
        h.tick(4000);
        assert_eq!(h.names(), ["video-file-created"]);
    }

    #[test]
    fn moved_into_drive_trash_is_removed_not_renamed() {
        // 監視フォルダがドライブのいちばん上だと、ゴミ箱へ入れたファイルは中の `.Trashes` へ移るだけ
        let mut h = Harness::new("drive_trash");
        h.write("a.mp4");
        h.write(".Trashes/501/keep");
        h.mv("a.mp4", ".Trashes/501/a.mp4");
        h.event(0, ANY, &["a.mp4"]);
        h.event(0, ANY, &[".Trashes/501/a.mp4"]);
        h.tick(500);
        h.tick(5000);
        assert_eq!(h.names(), ["video-file-removed"]);
        assert_eq!(h.payload("video-file-removed"), h.norm("a.mp4"));
    }

    #[test]
    fn linux_move_into_hidden_dir_is_removed() {
        let mut h = Harness::new("hidden_linux");
        h.write("a.mp4");
        h.write(".hidden/keep");
        h.mv("a.mp4", ".hidden/a.mp4");
        h.event(0, FROM, &["a.mp4"]);
        h.event(0, TO, &[".hidden/a.mp4"]);
        h.event(0, BOTH, &["a.mp4", ".hidden/a.mp4"]);
        h.tick(5000);
        assert_eq!(h.names(), ["video-file-removed"]);
    }

    #[test]
    fn put_back_from_drive_trash_is_created() {
        let mut h = Harness::new("put_back");
        h.write(".Trashes/501/a.mp4");
        h.mv(".Trashes/501/a.mp4", "a.mp4");
        h.event(0, ANY, &[".Trashes/501/a.mp4"]);
        h.event(0, ANY, &["a.mp4"]);
        h.tick(500);
        h.tick(4000);
        assert_eq!(h.names(), ["video-file-created"]);
        assert_eq!(h.payload("video-file-created")["path"], h.norm("a.mp4"));
    }

    #[test]
    fn files_in_hidden_dirs_and_hidden_files_are_ignored() {
        let mut h = Harness::new("hidden_files");
        h.write(".Trashes/501/a.mp4");
        h.write("._b.mp4");
        h.event(0, CREATE, &[".Trashes/501/a.mp4", "._b.mp4"]);
        h.tick(500);
        h.tick(4000);
        std::fs::remove_file(h.path(".Trashes/501/a.mp4")).unwrap();
        h.event(4500, EventKind::Remove(notify::event::RemoveKind::File), &[".Trashes/501/a.mp4"]);
        h.tick(9000);
        assert!(h.names().is_empty(), "{:?}", h.names());
    }

    #[test]
    fn folder_moved_in_skips_hidden_entries() {
        let mut h = Harness::new("hidden_in_dir");
        h.write("out/x.mp4");
        h.write("out/._x.mp4");
        h.write("out/.cache/y.mp4");
        h.event(0, ANY, &["out"]);
        h.tick(500);
        h.tick(4000);
        assert_eq!(h.names(), ["video-file-created"]);
        assert_eq!(h.payload("video-file-created")["path"], h.norm("out/x.mp4"));
    }

    #[test]
    fn remove_for_a_file_that_still_exists_is_ignored() {
        let mut h = Harness::new("spurious_remove");
        h.write("a.mp4");
        h.event(0, EventKind::Remove(notify::event::RemoveKind::File), &["a.mp4"]);
        h.tick(5000);
        assert!(!h.names().contains(&"video-file-removed".to_string()));
    }

    fn sig(len: u64) -> Option<FileSig> {
        Some(FileSig { len, modified: None })
    }

    #[test]
    fn pending_waits_until_size_stops_changing() {
        let t0 = Instant::now();
        let p = PathBuf::from("/w/a.mp4");
        let mut pending = PendingCreates::default();
        pending.add(p.clone(), t0);

        // 書き込み中: 大きくなり続ける間は取り込まない
        assert!(pending.poll(t0, |_| sig(10)).is_empty());
        assert!(pending.poll(t0 + Duration::from_secs(2), |_| sig(20)).is_empty());
        assert!(pending.poll(t0 + Duration::from_secs(4), |_| sig(30)).is_empty());
        // 止まってから STABLE_FOR 未満
        assert!(pending.poll(t0 + Duration::from_secs(6), |_| sig(30)).is_empty());
        // 止まってから STABLE_FOR たった
        assert_eq!(pending.poll(t0 + Duration::from_secs(7), |_| sig(30)), vec![p]);
        assert!(pending.is_empty());
    }

    #[test]
    fn pending_drops_files_that_disappear() {
        let t0 = Instant::now();
        let mut pending = PendingCreates::default();
        pending.add(PathBuf::from("/w/a.mp4"), t0);
        assert!(pending.poll(t0, |_| None).is_empty());
        assert!(pending.is_empty());
    }

    #[test]
    fn pending_keeps_waiting_on_empty_files() {
        let t0 = Instant::now();
        let mut pending = PendingCreates::default();
        pending.add(PathBuf::from("/w/a.mp4"), t0);
        pending.poll(t0, |_| sig(0));
        assert!(pending.poll(t0 + Duration::from_secs(60), |_| sig(0)).is_empty());
        assert!(!pending.is_empty());
    }

    #[test]
    fn pending_add_again_restarts_the_wait() {
        let t0 = Instant::now();
        let p = PathBuf::from("/w/a.mp4");
        let mut pending = PendingCreates::default();
        pending.add(p.clone(), t0);
        pending.poll(t0, |_| sig(5));
        pending.add(p.clone(), t0 + Duration::from_secs(2));
        // 状態を取り直してから STABLE_FOR 数える
        assert!(pending.poll(t0 + Duration::from_secs(4), |_| sig(5)).is_empty());
        assert_eq!(pending.poll(t0 + Duration::from_secs(7), |_| sig(5)), vec![p]);
    }

    #[test]
    fn normalize_event_path_composes_nfd_path_to_nfc() {
        let nfd_path = std::path::Path::new("/Users/foo/\u{304B}\u{3099}.mp4");
        assert_eq!(normalize_event_path(nfd_path), "/Users/foo/\u{304C}.mp4");
    }

    #[test]
    fn event_title_composes_nfd_stem_to_nfc() {
        let nfd_path = std::path::Path::new("/Users/foo/\u{304B}\u{3099}.mp4");
        assert_eq!(event_title(nfd_path), "\u{304C}");
    }

    #[test]
    fn event_title_handles_no_stem() {
        let path = std::path::Path::new("/");
        assert_eq!(event_title(path), "");
    }

    /// 本物の監視 (macOS は FSEvents) で、書き込み中のファイルを途中で取り込まないことを確かめる。
    /// 数秒かかるので普段は走らせない: `cargo test watcher -- --ignored`
    #[test]
    #[ignore]
    fn real_watcher_waits_for_slow_write_and_ignores_spurious_remove() {
        use std::io::Write;
        use std::sync::mpsc::channel;

        let dir = std::env::temp_dir().join(format!("watcher_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        let watched = normalize_path_str(&dir.to_string_lossy());

        let (tx, rx) = channel();
        let mut watcher = notify::recommended_watcher(tx).unwrap();
        watcher.watch(&dir, RecursiveMode::Recursive).unwrap();

        let events: Arc<Mutex<Vec<(String, serde_json::Value, Instant)>>> = Arc::default();
        let sink = Arc::clone(&events);
        let loop_dir = watched.clone();
        let th = std::thread::spawn(move || {
            let emit = |name: &str, v: serde_json::Value| {
                sink.lock().unwrap().push((name.to_string(), v, Instant::now()));
            };
            run_event_loop(&emit, &loop_dir, &rx);
        });
        std::thread::sleep(Duration::from_millis(500));

        // 2 秒かけて少しずつ書く (コピー・ダウンロードの途中)
        let file = dir.join("slow.mp4");
        let mut f = std::fs::File::create(&file).unwrap();
        for _ in 0..8 {
            f.write_all(&[0u8; 4096]).unwrap();
            f.flush().unwrap();
            std::thread::sleep(Duration::from_millis(250));
        }
        drop(f);
        let write_done = Instant::now();

        // 書き終わってすぐはまだ取り込まない
        std::thread::sleep(Duration::from_millis(1000));
        assert!(events.lock().unwrap().iter().all(|(n, _, _)| n != "video-file-created"));

        std::thread::sleep(Duration::from_millis(4000));
        {
            let ev = events.lock().unwrap();
            let created: Vec<_> = ev.iter().filter(|(n, _, _)| n == "video-file-created").collect();
            assert_eq!(created.len(), 1, "{ev:?}");
            assert!(created[0].2.duration_since(write_done) >= STABLE_FOR);
            assert_eq!(created[0].1["path"], normalize_path_str(&file.to_string_lossy()));
            // ファイルはあるので削除は送らない
            assert!(ev.iter().all(|(n, _, _)| n != "video-file-removed"), "{ev:?}");
        }

        // 消したら削除を送る
        std::fs::remove_file(&file).unwrap();
        std::thread::sleep(Duration::from_millis(1500));
        assert!(events.lock().unwrap().iter().any(|(n, _, _)| n == "video-file-removed"));

        drop(watcher);
        th.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 本物の監視で、ファイルとフォルダの名前の変更が削除と追加にならないことを確かめる。
    /// `cargo test watcher -- --ignored`
    #[test]
    #[ignore]
    fn real_watcher_reports_renames() {
        use std::sync::mpsc::channel;

        let dir = std::env::temp_dir().join(format!("watcher_rename_test_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        let dir = std::fs::canonicalize(&dir).unwrap();
        std::fs::write(dir.join("a.mp4"), b"x").unwrap();
        std::fs::write(dir.join("m.mp4"), b"x").unwrap();
        std::fs::write(dir.join("sub/in.mp4"), b"x").unwrap();
        std::thread::sleep(Duration::from_millis(300));

        let (tx, rx) = channel();
        let mut watcher = notify::recommended_watcher(tx).unwrap();
        watcher.watch(&dir, RecursiveMode::Recursive).unwrap();
        let events: Arc<Mutex<Vec<(String, serde_json::Value)>>> = Arc::default();
        let sink = Arc::clone(&events);
        let watched = normalize_path_str(&dir.to_string_lossy());
        let th = std::thread::spawn(move || {
            let emit = |n: &str, v: serde_json::Value| sink.lock().unwrap().push((n.to_string(), v));
            run_event_loop(&emit, &watched, &rx);
        });
        std::thread::sleep(Duration::from_millis(500));

        std::fs::rename(dir.join("a.mp4"), dir.join("b.mp4")).unwrap();
        std::fs::rename(dir.join("m.mp4"), dir.join("sub/m.mp4")).unwrap();
        std::fs::rename(dir.join("sub"), dir.join("sub2")).unwrap();
        std::thread::sleep(Duration::from_millis(5000));

        let ev = events.lock().unwrap().clone();
        let names: Vec<&str> = ev.iter().map(|(n, _)| n.as_str()).collect();
        // フォルダの付け替えの後に、そのフォルダへ移したファイルを新しいパスへ付け替える
        assert_eq!(names, ["video-file-renamed", "video-dir-renamed", "video-file-renamed"], "{ev:?}");
        let n = |rel: &str| normalize_path_str(&dir.join(rel).to_string_lossy());
        assert_eq!(ev[0].1["new_path"], n("b.mp4"));
        assert_eq!(ev[1].1["new_dir"], n("sub2"));
        assert_eq!(ev[2].1["old_path"], n("m.mp4"));
        assert_eq!(ev[2].1["new_path"], n("sub2/m.mp4"));

        drop(watcher);
        th.join().unwrap();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
