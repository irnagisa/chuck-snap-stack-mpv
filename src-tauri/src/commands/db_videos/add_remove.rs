//! ライブラリへの追加と削除。消すときはサムネイルのファイルも消す

use rusqlite::OptionalExtension;
use tauri::State;
use crate::db::DbState;
use crate::commands::storage;
use crate::commands::utils::{media_type_for_path, normalize_path_str};

/// 動画の行を消す。タグ付け・プレイリスト・解析結果のキャッシュは外部キーの CASCADE で一緒に消え、
/// グループの代表からは外れる (SET NULL)。まとめて消すときは呼び出し側でトランザクションにする
pub(crate) fn delete_videos(conn: &rusqlite::Connection, ids: &[i64]) -> rusqlite::Result<()> {
    const BATCH: usize = 400;
    for chunk in ids.chunks(BATCH) {
        let ph = vec!["?"; chunk.len()].join(", ");
        conn.execute(&format!("DELETE FROM videos WHERE id IN ({ph})"), rusqlite::params_from_iter(chunk))?;
    }
    Ok(())
}

/// 動画の行を消し、どこからも使われなくなったサムネイルのファイルも消す
pub(super) fn delete_videos_with_thumbnails(
    app: &tauri::AppHandle,
    conn: &rusqlite::Connection,
    ids: &[i64],
) -> Result<(), String> {
    if ids.is_empty() {
        return Ok(());
    }
    let thumbs = storage::thumbnails_for_ids(conn, ids)?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    delete_videos(&tx, ids).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    storage::remove_unreferenced_thumbnails(conn, &storage::thumbnail_roots(app), &thumbs);
    Ok(())
}

#[tauri::command]
pub async fn db_delete_video(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    video_id: i64,
) -> Result<(), String> {
    delete_videos_with_thumbnails(&app, &*state.conn()?, &[video_id])
}

#[tauri::command]
pub async fn db_remove_video(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    video_id: i64,
) -> Result<(), String> {
    delete_videos_with_thumbnails(&app, &*state.conn()?, &[video_id])
}

#[tauri::command]
pub async fn db_remove_multiple(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    video_ids: Vec<i64>,
) -> Result<(), String> {
    delete_videos_with_thumbnails(&app, &*state.conn()?, &video_ids)
}

#[tauri::command]
pub async fn db_add_video_from_path(
    state: State<'_, DbState>,
    path: String,
    title: String,
    source_url: Option<String>,
    source_type: Option<String>,
) -> Result<Option<i64>, String> {
    let path = normalize_path_str(&path);
    let media_type = media_type_for_path(&path);
    let st = source_type.as_deref().unwrap_or("download");
    let conn = state.conn()?;
    conn.execute(
        "INSERT OR IGNORE INTO videos (path, title, media_type, source_url, status, source_type) VALUES (?1, ?2, ?3, ?4, 'inbox', ?5)",
        rusqlite::params![path, title, media_type, source_url, st],
    )
    .map_err(|e| e.to_string())?;
    // ウォッチャーが先に行を挿入していた場合、INSERT OR IGNORE は無視されるため
    // source_url が指定されていれば UPDATE で確実に保存する
    if let Some(ref url) = source_url {
        conn.execute(
            "UPDATE videos SET source_url = ?1, source_type = COALESCE(source_type, ?3) WHERE path = ?2",
            rusqlite::params![url, path, st],
        )
        .map_err(|e| e.to_string())?;
    }
    let id: Option<i64> = conn
        .query_row("SELECT id FROM videos WHERE path = ?1", [&path], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    Ok(id)
}

#[tauri::command]
pub async fn db_remove_video_by_path(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    path: String,
) -> Result<(), String> {
    let path = normalize_path_str(&path);
    let conn = state.conn()?;
    let id: Option<i64> = conn
        .query_row("SELECT id FROM videos WHERE path = ?1", [&path], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    match id {
        Some(video_id) => delete_videos_with_thumbnails(&app, &conn, &[video_id]),
        None => Ok(()),
    }
}
