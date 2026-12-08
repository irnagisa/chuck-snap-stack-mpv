//! 画像を作る: サムネイル・音声の波形・指定した位置のフレーム (ffmpeg、WebP で書き出す)

use serde::Serialize;
use walkdir::WalkDir;
use std::path::{Path, PathBuf};
use crate::commands::settings::SharedAppSettings;
use crate::commands::utils::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, validate_image_output_path, validate_media_path, validate_path, validate_video_path};
use crate::commands::webp_thumb::{ffmpeg_to_webp, write_webp};

#[derive(Serialize)]
pub struct ThumbnailResult {
    pub thumbnail_path: String,
    pub duration: Option<f64>,
    pub has_audio: bool,
}

/// WebP RIFF ヘッダー先頭 24 バイトを読んでアニメーション WebP か判定する。
/// VP8X チャンクのフラグビット 1 (Animation) が立っていれば true。
pub(super) fn is_animated_webp(path: &str) -> bool {
    use std::io::Read;
    let mut buf = [0u8; 24];
    let Ok(mut f) = std::fs::File::open(path) else { return false };
    let Ok(n) = f.read(&mut buf) else { return false };
    n >= 24
        && &buf[0..4] == b"RIFF"
        && &buf[8..12] == b"WEBP"
        && &buf[12..16] == b"VP8X"
        && (buf[20] & 0x02) != 0
}

/// アニメーション WebP の先頭フレームを幅 320px に縮めて返す。
/// 画像が 320px より狭いときは拡大しない。
pub(super) fn decode_first_frame(src: &Path) -> Result<image::DynamicImage, String> {
    let img = image::ImageReader::open(src)
        .map_err(|e| e.to_string())?
        .with_guessed_format()
        .map_err(|e| e.to_string())?
        .decode() // アニメーション WebP は先頭フレームが返る
        .map_err(|e| e.to_string())?;
    Ok(if img.width() > 320 {
        img.resize(320, u32::MAX, image::imageops::FilterType::Triangle)
    } else {
        img
    })
}

/// アニメーション WebP から静止画のサムネイルを作る (先頭フレームを非可逆 WebP にする)
pub(super) async fn animated_webp_first_frame_thumbnail(video_path: &str, output_path: &str) -> Result<(), String> {
    let (src, out) = (PathBuf::from(video_path), output_path.to_string());
    tokio::task::spawn_blocking(move || write_webp(&decode_first_frame(&src)?, &out))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn generate_thumbnail(
    app_settings: tauri::State<'_, SharedAppSettings>,
    video_path: String,
    output_path: String,
) -> Result<ThumbnailResult, String> {
    // パス検証 (動画・音声を受け付ける)
    validate_media_path(&video_path)?;
    validate_image_output_path(&output_path)?;

    // 音声ファイルの場合はアルバムアートを抽出する
    let ext = std::path::Path::new(&video_path)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    let is_audio = AUDIO_EXTENSIONS.contains(&ext.as_str());

    let (ffmpeg_path, ffprobe_path) = {
        let s = app_settings.lock().map_err(|e| e.to_string())?;
        (s.ffmpeg_path.clone(), s.ffprobe_path.clone())
    };

    if let Some(parent) = Path::new(&output_path).parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }

    let is_image = IMAGE_EXTENSIONS.contains(&ext.as_str());

    // 画像ファイルはffprobeスキップ・シークなしでリサイズのみ
    // scale=320:-2: 高さを2の倍数に丸めることで偶数次元を保証する
    if is_image {
        // アニメーション WebP はファイルヘッダー (24 バイト) でフラグを確認する。
        // 小さいものはそのままコピーしてアニメーションを保持し、
        // 大きいものは丸ごとコピーすると元ファイルと同じ容量を食うため先頭フレームの静止画にする
        // (ffmpeg はアニメーション WebP を読めないことがあるので image クレートで先頭フレームを取り出す)
        if ext == "webp" && is_animated_webp(&video_path) {
            let size = tokio::fs::metadata(&video_path).await.map_err(|e| e.to_string())?.len();
            if size <= crate::commands::storage::MAX_THUMBNAIL_BYTES {
                tokio::fs::copy(&video_path, &output_path)
                    .await
                    .map_err(|e| e.to_string())?;
            } else {
                animated_webp_first_frame_thumbnail(&video_path, &output_path).await?;
            }
            return Ok(ThumbnailResult { thumbnail_path: output_path, duration: None, has_audio: false });
        }

        ffmpeg_to_webp(&ffmpeg_path, &["-i", &video_path, "-frames:v", "1", "-vf", "scale=320:-2"], &output_path)
            .await?;
        return Ok(ThumbnailResult { thumbnail_path: output_path, duration: None, has_audio: false });
    }

    // ffprobe で duration と音声ストリーム有無を一括取得 (1プロセス)
    let probe = tokio::process::Command::new(&ffprobe_path)
        .args([
            "-v", "quiet",
            "-print_format", "json",
            "-show_format",
            "-show_streams",
            &video_path,
        ])
        .output()
        .await
        .ok()
        .and_then(|out| serde_json::from_slice::<serde_json::Value>(&out.stdout).ok());

    let duration = probe.as_ref()
        .and_then(|v| v["format"]["duration"].as_str())
        .and_then(|s| s.parse::<f64>().ok());

    let has_audio = probe.as_ref()
        .and_then(|v| v["streams"].as_array())
        .map(|streams| {
            streams.iter().any(|s| s["codec_type"].as_str() == Some("audio"))
        })
        .unwrap_or(true);

    if is_audio {
        // 音声ファイル: 埋め込みアルバムアートを抽出し WebP へ再エンコードする
        let art = ["-i", &video_path, "-an", "-frames:v", "1", "-vf", "scale=320:-2"];
        if ffmpeg_to_webp(&ffmpeg_path, &art, &output_path).await.is_ok() {
            return Ok(ThumbnailResult { thumbnail_path: output_path, duration, has_audio: true });
        }

        // アルバムアートなし: showwavespic フィルターで波形画像を生成する
        // 背景 (#1f2937) + 緑の波形 (#4ade80) を overlay で合成する
        let wave_filter = "color=c=#1f2937:s=320x180,format=rgb24[bg];\
                           showwavespic=s=320x180:colors=#4ade80:scale=sqrt[wv];\
                           [bg][wv]overlay";
        let wave = ["-i", &video_path, "-filter_complex", wave_filter, "-frames:v", "1"];
        return match ffmpeg_to_webp(&ffmpeg_path, &wave, &output_path).await {
            Ok(()) => Ok(ThumbnailResult { thumbnail_path: output_path, duration, has_audio: true }),
            Err(e) => Err(format!("波形画像の生成に失敗しました: {e}")),
        };
    }

    // duration に応じてシーク位置を決定する
    // duration < 1秒の場合は -ss を使わずに先頭フレームを直接抽出する
    // (短い動画では -ss でシーク先がEOFを超えてffmpegが空出力で終了するため)
    let seek_secs = match duration {
        Some(d) if d >= 5.0 => Some(5.0_f64),
        Some(d) if d >= 1.0 => Some((d * 0.1_f64).max(0.5)),
        _ => None, // duration 不明または 1 秒未満: シークなし
    };

    let first_frame = ["-i", video_path.as_str(), "-frames:v", "1", "-vf", "scale=320:-2"];
    let result = match seek_secs {
        Some(ss) => {
            let ss = ss.to_string();
            let seeked = ["-ss", &ss, "-i", &video_path, "-frames:v", "1", "-vf", "scale=320:-2"];
            match ffmpeg_to_webp(&ffmpeg_path, &seeked, &output_path).await {
                Ok(()) => Ok(()),
                // シーク先で失敗した・空だった → 先頭フレームで再試行
                Err(_) => ffmpeg_to_webp(&ffmpeg_path, &first_frame, &output_path).await,
            }
        }
        None => ffmpeg_to_webp(&ffmpeg_path, &first_frame, &output_path).await,
    };
    result.map(|()| ThumbnailResult { thumbnail_path: output_path, duration, has_audio })
}

/// 音声ファイルの波形画像を強制的に生成する (アルバムアートをスキップ)。
#[tauri::command]
pub async fn generate_waveform(
    app_settings: tauri::State<'_, SharedAppSettings>,
    audio_path: String,
    output_path: String,
) -> Result<String, String> {
    validate_media_path(&audio_path)?;
    validate_image_output_path(&output_path)?;

    let ffmpeg_path = {
        let s = app_settings.lock().map_err(|e| e.to_string())?;
        s.ffmpeg_path.clone()
    };

    if let Some(parent) = Path::new(&output_path).parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }

    let wave_filter = "color=c=#1f2937:s=320x180,format=rgb24[bg];\
                       showwavespic=s=320x180:colors=#4ade80:scale=sqrt[wv];\
                       [bg][wv]overlay";
    let wave = ["-i", &audio_path, "-filter_complex", wave_filter, "-frames:v", "1"];
    match ffmpeg_to_webp(&ffmpeg_path, &wave, &output_path).await {
        Ok(()) => Ok(output_path),
        Err(e) => Err(format!("波形画像の生成に失敗しました: {e}")),
    }
}

/// 指定タイムスタンプのフレームをカスタムサムネイルとしてキャプチャする。
#[tauri::command]
pub async fn capture_frame_at(
    app_settings: tauri::State<'_, SharedAppSettings>,
    video_path: String,
    timestamp: f64,
    output_path: String,
) -> Result<(), String> {
    validate_video_path(&video_path)?;
    validate_image_output_path(&output_path)?;

    let ffmpeg_path = {
        let s = app_settings.lock().map_err(|e| e.to_string())?;
        s.ffmpeg_path.clone()
    };

    if let Some(parent) = Path::new(&output_path).parent() {
        tokio::fs::create_dir_all(parent)
            .await
            .map_err(|e| e.to_string())?;
    }

    let ts = timestamp.max(0.0).to_string();
    let status = tokio::process::Command::new(&ffmpeg_path)
        .args([
            "-y", "-ss", &ts, "-i", &video_path,
            "-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "90",
            &output_path,
        ])
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .await
        .map_err(|e| e.to_string())?;

    if status.success() {
        Ok(())
    } else {
        Err("フレームキャプチャに失敗しました".to_string())
    }
}

/// サムネイルキャッシュディレクトリ内の .jpg ファイルをすべて削除する。
/// WebP 移行時の一括クリーンアップ用。
/// アプリのキャッシュディレクトリ内であることを canonicalize で検証してから実行する。
#[tauri::command]
pub async fn cleanup_jpg_thumbnails(
    app: tauri::AppHandle,
    thumbs_dir: String,
) -> Result<u32, String> {
    use tauri::Manager;
    validate_path(&thumbs_dir)?;

    let base = std::path::Path::new(&thumbs_dir);
    if !base.exists() {
        return Ok(0);
    }

    // アプリのキャッシュディレクトリ内に収まっていることを確認
    let app_cache = app.path().app_cache_dir().map_err(|e| e.to_string())?;
    let canon_cache = app_cache.canonicalize().unwrap_or(app_cache);
    let canon_base = base
        .canonicalize()
        .map_err(|_| "サムネイルディレクトリが存在しません".to_string())?;
    if !canon_base.starts_with(&canon_cache) {
        return Err(
            "アプリのキャッシュディレクトリ外のパスは指定できません".to_string(),
        );
    }

    let mut count = 0u32;
    for entry in WalkDir::new(base).into_iter().filter_map(|e| e.ok()) {
        let path = entry.path();
        if path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.eq_ignore_ascii_case("jpg"))
            .unwrap_or(false)
        {
            let _ = tokio::fs::remove_file(path).await;
            count += 1;
        }
    }
    Ok(count)
}
