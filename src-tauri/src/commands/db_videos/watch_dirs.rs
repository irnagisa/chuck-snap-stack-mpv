//! 監視フォルダの登録・解除・一覧

use serde::Serialize;
use tauri::State;
use crate::db::DbState;
use crate::commands::utils::normalize_path_str;
use crate::db::sql::escape_like_dir;
use super::add_remove::delete_videos_with_thumbnails;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchDir {
    pub path: String,
    pub use_dir_as_category: i64,
}

#[tauri::command]
pub async fn db_add_watch_dir(
    state: State<'_, DbState>,
    path: String,
    use_dir_as_category: bool,
) -> Result<(), String> {
    // パス検証: 絶対パス・パストラバーサル禁止
    crate::commands::utils::validate_path(&path)?;
    let path = normalize_path_str(&path);
    // ルートや最上位ディレクトリ (/Volumes, /Users 等) の登録を拒否する。
    // escape_like_dir("/") が空文字になるとウォッチ削除時に全動画が消えるため、
    // パスコンポーネント数が 3 未満 (例: "/" や "/Users") は受け付けない。
    let depth = std::path::Path::new(&path).components().count();
    if depth < 3 {
        return Err(
            "ルートや最上位ディレクトリはウォッチディレクトリに登録できません (少なくとも /a/b/ 以上の深さが必要です)".to_string(),
        );
    }
    let conn = state.conn()?;
    conn.execute(
        "INSERT OR REPLACE INTO watch_dirs (path, use_dir_as_category) VALUES (?1, ?2)",
        rusqlite::params![path, use_dir_as_category as i64],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_remove_watch_dir(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    path: String,
) -> Result<(), String> {
    let path = normalize_path_str(&path);
    let conn = state.conn()?;
    let escaped = escape_like_dir(&path);
    // escape_like_dir("/") は空文字になり LIKE '/%' が全パスにマッチするため、
    // 空文字の場合は即座にエラーとして全動画誤削除を防ぐ。
    if escaped.is_empty() {
        return Err("無効なウォッチディレクトリパスです (ルートパスは指定できません)".to_string());
    }
    // Find all videos under this dir
    let mut stmt_v = conn
        .prepare("SELECT id FROM videos WHERE path LIKE ? ESCAPE '!'")
        .map_err(|e| e.to_string())?;
    let videos: Vec<i64> = stmt_v
        .query_map([format!("{escaped}/%")], |r| r.get(0))
        .map_err(|e| e.to_string())?
        .collect::<rusqlite::Result<_>>()
        .map_err(|e| e.to_string())?;
    delete_videos_with_thumbnails(&app, &conn, &videos)?;
    conn.execute("DELETE FROM watch_dirs WHERE path = ?1", [&path])
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_get_watch_dirs(state: State<'_, DbState>) -> Result<Vec<WatchDir>, String> {
    let conn = state.conn_read()?;
    let mut stmt = conn
        .prepare("SELECT path, use_dir_as_category FROM watch_dirs")
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([], |r| {
            Ok(WatchDir {
                path: r.get(0)?,
                use_dir_as_category: r.get(1)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}
