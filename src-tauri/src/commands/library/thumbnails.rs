//! 画像を作る: サムネイル・音声の波形・指定した位置のフレーム (ffmpeg、WebP で書き出す)

use serde::Serialize;
use std::path::{Path, PathBuf};
use crate::commands::settings::SharedAppSettings;
use crate::commands::utils::{AUDIO_EXTENSIONS, IMAGE_EXTENSIONS, validate_image_output_path, validate_media_path, validate_video_path};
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

/// 動画を代表するフレームの位置 (秒)。None は先頭のフレーム。
/// 1 秒未満の動画はシーク先が終わりを超えて何も書き出されないことがあるので、シークしない
pub(crate) fn representative_seek(duration: Option<f64>) -> Option<f64> {
    match duration {
        Some(d) if d >= 5.0 => Some(5.0),
        Some(d) if d >= 1.0 => Some((d * 0.1).max(0.5)),
        _ => None,
    }
}

/// 動画のフレームを 1 枚サムネイルにする。
/// まず `seek` 以降の最初のキーフレームを使う (手前のキーフレームから復号せずに済むので数倍速い)。
/// 無ければ `seek` ちょうどのフレーム、それも駄目なら先頭のフレームにする
async fn video_frame_thumbnail(
    ffmpeg_path: &str,
    video_path: &str,
    seek: Option<f64>,
    output_path: &str,
) -> Result<(), String> {
    let frame = ["-i", video_path, "-frames:v", "1", "-vf", "scale=320:-2"];
    if let Some(ss) = seek {
        let ss = ss.to_string();
        for before in [&["-skip_frame", "nokey", "-ss", &ss][..], &["-ss", &ss][..]] {
            if ffmpeg_to_webp(ffmpeg_path, &[before, &frame[..]].concat(), output_path).await.is_ok() {
                return Ok(());
            }
        }
    }
    ffmpeg_to_webp(ffmpeg_path, &frame, output_path).await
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

    video_frame_thumbnail(&ffmpeg_path, &video_path, representative_seek(duration), &output_path).await?;
    Ok(ThumbnailResult { thumbnail_path: output_path, duration, has_audio })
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn representative_seek_by_duration() {
        assert_eq!(representative_seek(Some(60.0)), Some(5.0));
        assert_eq!(representative_seek(Some(2.0)), Some(0.5));
        assert_eq!(representative_seek(Some(0.5)), None);
        assert_eq!(representative_seek(None), None);
    }

    /// キーフレームが先頭にしかない動画でも、シークした位置のフレームで作れる
    #[tokio::test]
    #[ignore = "ffmpeg が必要"]
    async fn real_ffmpeg_thumbnail_with_and_without_keyframe_after_seek() {
        let dir = std::env::temp_dir().join(format!("css-thumb-it-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for gop in ["30", "999"] {
            let video = dir.join(format!("g{gop}.mp4")).to_string_lossy().into_owned();
            let ok = std::process::Command::new("ffmpeg")
                .args(["-y", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=640x360:r=30:d=7"])
                .args(["-c:v", "libx264", "-g", gop, "-sc_threshold", "0", &video])
                .status()
                .unwrap()
                .success();
            assert!(ok);
            let out = dir.join(format!("g{gop}.webp")).to_string_lossy().into_owned();
            video_frame_thumbnail("ffmpeg", &video, Some(5.0), &out).await.unwrap();
            assert_eq!(image::open(&out).unwrap().width(), 320, "gop={gop}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
