//! ファイルの情報を読む: サイズと、音声の有無・映像の大きさ (この 2 つは ffprobe)

use serde::Serialize;
use std::fs;
use crate::commands::settings::SharedAppSettings;
use crate::commands::utils::{validate_media_path, validate_path};

/// ffprobe で音声ストリームの有無を確認する。
#[tauri::command]
pub async fn check_has_audio(
    app_settings: tauri::State<'_, SharedAppSettings>,
    video_path: String,
) -> Result<bool, String> {
    validate_media_path(&video_path)?;
    let ffprobe_path = {
        let s = app_settings.lock().map_err(|e| e.to_string())?;
        s.ffprobe_path.clone()
    };

    let out = tokio::process::Command::new(&ffprobe_path)
        .args([
            "-v", "quiet",
            "-select_streams", "a:0",
            "-show_entries", "stream=codec_type",
            "-of", "default=noprint_wrappers=1:nokey=1",
            &video_path,
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;

    Ok(!out.stdout.iter().all(|b| b.is_ascii_whitespace()))
}

/// ファイルサイズをバイト単位で返す。
#[tauri::command]
pub async fn get_file_size(path: String) -> Result<u64, String> {
    validate_path(&path)?;
    tokio::task::spawn_blocking(move || {
        fs::metadata(&path)
            .map(|m| m.len())
            .map_err(|e| format!("ファイルサイズ取得失敗: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 複数ファイルのサイズをバッチで返す。パスが不正な場合または存在しない場合は None。
#[tauri::command]
pub async fn get_file_sizes(paths: Vec<String>) -> Result<Vec<Option<u64>>, String> {
    tokio::task::spawn_blocking(move || {
        paths
            .iter()
            .map(|p| {
                validate_path(p)
                    .ok()
                    .and_then(|_| fs::metadata(p).ok())
                    .map(|m| m.len())
            })
            .collect()
    })
    .await
    .map_err(|e| e.to_string())
}

#[derive(Serialize)]
pub struct VideoDimensions {
    pub width: u32,
    pub height: u32,
}

/// ffprobe で動画の解像度 (width × height) を取得する。
#[tauri::command]
pub async fn get_video_dimensions(
    app_settings: tauri::State<'_, SharedAppSettings>,
    path: String,
) -> Result<VideoDimensions, String> {
    validate_media_path(&path)?;
    let ffprobe_path = {
        let s = app_settings.lock().map_err(|e| e.to_string())?;
        s.ffprobe_path.clone()
    };

    let out = tokio::process::Command::new(&ffprobe_path)
        .args([
            "-v", "quiet",
            "-select_streams", "v:0",
            "-show_entries", "stream=width,height",
            "-of", "csv=p=0",
            &path,
        ])
        .output()
        .await
        .map_err(|e| e.to_string())?;

    let stdout = String::from_utf8_lossy(&out.stdout);
    let parts: Vec<&str> = stdout.trim().split(',').collect();
    if parts.len() < 2 {
        return Err("解像度を取得できませんでした".to_string());
    }
    let width = parts[0].parse::<u32>().map_err(|e| e.to_string())?;
    let height = parts[1].parse::<u32>().map_err(|e| e.to_string())?;
    Ok(VideoDimensions { width, height })
}
