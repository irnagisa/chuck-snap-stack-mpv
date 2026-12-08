//! サムネイルと音声の有無の一括更新 (取り込んだあとの裏の処理)

use serde::{Deserialize, Serialize};
use tauri::State;
use crate::db::DbState;

#[derive(Serialize)]
pub struct PendingThumbnail {
    pub id: i64,
    pub path: String,
    pub thumbnail: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ThumbnailUpdate {
    pub id: i64,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub has_audio: i64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AudioUpdate {
    pub id: i64,
    pub has_audio: i64,
}

#[tauri::command]
pub async fn db_get_pending_thumbnails(
    state: State<'_, DbState>,
    limit: i64,
) -> Result<Vec<PendingThumbnail>, String> {
    let conn = state.conn_read()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, path, thumbnail FROM videos
             WHERE thumbnail IS NULL OR has_audio IS NULL
             LIMIT ?1",
        )
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([limit], |r| {
            Ok(PendingThumbnail {
                id: r.get(0)?,
                path: r.get(1)?,
                thumbnail: r.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;
    rows.collect::<rusqlite::Result<_>>().map_err(|e| e.to_string())
}

/// .jpg サムネイルを持つ動画レコードの thumbnail を NULL にリセットする。
/// WebP 移行時に既存 .jpg サムネイルを再生成対象にするために使用する。
#[tauri::command]
pub async fn db_reset_jpg_thumbnails(
    state: State<'_, DbState>,
) -> Result<u32, String> {
    let conn = state.conn()?;
    let count = conn
        .execute(
            "UPDATE videos SET thumbnail = NULL WHERE thumbnail LIKE '%.jpg'",
            [],
        )
        .map_err(|e| e.to_string())?;
    Ok(count as u32)
}

#[tauri::command]
pub async fn db_update_thumbnails_batch(
    state: State<'_, DbState>,
    updates: Vec<ThumbnailUpdate>,
) -> Result<(), String> {
    if updates.is_empty() {
        return Ok(());
    }
    let conn = state.conn()?;

    let when_clause = updates.iter().map(|_| "WHEN ? THEN ?").collect::<Vec<_>>().join(" ");
    let id_ph = updates.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
    let sql = format!(
        "UPDATE videos SET
           thumbnail = CASE id {when_clause} ELSE thumbnail END,
           duration  = CASE id {when_clause} ELSE duration END,
           has_audio = CASE id {when_clause} ELSE has_audio END
         WHERE id IN ({id_ph})"
    );

    let mut params: Vec<rusqlite::types::Value> = Vec::new();
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
        match &u.thumbnail {
            Some(t) => params.push(rusqlite::types::Value::Text(t.clone())),
            None => params.push(rusqlite::types::Value::Null),
        }
    }
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
        match u.duration {
            Some(d) => params.push(rusqlite::types::Value::Real(d)),
            None => params.push(rusqlite::types::Value::Null),
        }
    }
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
        params.push(rusqlite::types::Value::Integer(u.has_audio));
    }
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
    }

    conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_update_audio_only_batch(
    state: State<'_, DbState>,
    updates: Vec<AudioUpdate>,
) -> Result<(), String> {
    if updates.is_empty() {
        return Ok(());
    }
    let conn = state.conn()?;

    let when_clause = updates.iter().map(|_| "WHEN ? THEN ?").collect::<Vec<_>>().join(" ");
    let id_ph = updates.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
    let sql = format!(
        "UPDATE videos SET has_audio = CASE id {when_clause} ELSE has_audio END WHERE id IN ({id_ph})"
    );

    let mut params: Vec<rusqlite::types::Value> = Vec::new();
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
        params.push(rusqlite::types::Value::Integer(u.has_audio));
    }
    for u in &updates {
        params.push(rusqlite::types::Value::Integer(u.id));
    }

    conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
        .map_err(|e| e.to_string())?;
    Ok(())
}
