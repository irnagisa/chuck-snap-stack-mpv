//! 1 件の値の更新 (再生回数・再生位置・評価や題名・最後に見た日時・サムネイルのパス)。
//! 開いた・再生したときは新着の印を外す

use tauri::State;
use crate::db::DbState;
use crate::commands::utils::normalize_path_str;

/// 新着 (`status = 'inbox'`) を外す SET 句。詳細を開いた・再生したときに使う (`missing` はそのまま)
pub(super) const CLEAR_NEW: &str = "status = CASE WHEN status = 'inbox' THEN 'active' ELSE status END";

#[tauri::command]
pub async fn db_increment_watch_count(
    state: State<'_, DbState>,
    video_id: i64,
) -> Result<(), String> {
    let conn = state.conn()?;
    conn.execute(
        &format!("UPDATE videos SET watch_count = watch_count + 1, {CLEAR_NEW} WHERE id = ?1"),
        [video_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_update_progress(
    state: State<'_, DbState>,
    video_id: i64,
    progress: f64,
) -> Result<(), String> {
    let conn = state.conn()?;
    conn.execute(
        "UPDATE videos SET progress = ?1, watched_at = CURRENT_TIMESTAMP WHERE id = ?2",
        rusqlite::params![progress, video_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

// フロントエンドから名前付き引数で呼ぶ Tauri コマンドのため、引数の多さは許容する
#[allow(clippy::too_many_arguments)]
#[tauri::command]
pub async fn db_update_video(
    state: State<'_, DbState>,
    video_id: i64,
    title: Option<String>,
    rating: Option<i64>,
    path: Option<String>,
    media_type: Option<String>,
    source_url: Option<String>,
    created_at: Option<String>,
) -> Result<(), String> {
    let conn = state.conn()?;
    // Build SET clause dynamically
    let mut set_parts = Vec::new();
    let mut params: Vec<rusqlite::types::Value> = Vec::new();

    if let Some(v) = title {
        set_parts.push("title = ?");
        params.push(rusqlite::types::Value::Text(v));
    }
    if let Some(v) = rating {
        set_parts.push("rating = ?");
        params.push(rusqlite::types::Value::Integer(v));
    }
    if let Some(v) = path {
        set_parts.push("path = ?");
        params.push(rusqlite::types::Value::Text(normalize_path_str(&v)));
        // パス変更時: thumbnail='' (以前の失敗マーク) をリセットして再生成対象にする
        set_parts.push("thumbnail = CASE WHEN thumbnail = '' THEN NULL ELSE thumbnail END");
    }
    if let Some(v) = media_type {
        set_parts.push("media_type = ?");
        params.push(rusqlite::types::Value::Text(v));
    }
    if let Some(v) = source_url {
        set_parts.push("source_url = ?");
        params.push(rusqlite::types::Value::Text(v));
    }
    if let Some(v) = created_at {
        set_parts.push("created_at = ?");
        params.push(rusqlite::types::Value::Text(v));
    }

    if set_parts.is_empty() {
        return Ok(());
    }

    params.push(rusqlite::types::Value::Integer(video_id));
    let sql = format!("UPDATE videos SET {} WHERE id = ?", set_parts.join(", "));
    conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_update_last_viewed(state: State<'_, DbState>, video_id: i64) -> Result<(), String> {
    let conn = state.conn()?;
    conn.execute(
        &format!("UPDATE videos SET last_viewed_at = CURRENT_TIMESTAMP, {CLEAR_NEW} WHERE id = ?1"),
        [video_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_update_video_thumbnail(
    state: State<'_, DbState>,
    video_id: i64,
    thumbnail: Option<String>,
) -> Result<(), String> {
    let conn = state.conn()?;
    conn.execute(
        "UPDATE videos SET thumbnail = ?1 WHERE id = ?2",
        rusqlite::params![thumbnail, video_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}
