//! ファイルサイズの記録 (サイズ順の並び替え・整理画面が使う)

use crate::db::DbState;

/// file_size が未取得 (NULL) のレコードについてファイルサイズを取得して保存する。
/// ファイルサイズ順ソート時のみ呼ばれる。stat は DB ロック外で行う。
/// 取得に失敗したファイル (存在しない等) は NULL のまま残し、次回再試行する。
pub(crate) fn fill_missing_file_sizes(state: &DbState) -> Result<(), String> {
    let targets: Vec<(i64, String)> = {
        let conn = state.conn_read()?;
        let mut stmt = conn
            .prepare(
                "SELECT id, path FROM videos
                 WHERE file_size IS NULL
                   AND media_type != 'link'
                   AND status != 'missing'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?;
        rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };
    if targets.is_empty() {
        return Ok(());
    }

    let sizes: Vec<(i64, i64)> = targets
        .into_iter()
        .filter_map(|(id, path)| {
            std::fs::metadata(&path)
                .ok()
                .filter(|m| m.is_file())
                .map(|m| (id, m.len() as i64))
        })
        .collect();
    if sizes.is_empty() {
        return Ok(());
    }

    let conn = state.conn()?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    {
        let mut stmt = tx
            .prepare("UPDATE videos SET file_size = ?1 WHERE id = ?2 AND file_size IS NULL")
            .map_err(|e| e.to_string())?;
        for (id, size) in &sizes {
            stmt.execute(rusqlite::params![size, id]).map_err(|e| e.to_string())?;
        }
    }
    tx.commit().map_err(|e| e.to_string())
}
