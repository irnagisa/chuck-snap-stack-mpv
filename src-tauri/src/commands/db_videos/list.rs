//! ライブラリの一覧の読み込み (ページ・シャッフル用の全件・ある動画が何ページ目か)

use rusqlite::OptionalExtension;
use serde::Serialize;
use tauri::State;
use crate::db::DbState;
use crate::commands::db_groups::{self, VideoGroupRow};
use crate::commands::db_tags::VideoTagRow;
use super::{Video, query_videos};
use super::file_sizes::fill_missing_file_sizes;
use super::filter::{VideoFilter, build_where_clause, video_source};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FetchVideosResult {
    pub videos: Vec<Video>,
    pub total_count: i64,
    pub video_tags: Vec<VideoTagRow>,
    /// ページ内の動画が入っているグループ (グループに入っていない動画は含まない)
    pub video_groups: Vec<VideoGroupRow>,
}

/// ソートキー文字列を ORDER BY 句の式に変換する (ホワイトリスト方式)。
/// `random` は種から決まる擬似乱数の順 (ORDER BY RANDOM() だとページごとに順が変わって重なるため)。
pub(super) fn sort_column(sort_by: &str, seed: i64) -> String {
    match sort_by {
        "duration" => "COALESCE(v.duration, -1)".to_string(),
        "rating" => "v.rating".to_string(),
        "file_size" => "COALESCE(v.file_size, -1)".to_string(),
        "title" => "COALESCE(v.title, v.path) COLLATE NOCASE".to_string(),
        "last_viewed_at" => "COALESCE(v.last_viewed_at, '')".to_string(),
        "watch_count" => "v.watch_count".to_string(),
        "random" => {
            // 法 P = 2^31 - 1 で id を混ぜる。一次式だけだと id の順がほぼ残るので 2 乗を 2 回挟む。
            // どの段も P 未満の値の 2 乗 (< 2^62) なので i64 に収まる
            const P: i64 = 2_147_483_647;
            let seed = seed.rem_euclid(P);
            let h1 = format!("((v.id * 48271 + {seed}) % {P})");
            let h2 = format!("(({h1} * {h1} + 12345) % {P})");
            format!("(({h2} * {h2} + {seed}) % {P})")
        }
        _ => "v.created_at".to_string(),
    }
}

#[tauri::command]
pub async fn db_fetch_videos(
    state: State<'_, DbState>,
    filter: VideoFilter,
) -> Result<FetchVideosResult, String> {
    if filter.filter_sort_by == "file_size" {
        if let Err(e) = fill_missing_file_sizes(&state) {
            log::warn!("[fill_missing_file_sizes] {e}");
        }
    }
    let conn = state.conn_read()?;
    let (where_clause, params) = build_where_clause(&conn, &filter);
    let (source, params) = video_source(&where_clause, params, filter.filter_collapse_groups);

    let total_count: i64 = {
        let sql = format!("SELECT COUNT(*) FROM {source}");
        let mut stmt = conn.prepare(&sql).map_err(|e| e.to_string())?;
        stmt.query_row(rusqlite::params_from_iter(params.iter()), |r| r.get(0))
            .map_err(|e| e.to_string())?
    };

    let max_page = std::cmp::max(1, (total_count + filter.page_size - 1) / filter.page_size);
    let page = filter.current_page.min(max_page);
    let offset = (page - 1) * filter.page_size;

    let sort_col = sort_column(&filter.filter_sort_by, filter.filter_sort_seed);
    let dir = if filter.filter_sort_order == "asc" { "ASC" } else { "DESC" };

    let mut all_params: Vec<rusqlite::types::Value> = params;
    all_params.push(rusqlite::types::Value::Integer(filter.page_size));
    all_params.push(rusqlite::types::Value::Integer(offset));

    let videos = query_videos(
        &conn,
        &format!("FROM {source} ORDER BY {sort_col} {dir}, v.id {dir} LIMIT ? OFFSET ?"),
        rusqlite::params_from_iter(all_params.iter()),
    )
    .map_err(|e| e.to_string())?;

    let video_tags = if videos.is_empty() {
        vec![]
    } else {
        let ph = videos.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        let tag_sql = format!(
            "SELECT vt.video_id, t.id, t.name, t.color, t.icon, t.tag_category_id, t.created_at
             FROM video_tags vt JOIN tags t ON vt.tag_id = t.id
             WHERE vt.video_id IN ({ph})"
        );
        let mut tag_stmt = conn.prepare(&tag_sql).map_err(|e| e.to_string())?;
        let tag_params: Vec<rusqlite::types::Value> = videos
            .iter()
            .map(|v| rusqlite::types::Value::Integer(v.id))
            .collect();
        let tag_rows = tag_stmt
            .query_map(rusqlite::params_from_iter(tag_params.iter()), |r| {
                Ok(VideoTagRow {
                    video_id: r.get(0)?,
                    id: r.get(1)?,
                    name: r.get(2)?,
                    color: r.get(3)?,
                    icon: r.get(4)?,
                    tag_category_id: r.get(5)?,
                    created_at: r.get(6)?,
                })
            })
            .map_err(|e| e.to_string())?;
        tag_rows.collect::<rusqlite::Result<Vec<_>>>().map_err(|e| e.to_string())?
    };

    let ids: Vec<i64> = videos.iter().map(|v| v.id).collect();
    let video_groups = db_groups::group_rows_for_videos(&conn, &ids).map_err(|e| e.to_string())?;

    Ok(FetchVideosResult { videos, total_count, video_tags, video_groups })
}

#[tauri::command]
pub async fn db_fetch_all_for_shuffle(
    state: State<'_, DbState>,
    filter: VideoFilter,
) -> Result<Vec<Video>, String> {
    if filter.filter_sort_by == "file_size" {
        if let Err(e) = fill_missing_file_sizes(&state) {
            log::warn!("[fill_missing_file_sizes] {e}");
        }
    }
    let conn = state.conn_read()?;
    let (where_clause, params) = build_where_clause(&conn, &filter);
    let (source, params) = video_source(&where_clause, params, filter.filter_collapse_groups);

    let sort_col = sort_column(&filter.filter_sort_by, filter.filter_sort_seed);
    let dir = if filter.filter_sort_order == "asc" { "ASC" } else { "DESC" };

    query_videos(
        &conn,
        &format!("FROM {source} ORDER BY {sort_col} {dir}, v.id {dir}"),
        rusqlite::params_from_iter(params.iter()),
    )
    .map_err(|e| e.to_string())
}

/// 指定した動画 ID がフィルタ条件下で何ページ目に位置するかを返す。
/// fetchAllForShuffle による全件 IPC 転送を避けるための専用コマンド。
#[tauri::command]
pub async fn db_find_video_page(
    state: State<'_, DbState>,
    video_id: i64,
    filter: VideoFilter,
) -> Result<Option<i64>, String> {
    if filter.filter_sort_by == "file_size" {
        if let Err(e) = fill_missing_file_sizes(&state) {
            log::warn!("[fill_missing_file_sizes] {e}");
        }
    }
    let conn = state.conn_read()?;
    let (where_clause, params) = build_where_clause(&conn, &filter);
    let (source, params) = video_source(&where_clause, params, filter.filter_collapse_groups);

    let sort_col = sort_column(&filter.filter_sort_by, filter.filter_sort_seed);
    let dir = if filter.filter_sort_order == "asc" { "ASC" } else { "DESC" };

    // ウィンドウ関数 ROW_NUMBER() でフィルタ済み結果内の行番号を取得
    let sql = format!(
        "WITH ranked AS (
           SELECT v.id, ROW_NUMBER() OVER (ORDER BY {sort_col} {dir}, v.id {dir}) AS rn
           FROM {source}
         )
         SELECT rn FROM ranked WHERE id = ?",
    );

    let mut all_params: Vec<rusqlite::types::Value> = params;
    all_params.push(rusqlite::types::Value::Integer(video_id));

    let rn: Option<i64> = conn
        .query_row(
            &sql,
            rusqlite::params_from_iter(all_params.iter()),
            |r| r.get(0),
        )
        .optional()
        .map_err(|e| e.to_string())?;

    Ok(rn.map(|n| (n - 1) / filter.page_size + 1))
}
