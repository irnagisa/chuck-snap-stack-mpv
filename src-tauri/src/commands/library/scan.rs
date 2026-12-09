//! フォルダのスキャン (対応する拡張子のメディアファイルを集める)

use serde::Serialize;
use walkdir::WalkDir;
use crate::commands::utils::{is_hidden_name, media_type_for_ext, normalize_path_str, validate_path};

#[derive(Serialize)]
pub struct ScannedFile {
    pub path: String,
    pub title: String,
    pub parent_dir_name: Option<String>,
    pub media_type: String,
}

#[derive(Serialize)]
pub struct ScanResult {
    pub files: Vec<ScannedFile>,
    pub errors: Vec<String>,
    pub truncated: bool,
    pub skipped_count: u32,
}

/// Core scanning logic (blocking). Call via spawn_blocking from async context.
pub fn scan_dir_core(path: &str) -> ScanResult {
    let mut files = Vec::new();
    let mut errors = Vec::new();
    let mut skipped_count: u32 = 0;
    let root = std::path::PathBuf::from(path);

    const MAX_DEPTH: usize = 10;
    const MAX_FILES: usize = 50_000;
    let mut truncated = false;

    for entry in WalkDir::new(path)
        .follow_links(false) // シンボリックリンクは追跡しない (ライブラリ外への逸脱防止)
        .max_depth(MAX_DEPTH)
        .into_iter()
        // 隠しフォルダ (外付けドライブのゴミ箱 `.Trashes` など) と隠しファイルは取り込まない
        .filter_entry(|e| e.depth() == 0 || !is_hidden_name(e.file_name()))
    {
        if files.len() >= MAX_FILES {
            truncated = true;
            break;
        }
        let entry = match entry {
            Ok(e) => e,
            Err(e) => {
                let msg = if !root.exists() {
                    format!(
                        "フォルダにアクセスできません: {} (ドライブが接続されていない可能性があります)",
                        root.display()
                    )
                } else {
                    format!("walk error: {e}")
                };
                errors.push(msg);
                continue;
            }
        };
        if !entry.file_type().is_file() {
            continue;
        }
        let ext = entry
            .path()
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| e.to_lowercase())
            .unwrap_or_default();
        let Some(media_type) = media_type_for_ext(&ext) else {
            skipped_count += 1;
            continue;
        };
        // macOS (APFS/HFS+) はファイル名を NFD 分解形で返すため、DB 保存前に NFC へ
        // 正規化する (normalize_path_str のドキュメント参照)。
        let title = normalize_path_str(
            entry
                .path()
                .file_stem()
                .and_then(|s| s.to_str())
                .unwrap_or(""),
        );
        let file_path = entry.path().to_path_buf();
        let parent_dir_name = file_path.parent().and_then(|p| {
            if p == root {
                None
            } else {
                p.file_name()
                    .and_then(|n| n.to_str())
                    .map(normalize_path_str)
            }
        });
        files.push(ScannedFile {
            path: normalize_path_str(&file_path.to_string_lossy()),
            title,
            parent_dir_name,
            media_type: media_type.to_string(),
        });
    }

    ScanResult { files, errors, truncated, skipped_count }
}

#[tauri::command]
pub async fn scan_directory(path: String) -> Result<ScanResult, String> {
    validate_path(&path)?;
    let result = tokio::task::spawn_blocking(move || -> Result<ScanResult, String> {
        Ok(scan_dir_core(&path))
    })
    .await
    .map_err(|e| e.to_string())??;

    Ok(result)
}

#[cfg(test)]
mod scan_dir_core_tests {
    use super::*;
    use std::fs;

    /// テストごとに一意な一時ディレクトリを作成し、テスト終了時に自動削除する。
    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "chuck-snap-stack-test-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            ));
            fs::create_dir_all(&dir).unwrap();
            TempDir(dir)
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn scan_dir_core_normalizes_nfd_filename_to_nfc() {
        let dir = TempDir::new("nfd");
        // NFD 分解形 (か + 濁点結合文字) のファイル名で作成する
        let nfd_name = "\u{304B}\u{3099}.mp4";
        fs::write(dir.0.join(nfd_name), b"dummy").unwrap();

        let result = scan_dir_core(dir.0.to_str().unwrap());

        assert_eq!(result.files.len(), 1);
        let nfc_title = "\u{304C}"; // NFC 合成形 (が)
        assert_eq!(result.files[0].title, nfc_title);
        assert!(
            result.files[0].path.ends_with(&format!("{nfc_title}.mp4")),
            "path should end with NFC-normalized filename, got: {}",
            result.files[0].path
        );
    }

    #[test]
    fn scan_dir_core_finds_ascii_video_file() {
        let dir = TempDir::new("ascii");
        fs::write(dir.0.join("video.mp4"), b"dummy").unwrap();

        let result = scan_dir_core(dir.0.to_str().unwrap());

        assert_eq!(result.files.len(), 1);
        assert_eq!(result.files[0].title, "video");
        assert_eq!(result.files[0].media_type, "video");
    }

    #[test]
    fn scan_dir_core_skips_hidden_dirs_and_files() {
        let dir = TempDir::new("hidden");
        fs::create_dir_all(dir.0.join(".Trashes/501")).unwrap();
        fs::write(dir.0.join(".Trashes/501/trashed.mp4"), b"dummy").unwrap();
        fs::write(dir.0.join("._video.mp4"), b"dummy").unwrap();
        fs::write(dir.0.join("video.mp4"), b"dummy").unwrap();

        let result = scan_dir_core(dir.0.to_str().unwrap());

        assert_eq!(result.files.iter().map(|f| f.title.as_str()).collect::<Vec<_>>(), ["video"]);
    }

    #[test]
    fn scan_dir_core_scans_a_root_inside_a_hidden_dir() {
        let dir = TempDir::new("hidden_root");
        let root = dir.0.join(".library");
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("video.mp4"), b"dummy").unwrap();

        let result = scan_dir_core(root.to_str().unwrap());

        assert_eq!(result.files.len(), 1);
    }

    #[test]
    fn scan_dir_core_skips_unsupported_extension() {
        let dir = TempDir::new("skip");
        fs::write(dir.0.join("notes.txt"), b"dummy").unwrap();

        let result = scan_dir_core(dir.0.to_str().unwrap());

        assert_eq!(result.files.len(), 0);
        assert_eq!(result.skipped_count, 1);
    }
}
