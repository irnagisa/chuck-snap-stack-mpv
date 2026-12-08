//! ファイルの名前の変更・移動に合わせたパスの付け替え。移る先に別の項目があれば消す

use rusqlite::OptionalExtension;
use tauri::State;
use crate::db::DbState;
use crate::commands::utils::normalize_path_str;

/// `path` にある `exclude_id` 以外の行を消す。ファイルウォッチャーが移動先を先に見つけて
/// 別の行を入れていることがあるので、パスを書き換える前に呼ぶ
pub(crate) fn remove_conflicting_videos(
    conn: &rusqlite::Connection,
    path: &str,
    exclude_id: i64,
) -> Result<(), String> {
    conn.execute("DELETE FROM videos WHERE path = ?1 AND id != ?2", rusqlite::params![path, exclude_id])
        .map_err(|e| e.to_string())?;
    Ok(())
}

/// 動画のパスを変える。行が無ければ false
pub(super) fn move_video_path(conn: &rusqlite::Connection, video_id: i64, new_path: &str) -> Result<bool, String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    remove_conflicting_videos(&tx, new_path, video_id)?;
    // サイズは測り直す。thumbnail='' (以前の失敗の印) は戻して作り直す対象にする
    let updated = tx.execute(
        "UPDATE videos SET path = ?1, file_size = NULL,
                thumbnail = CASE WHEN thumbnail = '' THEN NULL ELSE thumbnail END
         WHERE id = ?2",
        rusqlite::params![new_path, video_id],
    )
    .map_err(|e| e.to_string())?;
    // 別のドライブへ移すと inode が変わるので、移した先のファイルで記録し直す
    crate::commands::file_identity::record_identities_for_paths(&tx, &[new_path])?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(updated > 0)
}

#[tauri::command]
pub async fn db_update_video_path(
    state: State<'_, DbState>,
    old_path: String,
    new_path: String,
) -> Result<(), String> {
    let old_path = normalize_path_str(&old_path);
    let new_path = normalize_path_str(&new_path);
    let conn = state.conn()?;
    let video_id: Option<i64> = conn
        .query_row("SELECT id FROM videos WHERE path = ?1", [&old_path], |r| r.get(0))
        .optional()
        .map_err(|e| e.to_string())?;
    if let Some(video_id) = video_id {
        move_video_path(&conn, video_id, &new_path)?;
    }
    Ok(())
}

#[tauri::command]
pub async fn db_rename_video_file(
    state: State<'_, DbState>,
    video_id: i64,
    new_path: String,
) -> Result<(), String> {
    let new_path = normalize_path_str(&new_path);
    move_video_path(&*state.conn()?, video_id, &new_path)?;
    Ok(())
}

#[tauri::command]
pub async fn db_move_video_file_db(
    state: State<'_, DbState>,
    video_id: i64,
    new_path: String,
) -> Result<(), String> {
    let new_path = normalize_path_str(&new_path);
    if !move_video_path(&*state.conn()?, video_id, &new_path)? {
        log::warn!("[db_move_video_file_db] video_id={video_id} がデータベースに存在しません");
        return Err(format!("動画 (id={video_id}) がデータベースに存在しません"));
    }
    Ok(())
}
