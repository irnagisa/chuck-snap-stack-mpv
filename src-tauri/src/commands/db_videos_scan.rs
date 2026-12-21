// スキャン・インポート・バッチウォッチャー更新コマンド

use rusqlite::OptionalExtension;
use serde::{Deserialize, Serialize};
use tauri::State;
use tauri_plugin_notification::NotificationExt;

use crate::commands::db_tags::build_category_hierarchy;
use crate::commands::file_identity::{park_conflicting, record_identities_for_paths, relink_by_identity};
use crate::commands::db_videos::delete_videos;
use crate::commands::utils::media_type_for_path;
use crate::db::sql::escape_like_dir;
use crate::commands::library::scan_dir_core;
use crate::commands::utils::normalize_path_str;
use crate::db::DbState;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanImportResult {
    pub new_count: i64,
    pub scanned_count: i64,
    pub errors: Vec<String>,
    pub truncated: bool,
    pub skipped_count: u32,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RescanResult {
    pub new_count: i64,
    pub scanned_count: i64,
    pub errors: Vec<String>,
    pub truncated: bool,
    pub skipped_count: u32,
}

#[derive(Deserialize)]
pub struct WatcherCreate {
    pub path: String,
    pub title: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatcherRename {
    pub old_path: String,
    pub new_path: String,
    pub title: String,
}

#[derive(Serialize)]
pub struct VideoIdPath {
    pub id: i64,
    pub path: String,
}

// ── helpers ───────────────────────────────────────────────────────────────────

fn get_relative_dir_path(file_path: &str, root_dir: &str) -> Option<String> {
    let norm_file = normalize_path_str(&file_path.replace('\\', "/"));
    let norm_root = normalize_path_str(root_dir.replace('\\', "/").trim_end_matches('/'));
    let dir = norm_file.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    if dir == norm_root {
        Some(String::new()) // root dir directly
    } else if dir.starts_with(&format!("{norm_root}/")) {
        Some(dir[norm_root.len() + 1..].to_string())
    } else {
        None
    }
}

fn delete_video_ids_tx(conn: &rusqlite::Connection, ids: &[i64]) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    delete_videos(&tx, ids).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

fn assign_categories_for_ids(
    conn: &rusqlite::Connection,
    video_ids: &[i64],
    watch_dirs: &[String],
) -> Result<i64, String> {
    if video_ids.is_empty() {
        return Ok(0);
    }
    // Fetch video paths
    const SELECT_BATCH: usize = 499;
    let mut rows: Vec<(i64, String)> = Vec::new();
    for chunk in video_ids.chunks(SELECT_BATCH) {
        let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let sql = format!("SELECT id, path FROM videos WHERE id IN ({ph})");
        let params: Vec<rusqlite::types::Value> =
            chunk.iter().map(|&id| rusqlite::types::Value::Integer(id)).collect();
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let batch: Vec<(i64, String)> = stmt
            .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        rows.extend(batch);
    }

    let root_dirs: Vec<String> = watch_dirs
        .iter()
        .map(|d| d.replace('\\', "/").trim_end_matches('/').to_string())
        .collect();

    let get_rel_path = |file_path: &str| -> Option<String> {
        for root in &root_dirs {
            if let Some(rel) = get_relative_dir_path(file_path, root) {
                return Some(rel);
            }
        }
        // fallback: immediate parent dir name
        let binding = file_path.replace('\\', "/");
        let parts: Vec<&str> = binding.split('/').collect();
        let name_idx = parts.len().saturating_sub(2);
        parts.get(name_idx).map(|s| s.to_string())
    };

    let unique_rel_paths: Vec<String> = {
        let mut set = std::collections::HashSet::new();
        for (_, path) in &rows {
            if let Some(rel) = get_rel_path(path) {
                if !rel.is_empty() {
                    set.insert(rel);
                }
            }
        }
        let mut v: Vec<String> = set.into_iter().collect();
        v.sort_by_key(|p| p.chars().filter(|&c| c == '/').count());
        v
    };

    let mut cat_cache = std::collections::HashMap::new();
    let mut category_id_map: std::collections::HashMap<String, i64> =
        std::collections::HashMap::new();
    for rel_path in &unique_rel_paths {
        if let Ok(Some(leaf_id)) =
            build_category_hierarchy(conn, rel_path, &mut cat_cache, "#6366f1")
        {
            category_id_map.insert(rel_path.clone(), leaf_id);
        }
    }

    // Group by category_id and batch UPDATE
    let mut category_groups: std::collections::HashMap<i64, Vec<i64>> =
        std::collections::HashMap::new();
    for (id, path) in &rows {
        let rel = get_rel_path(path);
        if let Some(cat_id) = rel.as_deref().and_then(|r| category_id_map.get(r)).copied() {
            category_groups.entry(cat_id).or_default().push(*id);
        }
    }

    const UPDATE_BATCH: usize = 498;
    let mut assigned = 0i64;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for (cat_id, ids) in &category_groups {
        for chunk in ids.chunks(UPDATE_BATCH) {
            let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let sql =
                format!("UPDATE videos SET category_id = ? WHERE id IN ({ph})");
            let mut params: Vec<rusqlite::types::Value> =
                vec![rusqlite::types::Value::Integer(*cat_id)];
            params.extend(chunk.iter().map(|&id| rusqlite::types::Value::Integer(id)));
            conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
                .map_err(|e| e.to_string())?;
            assigned += chunk.len() as i64;
        }
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(assigned)
}

// ── scan & import ─────────────────────────────────────────────────────────────

/// フォルダを登録したときの取り込み。前からあるファイルなので新着 (`inbox`) にはしない
/// (再スキャン・監視で見つかったものは新着にする)
#[tauri::command]
pub async fn db_scan_and_import(
    app: tauri::AppHandle,
    state: State<'_, DbState>,
    path: String,
    use_dir_as_category: bool,
) -> Result<ScanImportResult, String> {
    // パス検証: 絶対パス・パストラバーサル禁止・最低深度チェック
    super::utils::validate_path(&path)?;
    // scan_dir_core が返すファイルパスは NFC 正規化済みのため、prefix 比較や
    // watch_dirs.path への保存に使うルートパスも同じ形式に揃える
    let path = normalize_path_str(&path);
    if std::path::Path::new(&path).components().count() < 3 {
        return Err(
            "ルートや最上位ディレクトリはスキャン対象に指定できません".to_string(),
        );
    }
    // Step 1: Scan files (blocking I/O, don't hold DB lock)
    let path_clone = path.clone();
    let scan = tokio::task::spawn_blocking(move || scan_dir_core(&path_clone))
        .await
        .map_err(|e| e.to_string())?;

    let errors = scan.errors.clone();
    let truncated = scan.truncated;
    let skipped_count = scan.skipped_count;
    let scanned_count = scan.files.len() as i64;

    // Step 2: DB operations (acquire lock)
    let conn = state.conn()?;

    // Upsert watch_dir
    conn.execute(
        "INSERT OR REPLACE INTO watch_dirs (path, use_dir_as_category) VALUES (?1, ?2)",
        rusqlite::params![path, use_dir_as_category as i64],
    )
    .map_err(|e| e.to_string())?;

    if scan.files.is_empty() {
        return Ok(ScanImportResult {
            new_count: 0,
            scanned_count,
            errors,
            truncated,
            skipped_count,
        });
    }

    // Build category map if use_dir_as_category
    let mut category_id_map: std::collections::HashMap<String, i64> = std::collections::HashMap::new();
    if use_dir_as_category {
        let mut rel_paths: Vec<String> = scan
            .files
            .iter()
            .filter_map(|f| get_relative_dir_path(&f.path, &path))
            .filter(|p| !p.is_empty())
            .collect::<std::collections::HashSet<_>>()
            .into_iter()
            .collect();
        rel_paths.sort_by_key(|p| p.chars().filter(|&c| c == '/').count());

        if !rel_paths.is_empty() {
            let mut cat_cache = std::collections::HashMap::new();
            for rel_path in &rel_paths {
                if let Ok(Some(leaf_id)) =
                    build_category_hierarchy(&conn, rel_path, &mut cat_cache, "#6366f1")
                {
                    category_id_map.insert(rel_path.clone(), leaf_id);
                }
            }
        }
    }

    // Batch INSERT
    const INSERT_BATCH_4: usize = 249;
    let mut new_count: i64 = 0;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for chunk in scan.files.chunks(INSERT_BATCH_4) {
        let ph = chunk.iter().map(|_| "(?, ?, ?, ?, 'active', 'import')").collect::<Vec<_>>().join(", ");
        let sql = format!(
            "INSERT INTO videos (path, title, category_id, media_type, status, source_type) VALUES {ph} \
             ON CONFLICT(path) DO NOTHING"
        );
        let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() * 4);
        for file in chunk {
            let rel_path = if use_dir_as_category {
                get_relative_dir_path(&file.path, &path)
            } else {
                None
            };
            let cat_id = rel_path.as_deref().and_then(|r| category_id_map.get(r)).copied();
            params.push(rusqlite::types::Value::Text(file.path.clone()));
            params.push(rusqlite::types::Value::Text(file.title.clone()));
            match cat_id {
                Some(id) => params.push(rusqlite::types::Value::Integer(id)),
                None => params.push(rusqlite::types::Value::Null),
            }
            params.push(rusqlite::types::Value::Text(file.media_type.clone()));
        }
        let affected = conn
            .execute(&sql, rusqlite::params_from_iter(params.iter()))
            .map_err(|e| e.to_string())?;
        new_count += affected as i64;
    }
    tx.commit().map_err(|e| e.to_string())?;

    if new_count > 0 {
        if let Err(e) = app.notification()
            .builder()
            .title("インポート完了")
            .body(format!("{new_count}件のビデオをライブラリに追加しました"))
            .show()
        {
            log::warn!("[notification] インポート通知の送信に失敗しました: {e}");
        }
    }

    Ok(ScanImportResult { new_count, scanned_count, errors, truncated, skipped_count })
}

#[tauri::command]
pub async fn db_rescan_all_dirs(
    state: State<'_, DbState>,
    target_dir: Option<String>,
    download_dir: Option<String>,
) -> Result<RescanResult, String> {
    rescan_dirs(&state, target_dir, download_dir).await
}

/// 監視フォルダを読み直してライブラリに合わせる (`db_rescan_all_dirs` の中身)
async fn rescan_dirs(
    state: &DbState,
    target_dir: Option<String>,
    download_dir: Option<String>,
) -> Result<RescanResult, String> {
    // watch_dirs.path / videos.path は NFC 正規化済みで保存されているため、
    // 比較に使う入力パスも同じ形式に揃える
    let target_dir = target_dir.map(|d| normalize_path_str(&d));
    let download_dir = download_dir.map(|d| normalize_path_str(&d));
    // Step 1: Get dirs to scan from DB
    let dirs_to_scan: Vec<(String, bool)> = {
        let conn = state.conn()?;
        if let Some(ref dir) = target_dir {
            let use_cat: i64 = conn
                .query_row(
                    "SELECT use_dir_as_category FROM watch_dirs WHERE path = ?1",
                    [dir],
                    |r| r.get(0),
                )
                .unwrap_or(0);
            vec![(dir.clone(), use_cat == 1)]
        } else {
            let mut stmt = conn
                .prepare("SELECT path, use_dir_as_category FROM watch_dirs")
                .map_err(|e| e.to_string())?;
            let x = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)? == 1)))
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<_>>()
                .map_err(|e| e.to_string())?;
            x
        }
    };

    if dirs_to_scan.is_empty() {
        return Ok(RescanResult {
            new_count: 0,
            scanned_count: 0,
            errors: vec![],
            truncated: false,
            skipped_count: 0,
        });
    }

    // Step 2: Scan all directories (release DB lock while scanning)
    let mut all_errors = Vec::new();
    let mut total_truncated = false;
    let mut total_skipped = 0u32;
    let mut dir_scan_results: Vec<(String, bool, crate::commands::library::ScanResult)> = Vec::new();

    for (dir, use_cat) in &dirs_to_scan {
        let dir_clone = dir.clone();
        let scan = tokio::task::spawn_blocking(move || scan_dir_core(&dir_clone))
            .await
            .map_err(|e| e.to_string())?;
        all_errors.extend(scan.errors.iter().cloned());
        if scan.truncated {
            total_truncated = true;
        }
        total_skipped += scan.skipped_count;
        dir_scan_results.push((dir.clone(), *use_cat, scan));
    }

    // Step 3: DB operations
    let conn = state.conn()?;
    let mut total_new_count: i64 = 0;
    let mut total_scanned_count: i64 = 0;

    for (dir, use_cat, scan) in &dir_scan_results {
        total_scanned_count += scan.files.len() as i64;
        if scan.files.is_empty() {
            continue;
        }

        let prev_max_id: i64 = conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM videos", [], |r| r.get(0))
            .unwrap_or(0);

        const INSERT_BATCH_3: usize = 333;
        let mut dir_new_count: i64 = 0;
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        for chunk in scan.files.chunks(INSERT_BATCH_3) {
            // ライブラリにまだ無いパスは、アプリを閉じている間に移した・名前を変えたものかもしれない。
            // 同一性の記録と照らし合わせ、一致する項目があればそこへ移す (下の INSERT OR IGNORE は何もしない)
            let known = existing_paths(&conn, chunk.iter().map(|f| f.path.as_str()))?;
            let arrivals: Vec<(&str, &str)> = chunk
                .iter()
                .filter(|f| !known.contains(&f.path))
                .map(|f| (f.path.as_str(), f.title.as_str()))
                .collect();
            if !arrivals.is_empty() {
                relink_by_identity(&conn, &arrivals)?;
            }

            let ph = chunk.iter().map(|_| "(?, ?, ?, 'inbox', 'import')").collect::<Vec<_>>().join(", ");
            let sql = format!(
                "INSERT OR IGNORE INTO videos (path, title, media_type, status, source_type) VALUES {ph}"
            );
            let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() * 3);
            for file in chunk {
                params.push(rusqlite::types::Value::Text(file.path.clone()));
                params.push(rusqlite::types::Value::Text(file.title.clone()));
                params.push(rusqlite::types::Value::Text(file.media_type.clone()));
            }
            let affected = conn
                .execute(&sql, rusqlite::params_from_iter(params.iter()))
                .map_err(|e| e.to_string())?;
            dir_new_count += affected as i64;
            let paths: Vec<&str> = chunk.iter().map(|f| f.path.as_str()).collect();
            restore_missing_paths(&conn, &paths)?;
        }
        tx.commit().map_err(|e| e.to_string())?;
        total_new_count += dir_new_count;

        // Assign categories for new files if use_dir_as_category
        if *use_cat && dir_new_count > 0 {
            let new_ids: Vec<i64> = {
                let mut stmt = conn
                    .prepare("SELECT id FROM videos WHERE id > ?1")
                    .map_err(|e| e.to_string())?;
                let x = stmt.query_map([prev_max_id], |r| r.get(0))
                    .map_err(|e| e.to_string())?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(|e| e.to_string())?;
                x
            };
            if !new_ids.is_empty() {
                let _ = assign_categories_for_ids(&conn, &new_ids, std::slice::from_ref(dir));
            }
        }
    }

    // Step 4: Mark missing files in scanned dirs
    // 消さずに「見つからない」にする (ゴミ箱から戻す・別の場所から戻すことがあるため)。
    // アクセス可能なディレクトリのみ対象（ドライブ未接続時はスキップしてデータ保護）
    {
        let accessible_dirs: Vec<&(String, bool)> = dirs_to_scan
            .iter()
            .filter(|(d, _)| std::path::Path::new(d).is_dir())
            .collect();
        if accessible_dirs.is_empty() {
            return Ok(RescanResult {
                new_count: total_new_count,
                scanned_count: total_scanned_count,
                errors: all_errors,
                truncated: total_truncated,
                skipped_count: total_skipped,
            });
        }
        let dir_conditions: Vec<String> = accessible_dirs
            .iter()
            .map(|_| "REPLACE(path, '\\\\', '/') LIKE ? ESCAPE '!'".to_string())
            .collect();
        let dir_cond_sql = dir_conditions.join(" OR ");
        let dir_params: Vec<rusqlite::types::Value> = accessible_dirs
            .iter()
            .map(|(d, _)| rusqlite::types::Value::Text(format!("{}/%" , escape_like_dir(d))))
            .collect();

        let db_videos: Vec<(i64, String)> = {
            let sql = format!("SELECT id, path FROM videos WHERE {dir_cond_sql}");
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let x = stmt.query_map(rusqlite::params_from_iter(dir_params.iter()), |r| {
                Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
            x
        };

        if !db_videos.is_empty() {
            let missing_ids: Vec<i64> = db_videos
                .iter()
                .filter(|(_, path)| !std::path::Path::new(path).exists())
                .map(|(id, _)| *id)
                .collect();
            if !missing_ids.is_empty() {
                mark_ids_missing(&conn, &missing_ids)?;
            }
        }
    }

    // 見つけたファイルの同一性を記録し直す (取り込んだもの・中身が変わったもの)
    for (_, _, scan) in &dir_scan_results {
        let paths: Vec<&str> = scan.files.iter().map(|f| f.path.as_str()).collect();
        let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
        record_identities_for_paths(&tx, &paths)?;
        tx.commit().map_err(|e| e.to_string())?;
    }

    // Step 5 (full rescan only): Delete videos not in any registered dir
    // 「見つからない」は残す。外付けドライブが外れて監視フォルダを外したとき (db_mark_dir_missing) の項目で、
    // つなぎ直して登録し直せば戻せるため。自分で監視フォルダを外したときは db_remove_watch_dir が先に消している
    if target_dir.is_none() && !dirs_to_scan.is_empty() {
        let mut trusted_dirs: Vec<String> = dirs_to_scan.iter().map(|(d, _)| d.clone()).collect();
        if let Some(ref dl) = download_dir {
            if !dl.is_empty() {
                trusted_dirs.push(dl.clone());
            }
        }
        let registered_conditions: Vec<String> = trusted_dirs
            .iter()
            .map(|_| "REPLACE(path, '\\\\', '/') LIKE ? ESCAPE '!'".to_string())
            .collect();
        let reg_params: Vec<rusqlite::types::Value> = trusted_dirs
            .iter()
            .map(|d| rusqlite::types::Value::Text(format!("{}/%" , escape_like_dir(d))))
            .collect();
        let reg_sql = registered_conditions.join(" OR ");
        let unregistered_ids: Vec<i64> = {
            let sql = format!("SELECT id FROM videos WHERE status != 'missing' AND NOT ({reg_sql})");
            let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
            let x = stmt.query_map(rusqlite::params_from_iter(reg_params.iter()), |r| r.get(0))
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<_>>()
                .map_err(|e| e.to_string())?;
            x
        };
        if !unregistered_ids.is_empty() {
            delete_video_ids_tx(&conn, &unregistered_ids)?;
        }
    }

    Ok(RescanResult {
        new_count: total_new_count,
        scanned_count: total_scanned_count,
        errors: all_errors,
        truncated: total_truncated,
        skipped_count: total_skipped,
    })
}

#[tauri::command]
pub async fn db_assign_category_from_path(
    state: State<'_, DbState>,
    video_ids: Vec<i64>,
) -> Result<i64, String> {
    let conn = state.conn()?;
    let watch_dirs: Vec<String> = {
        let mut stmt = conn
            .prepare("SELECT path FROM watch_dirs")
            .map_err(|e| e.to_string())?;
        let x = stmt.query_map([], |r| r.get(0))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        x
    };
    assign_categories_for_ids(&conn, &video_ids, &watch_dirs)
}

// ── batch watcher update ──────────────────────────────────────────────────────

#[tauri::command]
pub async fn db_batch_watcher_update(
    state: State<'_, DbState>,
    creates: Vec<WatcherCreate>,
    removes: Vec<String>,
    renames: Vec<WatcherRename>,
) -> Result<(), String> {
    // watcher.rs 側で正規化済みだが、他の呼び出し元からも安全にできるよう
    // DB 書き込み境界でも念のため NFC 正規化を統一する
    // 追加が届いてから反映するまでの間にアプリで消した・移したファイルは取り込まない
    // (書き込みが終わるのを待ってから届くので、ミニプレイヤーで移してすぐ消すと消えた後に届く)
    let creates: Vec<WatcherCreate> = creates
        .into_iter()
        .filter(|c| std::path::Path::new(&c.path).exists())
        .map(|c| WatcherCreate { path: normalize_path_str(&c.path), title: c.title })
        .collect();
    let removes: Vec<String> = removes.iter().map(|p| normalize_path_str(p)).collect();
    let renames: Vec<WatcherRename> = renames
        .into_iter()
        .map(|r| WatcherRename {
            old_path: normalize_path_str(&r.old_path),
            new_path: normalize_path_str(&r.new_path),
            title: r.title,
        })
        .collect();

    let conn = state.conn()?;
    apply_watcher_batch(&conn, &creates, &removes, &renames)
}

/// 監視で届いた変更をライブラリに反映する (`db_batch_watcher_update` の中身)
fn apply_watcher_batch(
    conn: &rusqlite::Connection,
    creates: &[WatcherCreate],
    removes: &[String],
    renames: &[WatcherRename],
) -> Result<(), String> {
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    let conn: &rusqlite::Connection = &tx;

    // Removals: 消さずに「見つからない」にする。外付けドライブを外したとき・ゴミ箱へ入れたときなど、
    // 戻ってくることがあるため (戻ってきたら下の Creates / Renames で元に戻す)
    if !removes.is_empty() {
        let batch_size = 499;
        for chunk in removes.chunks(batch_size) {
            let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            let params: Vec<rusqlite::types::Value> = chunk
                .iter()
                .map(|p| rusqlite::types::Value::Text(p.clone()))
                .collect();
            conn.execute(
                &format!("UPDATE videos SET status = 'missing' WHERE path IN ({ph})"),
                rusqlite::params_from_iter(params.iter()),
            )
            .map_err(|e| e.to_string())?;
        }
    }

    // 同一性の記録で、現れたファイルを項目に結び付ける。名前の入れ替え・連番のずらしのように
    // イベントだけでは組が分からないものや、別の名前で戻ってきた「見つからない」もここで追える
    let arrivals: Vec<(&str, &str)> = renames
        .iter()
        .map(|r| (r.new_path.as_str(), r.title.as_str()))
        .chain(creates.iter().map(|c| (c.path.as_str(), c.title.as_str())))
        .collect();
    let relinked = relink_by_identity(conn, &arrivals)?;

    // Renames
    let mut extra_creates: Vec<WatcherCreate> = Vec::new();
    for r in renames {
        if relinked.contains(&r.new_path) {
            continue;
        }
        let video_id: Option<i64> = conn
            .query_row("SELECT id FROM videos WHERE path = ?1", [&r.old_path], |row| row.get(0))
            .optional()
            .map_err(|e| e.to_string())?;
        let Some(video_id) = video_id else {
            extra_creates.push(WatcherCreate {
                path: r.new_path.clone(),
                title: r.title.clone(),
            });
            continue;
        };
        // 移る先に別の項目がいたら、消さずに「見つからない」にしてパスを空ける
        park_conflicting(conn, &r.new_path, video_id)?;
        // 見つからなくなっていたものが、名前を変えて戻ってきたときも元に戻す
        conn.execute(
            "UPDATE videos SET path = ?1, title = ?2,
                    status = CASE WHEN status = 'missing' THEN 'active' ELSE status END
             WHERE id = ?3",
            rusqlite::params![r.new_path, r.title, video_id],
        )
        .map_err(|e| e.to_string())?;
    }

    // Creates (including extra_creates from renames)
    let all_creates: Vec<&WatcherCreate> = creates.iter().chain(extra_creates.iter()).collect();
    if !all_creates.is_empty() {
        let prev_max_id: i64 = conn
            .query_row("SELECT COALESCE(MAX(id), 0) FROM videos", [], |r| r.get(0))
            .unwrap_or(0);

        const INSERT_BATCH: usize = 332;
        for chunk in all_creates.chunks(INSERT_BATCH) {
            let ph = chunk.iter().map(|_| "(?, ?, ?, 'inbox', 'watcher')").collect::<Vec<_>>().join(", ");
            let sql =
                format!("INSERT OR IGNORE INTO videos (path, title, media_type, status, source_type) VALUES {ph}");
            let mut params: Vec<rusqlite::types::Value> = Vec::with_capacity(chunk.len() * 3);
            for f in chunk {
                let media_type = media_type_for_path(&f.path);
                params.push(rusqlite::types::Value::Text(f.path.clone()));
                params.push(rusqlite::types::Value::Text(f.title.clone()));
                params.push(rusqlite::types::Value::Text(media_type.to_string()));
            }
            conn.execute(&sql, rusqlite::params_from_iter(params.iter()))
                .map_err(|e| e.to_string())?;

            let paths: Vec<&str> = chunk.iter().map(|f| f.path.as_str()).collect();
            restore_missing_paths(conn, &paths)?;
        }

        // Check if any watch dir has use_dir_as_category=1
        let has_cat_dir: bool = conn
            .query_row(
                "SELECT use_dir_as_category FROM watch_dirs WHERE use_dir_as_category = 1 LIMIT 1",
                [],
                |r| r.get::<_, i64>(0),
            )
            .optional()
            .map_err(|e| e.to_string())?
            .is_some();

        if has_cat_dir {
            let new_ids: Vec<i64> = {
                let mut stmt = conn
                    .prepare("SELECT id FROM videos WHERE id > ?1")
                    .map_err(|e| e.to_string())?;
                let x = stmt.query_map([prev_max_id], |r| r.get(0))
                    .map_err(|e| e.to_string())?
                    .collect::<rusqlite::Result<_>>()
                    .map_err(|e| e.to_string())?;
                x
            };
            if !new_ids.is_empty() {
                let watch_dirs: Vec<String> = {
                    let mut stmt = conn
                        .prepare("SELECT path FROM watch_dirs")
                        .map_err(|e| e.to_string())?;
                    let x = stmt.query_map([], |r| r.get(0))
                        .map_err(|e| e.to_string())?
                        .collect::<rusqlite::Result<_>>()
                        .map_err(|e| e.to_string())?;
                    x
                };
                let _ = assign_categories_for_ids(conn, &new_ids, &watch_dirs);
            }
        }
    }

    // 次に名前が変わっても追えるよう、今のファイルの同一性を記録しておく
    let arrival_paths: Vec<&str> = arrivals.iter().map(|(p, _)| *p).collect();
    record_identities_for_paths(conn, &arrival_paths)?;
    tx.commit().map_err(|e| e.to_string())
}

#[tauri::command]
pub async fn db_get_videos_for_paths(
    state: State<'_, DbState>,
    paths: Vec<String>,
) -> Result<Vec<VideoIdPath>, String> {
    if paths.is_empty() {
        return Ok(vec![]);
    }
    let paths: Vec<String> = paths.iter().map(|p| normalize_path_str(p)).collect();
    let conn = state.conn_read()?;
    const BATCH: usize = 499;
    let mut results = Vec::new();
    for chunk in paths.chunks(BATCH) {
        let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let sql = format!("SELECT id, path FROM videos WHERE path IN ({ph})");
        let params: Vec<rusqlite::types::Value> = chunk
            .iter()
            .map(|p| rusqlite::types::Value::Text(p.clone()))
            .collect();
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        let rows: Vec<VideoIdPath> = stmt
            .query_map(rusqlite::params_from_iter(params.iter()), |r| {
                Ok(VideoIdPath { id: r.get(0)?, path: r.get(1)? })
            })
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        results.extend(rows);
    }
    Ok(results)
}


#[tauri::command]
pub async fn db_mark_dir_missing(
    state: State<'_, DbState>,
    dir_path: String,
) -> Result<(), String> {
    let dir_path = normalize_path_str(&dir_path);
    let conn = state.conn()?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    mark_missing_under_dir(&tx, &dir_path)?;
    tx.execute(
        "DELETE FROM watch_dirs WHERE path = ?",
        rusqlite::params![dir_path],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// 監視フォルダの中のフォルダが外へ移された・ゴミ箱へ入れられたとき、中の動画を「見つからない」にする。
/// 変わった件数を返す
#[tauri::command]
pub async fn db_mark_dir_paths_missing(state: State<'_, DbState>, dir: String) -> Result<usize, String> {
    let dir = normalize_path_str(&dir);
    let conn = state.conn()?;
    mark_missing_under_dir(&conn, &dir)
}

/// `dir` の下にある動画を「見つからない」にする。もう「見つからない」のものは数えない
fn mark_missing_under_dir(conn: &rusqlite::Connection, dir: &str) -> Result<usize, String> {
    let prefix = dir_prefix(dir);
    conn.execute(
        "UPDATE videos SET status = 'missing'
         WHERE status != 'missing' AND SUBSTR(path, 1, LENGTH(?1)) = ?1",
        rusqlite::params![prefix],
    )
    .map_err(|e| e.to_string())
}

/// `paths` のうち、もうライブラリにあるもの
fn existing_paths<'a>(
    conn: &rusqlite::Connection,
    paths: impl Iterator<Item = &'a str>,
) -> Result<std::collections::HashSet<String>, String> {
    let paths: Vec<&str> = paths.collect();
    let mut found = std::collections::HashSet::new();
    for chunk in paths.chunks(499) {
        let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let mut stmt = conn
            .prepare(&format!("SELECT path FROM videos WHERE path IN ({ph})"))
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map(rusqlite::params_from_iter(chunk.iter()), |r| r.get::<_, String>(0))
            .map_err(|e| e.to_string())?;
        for r in rows {
            found.insert(r.map_err(|e| e.to_string())?);
        }
    }
    Ok(found)
}

/// 同じパスに「見つからない」の項目があれば、戻ってきたものとして元に戻す (タグや評価はそのまま)。
/// 元が新着だったかは覚えていないので `active` にする
fn restore_missing_paths(conn: &rusqlite::Connection, paths: &[&str]) -> Result<(), String> {
    for chunk in paths.chunks(499) {
        let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        conn.execute(
            &format!("UPDATE videos SET status = 'active' WHERE status = 'missing' AND path IN ({ph})"),
            rusqlite::params_from_iter(chunk.iter()),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

fn mark_ids_missing(conn: &rusqlite::Connection, ids: &[i64]) -> Result<(), String> {
    for chunk in ids.chunks(499) {
        let ph = chunk.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        conn.execute(
            &format!("UPDATE videos SET status = 'missing' WHERE id IN ({ph})"),
            rusqlite::params_from_iter(chunk.iter()),
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// フォルダの下のパスの先頭 (区切り文字まで)。LIKE だとフォルダ名の `_` `%` が何にでも合ってしまうので、
/// これと先頭の文字列を比べる
fn dir_prefix(dir: &str) -> String {
    let sep = std::path::MAIN_SEPARATOR;
    format!("{}{sep}", dir.trim_end_matches(sep))
}

#[tauri::command]
pub async fn db_rename_watch_dir(
    state: State<'_, DbState>,
    old_path: String,
    new_path: String,
) -> Result<(), String> {
    let old_path = normalize_path_str(&old_path);
    let new_path = normalize_path_str(&new_path);
    let conn = state.conn()?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    rename_dir_prefix(&tx, &old_path, &new_path)?;
    tx.execute(
        "UPDATE watch_dirs SET path = ? WHERE path = ?",
        rusqlite::params![new_path, old_path],
    ).map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())
}

/// 監視フォルダの中のフォルダの名前が変わった・フォルダが移されたとき、中の動画のパスを付け替える
#[tauri::command]
pub async fn db_rename_dir_paths(
    state: State<'_, DbState>,
    old_dir: String,
    new_dir: String,
) -> Result<usize, String> {
    let old_dir = normalize_path_str(&old_dir);
    let new_dir = normalize_path_str(&new_dir);
    let conn = state.conn()?;
    rename_dir_prefix(&conn, &old_dir, &new_dir)
}

/// `old_dir` の下にある動画のパスを `new_dir` の下へ付け替える。付け替えた件数を返す
fn rename_dir_prefix(conn: &rusqlite::Connection, old_dir: &str, new_dir: &str) -> Result<usize, String> {
    let old_prefix = dir_prefix(old_dir);
    let new_prefix = dir_prefix(new_dir);
    conn.execute(
        "UPDATE videos SET path = ?1 || SUBSTR(path, LENGTH(?2) + 1) WHERE SUBSTR(path, 1, LENGTH(?2)) = ?2",
        rusqlite::params![new_prefix, old_prefix],
    )
    .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
use super::*;

    // NFC 合成形の "が" (U+304C) と NFD 分解形の "か" + 濁点結合文字 (U+304B U+3099)
    const NFC_GA: &str = "\u{304C}";
    const NFD_GA: &str = "\u{304B}\u{3099}";

    fn watcher_db() -> rusqlite::Connection {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        crate::db::schema::init_db(&conn).unwrap();
        conn
    }

    fn add(conn: &rusqlite::Connection, path: &str, status: &str) -> i64 {
        conn.execute("INSERT INTO videos (path, status) VALUES (?1, ?2)", [path, status]).unwrap();
        let id = conn.last_insert_rowid();
        add_tag(conn, id);
        id
    }

    fn add_tag(conn: &rusqlite::Connection, id: i64) {
        conn.execute("INSERT INTO tags (name) VALUES (?1)", [format!("tag{id}")]).unwrap();
        conn.execute("INSERT INTO video_tags (video_id, tag_id) VALUES (?1, ?2)", [id, conn.last_insert_rowid()])
            .unwrap();
    }

    fn status_of(conn: &rusqlite::Connection, id: i64) -> (String, String) {
        conn.query_row("SELECT path, status FROM videos WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
    }

    fn tag_count(conn: &rusqlite::Connection, id: i64) -> i64 {
        conn.query_row("SELECT COUNT(*) FROM video_tags WHERE video_id = ?1", [id], |r| r.get(0)).unwrap()
    }

    fn create(path: &str) -> WatcherCreate {
        WatcherCreate { path: path.to_string(), title: "t".to_string() }
    }

    #[test]
    fn watcher_remove_marks_missing_and_keeps_tags() {
        let conn = watcher_db();
        let id = add(&conn, "/w/a.mp4", "active");
        apply_watcher_batch(&conn, &[], &["/w/a.mp4".to_string()], &[]).unwrap();
        assert_eq!(status_of(&conn, id), ("/w/a.mp4".to_string(), "missing".to_string()));
        assert_eq!(tag_count(&conn, id), 1);
    }

    #[test]
    fn watcher_create_at_a_missing_path_restores_it() {
        let conn = watcher_db();
        let id = add(&conn, "/w/a.mp4", "missing");
        apply_watcher_batch(&conn, &[create("/w/a.mp4")], &[], &[]).unwrap();
        assert_eq!(status_of(&conn, id).1, "active");
        assert_eq!(tag_count(&conn, id), 1);
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM videos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 1);
    }

    #[test]
    fn watcher_create_does_not_touch_other_statuses() {
        let conn = watcher_db();
        let inbox = add(&conn, "/w/new.mp4", "inbox");
        apply_watcher_batch(&conn, &[create("/w/new.mp4"), create("/w/other.mp4")], &[], &[]).unwrap();
        assert_eq!(status_of(&conn, inbox).1, "inbox");
        let other: String =
            conn.query_row("SELECT status FROM videos WHERE path = '/w/other.mp4'", [], |r| r.get(0)).unwrap();
        assert_eq!(other, "inbox");
    }

    #[test]
    fn watcher_rename_of_a_missing_item_restores_it() {
        let conn = watcher_db();
        let id = add(&conn, "/w/a.mp4", "missing");
        let rename = WatcherRename { old_path: "/w/a.mp4".into(), new_path: "/w/b.mp4".into(), title: "b".into() };
        apply_watcher_batch(&conn, &[], &[], &[rename]).unwrap();
        assert_eq!(status_of(&conn, id), ("/w/b.mp4".to_string(), "active".to_string()));
    }

    #[test]
    fn mark_missing_under_dir_only_touches_that_dir() {
        let conn = watcher_db();
        let inside = add(&conn, "/w/a_b/x.mp4", "inbox");
        let deep = add(&conn, "/w/a_b/sub/y.mp4", "active");
        let similar = add(&conn, "/w/aXb/z.mp4", "active");
        let sibling = add(&conn, "/w/a_bc/w.mp4", "active");
        assert_eq!(mark_missing_under_dir(&conn, "/w/a_b").unwrap(), 2);
        assert_eq!(status_of(&conn, inside).1, "missing");
        assert_eq!(status_of(&conn, deep).1, "missing");
        assert_eq!(status_of(&conn, similar).1, "active");
        assert_eq!(status_of(&conn, sibling).1, "active");
        // もう「見つからない」なら数えない
        assert_eq!(mark_missing_under_dir(&conn, "/w/a_b").unwrap(), 0);
    }

    /// 一時フォルダに監視フォルダと DB を作る。戻り値の 1 つ目は監視フォルダ (NFC 済み)
    fn rescan_fixture(name: &str) -> (std::path::PathBuf, DbState) {
        let root = std::env::temp_dir().join(format!("rescan_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let lib = root.join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        let lib = std::fs::canonicalize(&lib).unwrap();
        let db = DbState::open(&root.join("db.sqlite")).unwrap();
        db.conn()
            .unwrap()
            .execute("INSERT INTO watch_dirs (path) VALUES (?1)", [normalize_path_str(&lib.to_string_lossy())])
            .unwrap();
        (lib, db)
    }

    fn id_of(db: &DbState, path: &std::path::Path) -> i64 {
        db.conn()
            .unwrap()
            .query_row("SELECT id FROM videos WHERE path = ?1", [normalize_path_str(&path.to_string_lossy())], |r| {
                r.get(0)
            })
            .unwrap()
    }

    #[tokio::test]
    async fn rescan_marks_vanished_files_missing_and_restores_them() {
        let (lib, db) = rescan_fixture("restore");
        let file = lib.join("a.mp4");
        std::fs::write(&file, b"x").unwrap();
        rescan_dirs(&db, None, None).await.unwrap();
        let id = id_of(&db, &file);
        add_tag(&db.conn().unwrap(), id);

        // ゴミ箱へ入れた: 消さずに「見つからない」
        std::fs::rename(&file, lib.parent().unwrap().join("trash.mp4")).unwrap();
        rescan_dirs(&db, None, None).await.unwrap();
        assert_eq!(status_of(&db.conn().unwrap(), id).1, "missing");
        assert_eq!(tag_count(&db.conn().unwrap(), id), 1);

        // 戻した: 元に戻る (新しい項目にならない)
        std::fs::rename(lib.parent().unwrap().join("trash.mp4"), &file).unwrap();
        let r = rescan_dirs(&db, None, None).await.unwrap();
        assert_eq!(r.new_count, 0);
        assert_eq!(status_of(&db.conn().unwrap(), id).1, "active");
        assert_eq!(tag_count(&db.conn().unwrap(), id), 1);
        let _ = std::fs::remove_dir_all(lib.parent().unwrap());
    }

    #[tokio::test]
    async fn rescan_keeps_missing_items_of_an_unregistered_dir() {
        // 外付けドライブが外れて監視フォルダを外した (db_mark_dir_missing) 後の再スキャンでも消さない
        let (lib, db) = rescan_fixture("unregistered");
        let other = lib.parent().unwrap().join("other");
        std::fs::create_dir_all(&other).unwrap();
        {
            let conn = db.conn().unwrap();
            add(&conn, &format!("{}/gone.mp4", other.display()), "missing");
            add(&conn, &format!("{}/stale.mp4", other.display()), "active");
        }
        rescan_dirs(&db, None, None).await.unwrap();
        let conn = db.conn().unwrap();
        let rows: Vec<(String, String)> = conn
            .prepare("SELECT path, status FROM videos ORDER BY path")
            .unwrap()
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        assert_eq!(rows, [(format!("{}/gone.mp4", other.display()), "missing".to_string())]);
        drop(conn);
        let _ = std::fs::remove_dir_all(lib.parent().unwrap());
    }

    /// 一時フォルダの本物のファイルを項目にし、同一性を記録する
    fn add_file(conn: &rusqlite::Connection, dir: &std::path::Path, name: &str, body: &[u8]) -> (i64, String) {
        let path = dir.join(name).to_string_lossy().into_owned();
        std::fs::write(&path, body).unwrap();
        let id = add(conn, &path, "active");
        record_identities_for_paths(conn, &[&path]).unwrap();
        (id, path)
    }

    fn temp_dir(name: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("identity_batch_{name}_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[cfg(unix)]
    #[test]
    fn watcher_swap_follows_the_files_with_the_events_fsevents_sends() {
        let dir = temp_dir("swap");
        let conn = watcher_db();
        let (a, pa) = add_file(&conn, &dir, "a.mp4", b"aaaa");
        let (b, pb) = add_file(&conn, &dir, "b.mp4", b"bb");
        let ptmp = dir.join("tmp.mp4").to_string_lossy().into_owned();
        std::fs::rename(&pa, &ptmp).unwrap();
        std::fs::rename(&pb, &pa).unwrap();
        std::fs::rename(&ptmp, &pb).unwrap();
        // 実際に FSEvents から WatchState を通して届いた並び
        let rename = WatcherRename { old_path: ptmp.clone(), new_path: pb.clone(), title: "b".into() };
        apply_watcher_batch(&conn, &[create(&pa), create(&pb)], &[], &[rename]).unwrap();
        assert_eq!(status_of(&conn, a), (pb.clone(), "active".to_string()));
        assert_eq!(status_of(&conn, b), (pa.clone(), "active".to_string()));
        assert_eq!(tag_count(&conn, a), 1);
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM videos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn watcher_shift_follows_the_files_with_the_events_fsevents_sends() {
        let dir = temp_dir("shift");
        let conn = watcher_db();
        let (e1, p1) = add_file(&conn, &dir, "ep1.mp4", b"1");
        let (e2, p2) = add_file(&conn, &dir, "ep2.mp4", b"22");
        let (e3, p3) = add_file(&conn, &dir, "ep3.mp4", b"333");
        let p4 = dir.join("ep4.mp4").to_string_lossy().into_owned();
        std::fs::rename(&p3, &p4).unwrap();
        std::fs::rename(&p2, &p3).unwrap();
        std::fs::rename(&p1, &p2).unwrap();
        let rename = WatcherRename { old_path: p1.clone(), new_path: p2.clone(), title: "ep2".into() };
        apply_watcher_batch(&conn, &[create(&p2), create(&p3), create(&p4)], &[], &[rename]).unwrap();
        assert_eq!(status_of(&conn, e1).0, p2);
        assert_eq!(status_of(&conn, e2).0, p3);
        assert_eq!(status_of(&conn, e3).0, p4);
        // どれも消えず、新しい項目もできない
        assert_eq!((tag_count(&conn, e1), tag_count(&conn, e2), tag_count(&conn, e3)), (1, 1, 1));
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM videos", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_rename_onto_an_existing_item_parks_it_instead_of_deleting() {
        // 同一性の記録が無い (Windows・記録する前) ときの名前の変更でも、移る先の項目は消さない
        let conn = watcher_db();
        let a = add(&conn, "/w/a.mp4", "active");
        let b = add(&conn, "/w/b.mp4", "active");
        let rename = WatcherRename { old_path: "/w/a.mp4".into(), new_path: "/w/b.mp4".into(), title: "b".into() };
        apply_watcher_batch(&conn, &[], &[], &[rename]).unwrap();
        assert_eq!(status_of(&conn, a).0, "/w/b.mp4");
        assert_eq!(status_of(&conn, b), (format!("/w/b.mp4#{b}"), "missing".to_string()));
        assert_eq!(tag_count(&conn, b), 1);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn rescan_follows_a_file_renamed_while_the_app_was_closed() {
        let (lib, db) = rescan_fixture("renamed_closed");
        let file = lib.join("a.mp4");
        std::fs::write(&file, b"x").unwrap();
        rescan_dirs(&db, None, None).await.unwrap();
        let id = id_of(&db, &file);
        add_tag(&db.conn().unwrap(), id);

        std::fs::create_dir_all(lib.join("sub")).unwrap();
        let moved = lib.join("sub/b.mp4");
        std::fs::rename(&file, &moved).unwrap();
        let r = rescan_dirs(&db, None, None).await.unwrap();
        assert_eq!(r.new_count, 0);
        let conn = db.conn().unwrap();
        // 同じ項目のまま移る (新着かどうかもそのまま)
        assert_eq!(status_of(&conn, id), (normalize_path_str(&moved.to_string_lossy()), "inbox".to_string()));
        assert_eq!(tag_count(&conn, id), 1);
        drop(conn);
        let _ = std::fs::remove_dir_all(lib.parent().unwrap());
    }

    #[test]
    fn rename_dir_prefix_moves_only_paths_under_the_dir() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        conn.execute_batch("CREATE TABLE videos (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE)").unwrap();
        for p in ["/lib/a_b/x.mp4", "/lib/a_b/sub/y.mp4", "/lib/aXb/z.mp4", "/lib/a_bc/w.mp4", "/lib/a_b.mp4"] {
            conn.execute("INSERT INTO videos (path) VALUES (?1)", [p]).unwrap();
        }
        let n = rename_dir_prefix(&conn, "/lib/a_b", "/lib/new").unwrap();
        assert_eq!(n, 2);
        let mut stmt = conn.prepare("SELECT path FROM videos ORDER BY path").unwrap();
        let paths: Vec<String> = stmt.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(
            paths,
            ["/lib/aXb/z.mp4", "/lib/a_b.mp4", "/lib/a_bc/w.mp4", "/lib/new/sub/y.mp4", "/lib/new/x.mp4"]
        );
    }

    #[test]
    fn get_relative_dir_path_matches_root_directly() {
        let rel = get_relative_dir_path("/Users/foo/lib/video.mp4", "/Users/foo/lib");
        assert_eq!(rel, Some(String::new()));
    }

    #[test]
    fn get_relative_dir_path_returns_subdir() {
        let rel = get_relative_dir_path("/Users/foo/lib/anime/video.mp4", "/Users/foo/lib");
        assert_eq!(rel, Some("anime".to_string()));
    }

    #[test]
    fn get_relative_dir_path_returns_none_outside_root() {
        let rel = get_relative_dir_path("/Users/foo/other/video.mp4", "/Users/foo/lib");
        assert_eq!(rel, None);
    }

    #[test]
    fn get_relative_dir_path_matches_when_file_is_nfd_and_root_is_nfc() {
        // ファイル側 (WalkDir 由来) が NFD、呼び出し元が渡すルートが NFC でも一致する
        let file_path = format!("/Users/foo/lib/{NFD_GA}/video.mp4");
        let root = format!("/Users/foo/lib/{NFC_GA}");
        let rel = get_relative_dir_path(&file_path, &root);
        assert_eq!(rel, Some(String::new()));
    }

    #[test]
    fn get_relative_dir_path_matches_when_root_is_nfd_and_file_is_nfc() {
        let file_path = format!("/Users/foo/lib/{NFC_GA}/video.mp4");
        let root = format!("/Users/foo/lib/{NFD_GA}");
        let rel = get_relative_dir_path(&file_path, &root);
        assert_eq!(rel, Some(String::new()));
    }
}
