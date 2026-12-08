//! ホームのカードの読み込み (新着の件数・最近追加したもの・最後に見たもの・ランダム)

use rusqlite::OptionalExtension;
use serde::Serialize;
use tauri::State;
use crate::db::DbState;
use super::{VIDEO_COLUMNS, VIDEO_COLUMN_COUNT, Video, query_videos, video_from_row};

/// 新着 (`status = 'inbox'`) の件数。ホームのカード用
#[tauri::command]
pub async fn db_count_new_videos(state: State<'_, DbState>) -> Result<i64, String> {
    let conn = state.conn_read()?;
    conn.query_row("SELECT COUNT(*) FROM videos WHERE status = 'inbox'", [], |r| r.get(0))
        .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn db_get_recent_videos(state: State<'_, DbState>, limit: i64) -> Result<Vec<Video>, String> {
    let conn = state.conn_read()?;
    query_videos(&conn, "FROM videos v ORDER BY v.created_at DESC LIMIT ?1", [limit]).map_err(|e| e.to_string())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LastViewedItem {
    pub video: Video,
    pub last_viewed_at: String,
}

#[tauri::command]
pub async fn db_get_last_viewed_video(state: State<'_, DbState>) -> Result<Option<LastViewedItem>, String> {
    let conn = state.conn_read()?;
    conn.query_row(
        &format!(
            "SELECT {VIDEO_COLUMNS}, v.last_viewed_at FROM videos v
             WHERE v.last_viewed_at IS NOT NULL
             ORDER BY v.last_viewed_at DESC
             LIMIT 1"
        ),
        [],
        |r| {
            Ok(LastViewedItem {
                video: video_from_row(r)?,
                last_viewed_at: r.get(VIDEO_COLUMN_COUNT)?,
            })
        },
    )
    .optional()
    .map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn db_get_random_video(state: State<'_, DbState>) -> Result<Vec<Video>, String> {
    let conn = state.conn_read()?;
    query_videos(
        &conn,
        "FROM videos v WHERE v.media_type != 'image' AND v.status != 'missing' ORDER BY RANDOM() LIMIT 5",
        [],
    )
    .map_err(|e| e.to_string())
}
