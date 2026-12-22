//! 変換したファイルへの引き継ぎ。元の動画にユーザーが付けた情報 (評価・タグ・視聴履歴・プレイリスト・グループなど) を、
//! 変換後のファイルの項目へ写す。変換 (`transcodeJob`) から使う

use tauri::State;
use crate::db::DbState;
use crate::commands::db_groups;

/// 変換元 `source_id` のユーザーが付けた情報を、変換後のファイル `target_id` へ写す。
///
/// 写すもの: タイトル・評価・追加日・カテゴリ・新着かどうか (inbox / active)・視聴履歴
/// (最終視聴・再生位置・視聴回数)・取得元 (source_url / source_type)・音量の補正・タグ・
/// グループとプレイリスト (どちらも元のすぐ後ろ)。
/// 写さないもの: パス・長さ・サムネイル・音声の有無・サイズと、解析キャッシュ (中身が変わるため)。
/// グループの代表は、元ファイルを消すときだけ `take_over_group_cover` で移す
pub(crate) fn inherit_video_metadata(
    conn: &rusqlite::Connection,
    source_id: i64,
    target_id: i64,
) -> Result<(), String> {
    if source_id == target_id {
        return Err("変換元と変換後が同じ動画です".to_string());
    }
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let updated = tx
        .execute(
            "UPDATE videos SET
                title          = COALESCE(s.title, videos.title),
                rating         = s.rating,
                created_at     = s.created_at,
                category_id    = s.category_id,
                status         = CASE WHEN s.status = 'missing' THEN videos.status ELSE s.status END,
                watched_at     = s.watched_at,
                progress       = s.progress,
                watch_count    = s.watch_count,
                last_viewed_at = s.last_viewed_at,
                source_url     = COALESCE(s.source_url, videos.source_url),
                source_type    = COALESCE(s.source_type, videos.source_type),
                volume_offset  = s.volume_offset
             FROM (SELECT * FROM videos WHERE id = ?1) AS s
             WHERE videos.id = ?2",
            rusqlite::params![source_id, target_id],
        )
        .map_err(|e| e.to_string())?;
    if updated == 0 {
        return Err("変換元か変換後の動画がライブラリに見つかりません".to_string());
    }
    tx.execute(
        "INSERT OR IGNORE INTO video_tags (video_id, tag_id)
         SELECT ?2, tag_id FROM video_tags WHERE video_id = ?1",
        rusqlite::params![source_id, target_id],
    )
    .map_err(|e| e.to_string())?;
    db_groups::insert_after(&tx, source_id, target_id).map_err(|e| e.to_string())?;
    insert_after_in_playlists(&tx, source_id, target_id).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// 元が入っているプレイリストそれぞれで、`target_id` を元のすぐ後ろに入れる (後ろの項目は 1 つずつずらす)。
/// すでに入っているプレイリストはそのまま
pub(super) fn insert_after_in_playlists(
    conn: &rusqlite::Connection,
    source_id: i64,
    target_id: i64,
) -> rusqlite::Result<()> {
    let slots: Vec<(i64, i64)> = {
        let mut stmt = conn.prepare(
            "SELECT playlist_id, COALESCE(position, 0) FROM playlist_items
             WHERE video_id = ?1
               AND playlist_id NOT IN (SELECT playlist_id FROM playlist_items WHERE video_id = ?2)",
        )?;
        let rows = stmt.query_map(rusqlite::params![source_id, target_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        rows.collect::<rusqlite::Result<_>>()?
    };
    for (playlist_id, pos) in slots {
        conn.execute(
            "UPDATE playlist_items SET position = position + 1 WHERE playlist_id = ?1 AND position > ?2",
            rusqlite::params![playlist_id, pos],
        )?;
        conn.execute(
            "INSERT INTO playlist_items (playlist_id, video_id, position) VALUES (?1, ?2, ?3)",
            rusqlite::params![playlist_id, target_id, pos + 1],
        )?;
    }
    Ok(())
}

/// 元ファイルを消す前に、元がグループの代表なら変換後を代表にする
pub(crate) fn take_over_group_cover(
    conn: &rusqlite::Connection,
    source_id: i64,
    target_id: i64,
) -> Result<(), String> {
    if source_id == target_id {
        return Err("変換元と変換後が同じ動画です".to_string());
    }
    conn.execute(
        "UPDATE media_groups SET cover_video_id = ?2
         WHERE cover_video_id = ?1
           AND EXISTS (SELECT 1 FROM videos WHERE id = ?2 AND group_id = media_groups.id)",
        rusqlite::params![source_id, target_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub async fn db_inherit_video_metadata(
    state: State<'_, DbState>,
    source_id: i64,
    target_id: i64,
) -> Result<(), String> {
    inherit_video_metadata(&*state.conn()?, source_id, target_id)
}

#[tauri::command]
pub async fn db_take_over_group_cover(
    state: State<'_, DbState>,
    source_id: i64,
    target_id: i64,
) -> Result<(), String> {
    take_over_group_cover(&*state.conn()?, source_id, target_id)
}
