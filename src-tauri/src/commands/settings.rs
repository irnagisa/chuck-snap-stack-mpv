// アプリ設定の保持・更新コマンド

use std::sync::{Arc, Mutex};

use serde::Deserialize;

/// 再生中に変換 (ffmpeg) をどうするか。設定 `transcode_during_playback`
#[derive(Deserialize, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum TranscodeDuringPlayback {
    /// 優先度を下げたまま続ける
    #[default]
    Continue,
    /// 半分の時間だけ動かす (止める・動かすを短い間隔で繰り返す)
    Throttle,
    /// 再生しているあいだは止める
    Pause,
}

pub struct AppSettings {
    pub mpv_path: String,
    pub ffmpeg_path: String,
    pub ffprobe_path: String,
    pub ytdlp_path: String,
    pub transcode_during_playback: TranscodeDuringPlayback,
    /// 動画ごとの音量の差をならす。設定 `normalize_loudness`
    pub normalize_loudness: bool,
    /// ならすときの目標の音量 (LUFS)。設定 `loudness_target`
    pub loudness_target: f64,
}

pub type SharedAppSettings = Arc<Mutex<AppSettings>>;

impl AppSettings {
    pub fn new() -> SharedAppSettings {
        Arc::new(Mutex::new(AppSettings {
            mpv_path: detect_mpv_path(),
            ffmpeg_path: "ffmpeg".to_string(),
            ffprobe_path: "ffprobe".to_string(),
            ytdlp_path: String::new(),
            transcode_during_playback: TranscodeDuringPlayback::default(),
            normalize_loudness: true,
            loudness_target: super::loudness::DEFAULT_TARGET_LUFS,
        }))
    }
}

/// macOS/Linux/Windows の一般的なインストール場所を順に試し、最初に見つかったパスを返す。
/// 見つからない場合は "mpv" / "mpv.exe"（PATH 依存）を返す。
fn detect_mpv_path() -> String {
    #[cfg(unix)]
    const CANDIDATES: &[&str] = &[
        "/opt/homebrew/bin/mpv",  // Apple Silicon Homebrew
        "/usr/local/bin/mpv",     // Intel Homebrew
        "/usr/bin/mpv",
    ];
    #[cfg(windows)]
    const CANDIDATES: &[&str] = &[
        r"C:\Program Files\mpv\mpv.exe",
        r"C:\Program Files (x86)\mpv\mpv.exe",
        r"C:\tools\mpv\mpv.exe",  // Chocolatey
        // Scoop は PATH に入るため "mpv.exe" にフォールスルー
    ];
    for path in CANDIDATES {
        if std::path::Path::new(path).exists() {
            return path.to_string();
        }
    }
    #[cfg(windows)]
    return "mpv.exe".to_string();
    #[cfg(not(windows))]
    return "mpv".to_string();
}

/// 自動検出した mpv パスをフロントエンドに返す。
#[tauri::command]
pub async fn get_default_mpv_path() -> String {
    detect_mpv_path()
}

/// 指定パスがファイルとして存在するか確認する。
/// ネットワークドライブ等では stat() が長時間ブロックしうるため、
/// tokio ワーカースレッドを塞がないよう spawn_blocking 経由で実行する。
#[tauri::command]
pub async fn path_exists(path: String) -> bool {
    tokio::task::spawn_blocking(move || std::path::Path::new(&path).exists())
        .await
        .unwrap_or(false)
}

/// 実行ファイルパスを検証する。
/// - NULL バイト・改行文字を拒否
/// - `..` を含む相対パスを拒否 (PATH ハイジャック防止)
/// - 絶対パスの場合はファイル存在・実行権限を確認
fn validate_executable_path(path: &str, name: &str) -> Result<(), String> {
    if path.is_empty() {
        return Err(format!("{name} のパスが空です"));
    }
    if path.contains('\0') || path.contains('\n') || path.contains('\r') {
        return Err(format!("{name} のパスに無効な文字が含まれています"));
    }
    // `..` コンポーネントを含むパスは PATH ハイジャックに悪用される恐れがある
    for component in std::path::Path::new(path).components() {
        if component == std::path::Component::ParentDir {
            return Err(format!("{name} のパスに '..' を含めることはできません"));
        }
    }
    // 絶対パスの場合のみ存在・実行可能チェック
    if std::path::Path::new(path).is_absolute() {
        let meta = std::fs::metadata(path)
            .map_err(|_| format!("{name} が見つかりません。パスが正しいか確認してください"))?;
        if !meta.is_file() {
            return Err(format!("{name} はファイルではありません"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o111 == 0 {
                return Err(format!("{name} は実行可能ではありません"));
            }
        }
    }
    Ok(())
}

/// フロントエンドから設定値を受け取り、Rust 側の状態を更新する。
/// 音量をならす設定が変わったら、再生中の動画にすぐ反映する
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn update_settings(
    state: tauri::State<'_, SharedAppSettings>,
    db_state: tauri::State<'_, crate::db::DbState>,
    mpv_state: tauri::State<'_, super::mpv::SharedMpvState>,
    mpv_path: String,
    ffmpeg_path: String,
    ffprobe_path: String,
    ytdlp_path: String,
    transcode_during_playback: TranscodeDuringPlayback,
    normalize_loudness: Option<bool>,
    loudness_target: Option<f64>,
) -> Result<(), String> {
    validate_executable_path(&mpv_path, "mpv")?;
    validate_executable_path(&ffmpeg_path, "ffmpeg")?;
    validate_executable_path(&ffprobe_path, "ffprobe")?;
    // ytdlp_path は空可（PATH 依存）なので空の場合はスキップ
    if !ytdlp_path.is_empty() {
        validate_executable_path(&ytdlp_path, "yt-dlp")?;
    }

    let loudness_changed = {
        let mut s = state.lock().map_err(|e| e.to_string())?;
        s.mpv_path = mpv_path;
        s.ffmpeg_path = ffmpeg_path;
        s.ffprobe_path = ffprobe_path;
        s.ytdlp_path = ytdlp_path;
        s.transcode_during_playback = transcode_during_playback;
        let before = (s.normalize_loudness, s.loudness_target);
        if let Some(v) = normalize_loudness {
            s.normalize_loudness = v;
        }
        if let Some(v) = loudness_target {
            s.loudness_target = super::loudness::clamp_target(v);
        }
        before != (s.normalize_loudness, s.loudness_target)
    };
    if loudness_changed {
        super::mpv::reapply_gain(&mpv_state, &db_state, &state);
    }
    Ok(())
}
