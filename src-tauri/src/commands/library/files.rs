//! メディアファイルの削除・ゴミ箱・移動・コピー・名前の変更。
//! 消す・ゴミ箱へ入れるのは、ライブラリに登録されたパスかを DB で確かめてから

use std::path::Path;
use std::fs;
use crate::commands::utils::{normalize_path_str, resolve_unique_path, validate_media_path, validate_path};
use crate::db::DbState;

/// 動画ファイルをファイルシステムから削除する。ファイルが既に存在しない場合は成功として扱う。
/// ライブラリに登録されていないパスへの削除を防ぐため、DB に存在することを事前に確認する。
#[tauri::command]
pub async fn delete_video_file(
    db_state: tauri::State<'_, DbState>,
    path: String,
) -> Result<(), String> {
    validate_media_path(&path)?;
    {
        let conn = db_state.conn()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM videos WHERE path = ?1", [&path], |r| r.get(0))
            .map_err(|e| format!("DB照会失敗: {e}"))?;
        if count == 0 {
            return Err(format!(
                "ライブラリに登録されていないファイルは削除できません: {path}"
            ));
        }
    }
    tokio::task::spawn_blocking(move || match fs::remove_file(&path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("ファイル削除失敗: {e}")),
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 動画ファイルを指定ディレクトリへ移動し、新しいパスを返す。
/// 移動先に同名ファイルが存在する場合は連番サフィックスを付与する。
#[tauri::command]
pub async fn move_video_file(source_path: String, dest_dir: String) -> Result<String, String> {
    // パス検証
    validate_media_path(&source_path)?;
    validate_path(&dest_dir)?;

    let source = std::path::Path::new(&source_path);

    // シンボリックリンクはセキュリティリスクのため拒否する
    let src_meta = source
        .symlink_metadata()
        .map_err(|e| format!("元ファイルのメタデータ取得失敗: {e}"))?;
    if src_meta.file_type().is_symlink() {
        return Err("シンボリックリンクは操作できません".to_string());
    }
    let filename = source.file_name()
        .ok_or_else(|| "invalid filename".to_string())?;

    // ファイル名にパス区切り文字・NULL バイトが含まれていないことを確認 (パストラバーサル対策)
    let filename_str = filename.to_string_lossy();
    if filename_str.contains('/') || filename_str.contains('\\') || filename_str.contains('\0') {
        return Err("ファイル名にパス区切り文字が含まれています".to_string());
    }

    // すでに正しいディレクトリにある場合はスキップ
    let source_parent = source.parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
    let dest_dir_norm = dest_dir.trim_end_matches('/').to_string();
    if source_parent.trim_end_matches('/') == dest_dir_norm.as_str() {
        return Ok(source_path);
    }

    let dest_base = std::path::Path::new(&dest_dir);
    let dest_path = resolve_unique_path(&dest_base.join(&*filename_str));

    // 最終的な移動先が dest_base の配下にあることを確認 (パストラバーサル対策)
    if let Ok(canon_base) = dest_base.canonicalize() {
        let check_parent = dest_path.parent().unwrap_or(&dest_path);
        let canon_parent = check_parent.canonicalize().unwrap_or_else(|_| check_parent.to_path_buf());
        if !canon_parent.starts_with(&canon_base) {
            return Err("移動先がディレクトリ外です".to_string());
        }
    }

    tokio::fs::create_dir_all(&dest_dir).await.map_err(|e| e.to_string())?;

    // dest_path をアトミックに確保する (TOCTOU 防止 & 既存ファイル上書き防止)
    // resolve_unique_path と rename/copy の間に別プロセスがファイルを作成しても
    // AlreadyExists エラーで即時終了し、既存ファイルを絶対に上書きしない。
    let placeholder = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest_path)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("移動先に同名ファイルが既に存在します: {}", dest_path.display())
            } else {
                e.to_string()
            }
        })?;

    // rename を試みる (同一デバイス): プレースホルダーをアトミックに置換する
    if tokio::fs::rename(&source, &dest_path).await.is_ok() {
        // rename 成功: placeholder fd は置換済みの旧 inode を指す (drop で OS が解放)
        drop(placeholder);
        let canonical_dest = tokio::fs::canonicalize(&dest_path)
            .await
            .map_err(|e| format!("移動先の正規化失敗: {e}"))?;
        if let Ok(canon_base) = dest_base.canonicalize() {
            if !canonical_dest.starts_with(&canon_base) {
                log::error!("[move_video_file] rename 後に移動先がディレクトリ外と判明: {:?}", canonical_dest);
                return Err("移動先がディレクトリ外に解決されました".to_string());
            }
        }
        return Ok(normalize_path_str(&canonical_dest.to_string_lossy()));
    }

    // rename 失敗 (クロスデバイス) → placeholder fd を保持したまま直接書き込む
    // fd を保持し続けることで dest_path の専有を維持し TOCTOU を排除する
    {
        let src_size = tokio::fs::metadata(&source)
            .await
            .map_err(|e| format!("元ファイルのメタデータ取得失敗: {e}"))?
            .len();
        let mut src_file = tokio::fs::File::open(&source)
            .await
            .map_err(|e| format!("元ファイルのオープン失敗: {e}"))?;
        let mut dest_file = placeholder;
        if let Err(e) = tokio::io::copy(&mut src_file, &mut dest_file).await {
            drop(dest_file);
            let _ = tokio::fs::remove_file(&dest_path).await;
            return Err(format!("クロスデバイスコピー失敗: {e}"));
        }
        drop(dest_file);
        let dst_size = tokio::fs::metadata(&dest_path)
            .await
            .map_err(|e| format!("コピー先のメタデータ取得失敗: {e}"))?
            .len();
        if src_size != dst_size {
            let _ = tokio::fs::remove_file(&dest_path).await;
            return Err(
                "クロスデバイス移動でコピーが不完全でした。元ファイルは保持されています。"
                    .to_string(),
            );
        }
        // コピー後: symlink 置換 TOCTOU でコピー先がディレクトリ外に逸脱していないか再確認
        let canonical_dest = tokio::fs::canonicalize(&dest_path)
            .await
            .map_err(|e| format!("コピー先の正規化失敗: {e}"))?;
        if let Ok(canon_base) = dest_base.canonicalize() {
            if !canonical_dest.starts_with(&canon_base) {
                let _ = tokio::fs::remove_file(&dest_path).await;
                return Err("移動先がディレクトリ外に解決されました".to_string());
            }
        }
        tokio::fs::remove_file(&source)
            .await
            .map_err(|e| format!("元ファイルの削除失敗 (コピー先にデータは存在します): {e}"))?;
        Ok(normalize_path_str(&canonical_dest.to_string_lossy()))
    }
}

/// 動画ファイルを指定ディレクトリへコピーし、新しいパスを返す。
/// コピー先に同名ファイルが存在する場合は連番サフィックスを付与する。
#[tauri::command]
pub async fn copy_video_file(source_path: String, dest_dir: String) -> Result<String, String> {
    // パス検証
    validate_media_path(&source_path)?;
    validate_path(&dest_dir)?;

    let source = std::path::Path::new(&source_path);

    // シンボリックリンクはセキュリティリスクのため拒否する
    let src_meta = source
        .symlink_metadata()
        .map_err(|e| format!("元ファイルのメタデータ取得失敗: {e}"))?;
    if src_meta.file_type().is_symlink() {
        return Err("シンボリックリンクは操作できません".to_string());
    }

    let filename = source
        .file_name()
        .ok_or_else(|| "invalid filename".to_string())?;

    // ファイル名にパス区切り文字・NULL バイトが含まれていないことを確認 (パストラバーサル対策)
    let filename_str = filename.to_string_lossy();
    if filename_str.contains('/') || filename_str.contains('\\') || filename_str.contains('\0') {
        return Err("ファイル名にパス区切り文字が含まれています".to_string());
    }

    let dest_base = std::path::Path::new(&dest_dir);
    let dest_path = resolve_unique_path(&dest_base.join(&*filename_str));

    // 最終的なコピー先が dest_base の配下にあることを確認 (パストラバーサル対策)
    if let Ok(canon_base) = dest_base.canonicalize() {
        let check_parent = dest_path.parent().unwrap_or(&dest_path);
        let canon_parent = check_parent.canonicalize().unwrap_or_else(|_| check_parent.to_path_buf());
        if !canon_parent.starts_with(&canon_base) {
            return Err("コピー先がディレクトリ外です".to_string());
        }
    }

    tokio::fs::create_dir_all(&dest_dir)
        .await
        .map_err(|e| e.to_string())?;

    // dest_path をアトミックに確保する (TOCTOU 防止 & 既存ファイル上書き防止)
    // resolve_unique_path と copy の間に別プロセスがファイルを作成しても
    // AlreadyExists エラーで即時終了し、既存ファイルを絶対に上書きしない。
    let mut dest_file = tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&dest_path)
        .await
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::AlreadyExists {
                format!("コピー先に同名ファイルが既に存在します: {}", dest_path.display())
            } else {
                e.to_string()
            }
        })?;

    // placeholder fd を保持したまま書き込む (fd 保持中は dest_path を専有)
    let mut src_file = tokio::fs::File::open(&source)
        .await
        .map_err(|e| e.to_string())?;
    if let Err(e) = tokio::io::copy(&mut src_file, &mut dest_file).await {
        drop(dest_file);
        let _ = tokio::fs::remove_file(&dest_path).await;
        return Err(e.to_string());
    }
    drop(dest_file);

    // コピー後に正規化し、symlink 置換 TOCTOU でコピー先がディレクトリ外に逸脱していないか再確認
    let canonical = tokio::fs::canonicalize(&dest_path)
        .await
        .map_err(|e| format!("コピー先の正規化失敗: {e}"))?;
    if let Ok(canon_base) = dest_base.canonicalize() {
        if !canonical.starts_with(&canon_base) {
            let _ = tokio::fs::remove_file(&dest_path).await;
            return Err("コピー先がディレクトリ外に解決されました".to_string());
        }
    }
    Ok(normalize_path_str(&canonical.to_string_lossy()))
}

/// 複数の動画ファイルを一括削除する。各ファイルの削除成否を (path, success) の配列で返す。
/// ライブラリに登録されているパスのみ削除を許可する。
#[tauri::command]
pub async fn delete_multiple_video_files(
    db_state: tauri::State<'_, DbState>,
    paths: Vec<String>,
) -> Result<Vec<(String, bool)>, String> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    // DB に登録済みのパスを一括照会して許可リストを作成する
    let registered: std::collections::HashSet<String> = {
        let conn = db_state.conn()?;
        let mut set = std::collections::HashSet::new();
        for chunk in paths.chunks(400) {
            let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let params: Vec<rusqlite::types::Value> =
                chunk.iter().map(|p| rusqlite::types::Value::Text(p.clone())).collect();
            let mut stmt = conn
                .prepare(&format!("SELECT path FROM videos WHERE path IN ({ph})"))
                .map_err(|e| e.to_string())?;
            let iter = stmt
                .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                    r.get::<_, String>(0)
                })
                .map_err(|e| e.to_string())?;
            for p in iter {
                set.insert(p.map_err(|e| e.to_string())?);
            }
        }
        set
    };
    let results = paths
        .into_iter()
        .map(|path| {
            // パス検証失敗または DB 未登録の場合は削除せず false を返す
            if validate_media_path(&path).is_err() || !registered.contains(&path) {
                return (path, false);
            }
            let ok = fs::remove_file(&path).is_ok();
            (path, ok)
        })
        .collect();
    Ok(results)
}

/// OS のゴミ箱へ移動する。
/// macOS では NSFileManager を使う。trash クレートの既定 (Finder 経由) はオートメーション権限が要り、
/// 外付けドライブでは失敗する。NSFileManager は外付けならボリューム直下の `.Trashes/<uid>/` へ移す
pub(crate) fn move_to_os_trash(path: &Path) -> Result<(), String> {
    #[allow(unused_mut)]
    let mut ctx = trash::TrashContext::default();
    #[cfg(target_os = "macos")]
    {
        use trash::macos::{DeleteMethod, TrashContextExtMacos};
        ctx.set_delete_method(DeleteMethod::NsFileManager);
    }
    ctx.delete(path).map_err(|e| e.to_string())
}

/// 動画ファイルを OS のゴミ箱に移動する (`move_to_os_trash`)。
/// ライブラリに登録されていないパスへの操作を防ぐため、DB に存在することを事前に確認する。
#[tauri::command]
pub async fn trash_video_file(
    db_state: tauri::State<'_, DbState>,
    path: String,
) -> Result<(), String> {
    validate_media_path(&path)?;
    {
        let conn = db_state.conn()?;
        let count: i64 = conn
            .query_row("SELECT COUNT(*) FROM videos WHERE path = ?1", [&path], |r| r.get(0))
            .map_err(|e| format!("DB照会失敗: {e}"))?;
        if count == 0 {
            return Err(format!(
                "ライブラリに登録されていないファイルはゴミ箱に移動できません: {path}"
            ));
        }
    }
    tokio::task::spawn_blocking(move || {
        move_to_os_trash(Path::new(&path)).map_err(|e| format!("ゴミ箱への移動に失敗しました: {e}"))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 複数の動画ファイルを OS のゴミ箱に移動する。
/// 各ファイルの成否を (path, success) の配列で返す。
/// ライブラリに登録されているパスのみ操作を許可する。
#[tauri::command]
pub async fn trash_multiple_video_files(
    db_state: tauri::State<'_, DbState>,
    paths: Vec<String>,
) -> Result<Vec<(String, bool)>, String> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    // DB に登録済みのパスを一括照会して許可リストを作成する (spawn_blocking に渡す前に確認)
    let registered: std::collections::HashSet<String> = {
        let conn = db_state.conn()?;
        let mut set = std::collections::HashSet::new();
        for chunk in paths.chunks(400) {
            let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let params: Vec<rusqlite::types::Value> =
                chunk.iter().map(|p| rusqlite::types::Value::Text(p.clone())).collect();
            let mut stmt = conn
                .prepare(&format!("SELECT path FROM videos WHERE path IN ({ph})"))
                .map_err(|e| e.to_string())?;
            let iter = stmt
                .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                    r.get::<_, String>(0)
                })
                .map_err(|e| e.to_string())?;
            for p in iter {
                set.insert(p.map_err(|e| e.to_string())?);
            }
        }
        set
    };
    tokio::task::spawn_blocking(move || {
        paths
            .into_iter()
            .map(|path| {
                // パス検証失敗または DB 未登録の場合はゴミ箱移動せず false を返す
                if validate_media_path(&path).is_err() || !registered.contains(&path) {
                    return (path, false);
                }
                match move_to_os_trash(Path::new(&path)) {
                    Ok(()) => (path, true),
                    Err(e) => {
                        log::warn!("[trash_multiple_video_files] ゴミ箱へ移せませんでした: {path}: {e}");
                        (path, false)
                    }
                }
            })
            .collect::<Vec<_>>()
    })
    .await
    .map(Ok)
    .map_err(|e| e.to_string())?
}

/// 動画ファイルを同じディレクトリ内でリネームし、新しいパスを返す。
#[tauri::command]
pub async fn rename_video_file(old_path: String, new_name: String) -> Result<String, String> {
    validate_media_path(&old_path)?;

    // ファイル名のバリデーション
    let trimmed = new_name.trim();
    if trimmed.is_empty() {
        return Err("ファイル名が空です".to_string());
    }
    if trimmed.contains('/') || trimmed.contains('\\') || trimmed.contains('\0') {
        return Err("ファイル名にパス区切り文字が含まれています".to_string());
    }

    let old = Path::new(&old_path);
    let dir = old.parent().ok_or_else(|| "親ディレクトリが取得できません".to_string())?;
    let new_path = dir.join(trimmed);

    // パストラバーサル対策: 親ディレクトリが変わらないことを確認
    if new_path.parent().map(|p| p != dir).unwrap_or(true) {
        return Err("ファイル名にパス区切り文字が含まれています".to_string());
    }

    // create_new で排他的にプレースホルダーを作成し、new_path の「予約」を確保する。
    // プレースホルダーを保持したまま rename を呼び出すことで、
    // 「delete → rename」間に外部プロセスがファイルを作成できる TOCTOU ウィンドウを排除する。
    // rename は new_path (= プレースホルダー) をアトミックに入力ファイルの内容で置き換える。
    // rename 後、_placeholder の fd は unlink 済みの空 inode を指し、
    // スコープ終了時に OS が自動解放する。
    match tokio::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&new_path)
        .await
    {
        Ok(_placeholder) => {
            // プレースホルダーを保持したまま rename を実行する。
            // rename が失敗した場合はプレースホルダーを除去して元の状態に戻す。
            if let Err(e) = tokio::fs::rename(&old, &new_path).await {
                let _ = tokio::fs::remove_file(&new_path).await;
                return Err(e.to_string());
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            return Err(format!("同名のファイルがすでに存在します: {}", trimmed));
        }
        Err(e) => return Err(e.to_string()),
    }

    Ok(new_path.to_string_lossy().into_owned())
}
