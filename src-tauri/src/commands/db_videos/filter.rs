//! ライブラリの一覧の絞り込み・検索の条件 (WHERE 句) と、グループを代表の 1 件にまとめる FROM 句

use serde::Deserialize;
use crate::db::sql::{escape_like, escape_like_dir};

/// `filter_has_audio` で無音の音声トラックがあるものを選ぶ値
pub(super) const FILTER_SILENT_AUDIO: i64 = 2;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VideoFilter {
    pub filter_search: String,
    pub filter_category_id: Option<i64>,
    pub filter_tag_ids: Vec<i64>,
    pub filter_tag_mode: String,
    pub filter_min_rating: i64,
    #[serde(default = "default_rating_mode")]
    pub filter_rating_mode: String,
    /// 1: 音声あり / 0: 音声なし / 2: 無音の音声トラックあり (`FILTER_SILENT_AUDIO`)
    pub filter_has_audio: Option<i64>,
    pub filter_min_duration: f64,
    pub filter_max_duration: Option<f64>,
    pub filter_watched_status: String,
    pub filter_watch_dir: Option<String>,
    pub filter_media_type: String,
    /// "all" | "only" | "exclude" — AV1 変換済み (`*.av1.mkv`) の絞り込み
    #[serde(default = "default_av1_filter")]
    pub filter_av1: String,
    /// グループ (シリーズ・別パターン) を代表の 1 件にまとめて返す
    #[serde(default)]
    pub filter_collapse_groups: bool,
    /// 新着 (`status = 'inbox'`) だけにする
    #[serde(default)]
    pub filter_new_only: bool,
    pub filter_sort_by: String,
    pub filter_sort_order: String,
    /// 並び順 `random` の種。同じ種なら同じ順に並ぶので、ページを送っても重ならない
    #[serde(default)]
    pub filter_sort_seed: i64,
    pub current_page: i64,
    pub page_size: i64,
}

pub(super) fn default_rating_mode() -> String {
    "gte".to_string()
}

pub(super) fn default_av1_filter() -> String {
    "all".to_string()
}

/// transcode_to_av1 の出力名 (`{stem}.av1.mkv` / 重複回避時 `{stem}.av1_{n}.mkv`) に一致する条件
pub(super) const AV1_PATH_CONDITION: &str =
    "(LOWER(v.path) GLOB '*.av1.mkv' OR LOWER(v.path) GLOB '*.av1_[0-9]*.mkv')";

pub(super) fn get_category_descendants(
    conn: &rusqlite::Connection,
    category_id: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut stmt = conn.prepare(
        "WITH RECURSIVE cat_tree AS (
           SELECT id FROM categories WHERE id = ?1
           UNION ALL
           SELECT c.id FROM categories c JOIN cat_tree ct ON c.parent_id = ct.id
         ) SELECT id FROM cat_tree",
    )?;
    let rows = stmt.query_map([category_id], |r| r.get::<_, i64>(0))?;
    rows.collect()
}

/// 検索の 1 語に合う条件。題名・パス・タグ名・カテゴリ名のどれかに含む。`?` は同じ値を 4 つ渡す
/// title は NULL のことがあるので COALESCE する (NULL だと `NOT (…)` が真にならず除外の語で消えてしまう)
///
/// タグ名・カテゴリ名は行ごとに調べず、語に合うタグ・カテゴリを先に 1 回だけ探して ID で照らし合わせる
/// (相関しない IN の副問い合わせは SQLite が 1 回だけ評価する)。タグ・カテゴリは動画より桁違いに少ないので速い。
/// category_id が NULL だと `IN` が NULL になり除外の語で消えてしまうので、0 (使われない ID) に置き換える
pub(super) const SEARCH_TERM_CONDITION: &str = "(COALESCE(v.title, '') LIKE ? ESCAPE '!' OR v.path LIKE ? ESCAPE '!' \
     OR v.id IN (SELECT vt.video_id FROM video_tags vt \
                 WHERE vt.tag_id IN (SELECT t.id FROM tags t WHERE t.name LIKE ? ESCAPE '!')) \
     OR COALESCE(v.category_id, 0) IN (SELECT c.id FROM categories c WHERE c.name LIKE ? ESCAPE '!'))";

/// 検索欄の 1 語。`-` で始まる語は「含まないもの」
#[derive(Debug, PartialEq)]
pub(super) struct SearchTerm {
    pub(super) text: String,
    pub(super) exclude: bool,
}

/// 検索欄の文字列を空白 (全角を含む) で語に分ける。`"…"` で囲めば空白を含む語にできる。
/// `-語` はその語を含まないものに絞る (`-` だけの語は普通の語として扱う)
pub(super) fn parse_search_terms(input: &str) -> Vec<SearchTerm> {
    let mut terms = Vec::new();
    let mut chars = input.chars().peekable();
    loop {
        while chars.next_if(|c| c.is_whitespace()).is_some() {}
        let Some(&first) = chars.peek() else { break };
        let mut exclude = false;
        if first == '-' {
            chars.next();
            match chars.peek() {
                Some(c) if !c.is_whitespace() => exclude = true,
                _ => {
                    terms.push(SearchTerm { text: "-".to_string(), exclude: false });
                    continue;
                }
            }
        }
        let mut text = String::new();
        if chars.next_if_eq(&'"').is_some() {
            for c in chars.by_ref() {
                if c == '"' {
                    break;
                }
                text.push(c);
            }
        } else {
            while let Some(c) = chars.next_if(|c| !c.is_whitespace()) {
                text.push(c);
            }
        }
        let text = text.trim().to_string();
        if !text.is_empty() {
            terms.push(SearchTerm { text, exclude });
        }
    }
    terms
}

pub(super) fn build_where_clause(
    conn: &rusqlite::Connection,
    filter: &VideoFilter,
) -> (String, Vec<rusqlite::types::Value>) {
    use rusqlite::types::Value;
    let mut conditions = Vec::<String>::new();
    let mut params = Vec::<Value>::new();

    for term in parse_search_terms(&filter.filter_search) {
        conditions.push(if term.exclude {
            format!("NOT {SEARCH_TERM_CONDITION}")
        } else {
            SEARCH_TERM_CONDITION.to_string()
        });
        let pattern = Value::Text(format!("%{}%", escape_like(&term.text)));
        for _ in 0..4 {
            params.push(pattern.clone());
        }
    }

    if let Some(cat_id) = filter.filter_category_id {
        if cat_id == -1 {
            conditions.push("v.category_id IS NULL".to_string());
        } else {
            let ids = get_category_descendants(conn, cat_id).unwrap_or_else(|e| {
                log::warn!("[build_where_clause] カテゴリ子孫取得失敗 (cat_id={cat_id}): {e}");
                vec![cat_id]
            });
            let ph = ids.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
            conditions.push(format!("v.category_id IN ({ph})"));
            for id in ids {
                params.push(Value::Integer(id));
            }
        }
    }

    if !filter.filter_tag_ids.is_empty() {
        let ph = filter.filter_tag_ids.iter().map(|_| "?").collect::<Vec<_>>().join(", ");
        if filter.filter_tag_mode == "or" {
            conditions.push(format!(
                "v.id IN (SELECT vt.video_id FROM video_tags vt WHERE vt.tag_id IN ({ph}))"
            ));
            for &tid in &filter.filter_tag_ids {
                params.push(Value::Integer(tid));
            }
        } else {
            conditions.push(format!(
                "v.id IN (SELECT vt.video_id FROM video_tags vt WHERE vt.tag_id IN ({ph}) GROUP BY vt.video_id HAVING COUNT(*) = ?)"
            ));
            for &tid in &filter.filter_tag_ids {
                params.push(Value::Integer(tid));
            }
            params.push(Value::Integer(filter.filter_tag_ids.len() as i64));
        }
    }

    if filter.filter_min_rating == -1 {
        conditions.push("v.rating = 0".to_string());
    } else if filter.filter_min_rating > 0 {
        let op = match filter.filter_rating_mode.as_str() {
            "lte" => "<=",
            "eq" => "=",
            _ => ">=",
        };
        conditions.push(format!("v.rating {op} ?"));
        params.push(Value::Integer(filter.filter_min_rating));
    }

    match filter.filter_has_audio {
        // 音声トラックはあるが無音 (一部のトラックだけ無音も含む。調べたものだけ)
        Some(FILTER_SILENT_AUDIO) => conditions.push(
            "EXISTS (SELECT 1 FROM media_silent_audio sa WHERE sa.video_id = v.id AND sa.silence IN ('all', 'partial'))"
                .to_string(),
        ),
        Some(has_audio) => {
            conditions.push("v.has_audio = ?".to_string());
            params.push(Value::Integer(has_audio));
        }
        None => {}
    }

    if filter.filter_min_duration > 0.0 {
        conditions.push("v.duration >= ?".to_string());
        params.push(Value::Real(filter.filter_min_duration));
    }

    if let Some(max_dur) = filter.filter_max_duration {
        if max_dur > 0.0 {
            conditions.push("v.duration <= ?".to_string());
            params.push(Value::Real(max_dur));
        }
    }

    if filter.filter_new_only {
        conditions.push("v.status = 'inbox'".to_string());
    }

    match filter.filter_watched_status.as_str() {
        "unwatched" => conditions.push("v.watched_at IS NULL".to_string()),
        "watched" => conditions.push("v.watched_at IS NOT NULL".to_string()),
        _ => {}
    }

    if let Some(ref dir) = filter.filter_watch_dir {
        conditions.push("REPLACE(v.path, '\\', '/') LIKE ? ESCAPE '!'".to_string());
        params.push(Value::Text(format!("{}/%" , escape_like_dir(dir))));
    }

    if filter.filter_media_type != "all" {
        conditions.push("v.media_type = ?".to_string());
        params.push(Value::Text(filter.filter_media_type.clone()));
    }

    match filter.filter_av1.as_str() {
        "only" => conditions.push(AV1_PATH_CONDITION.to_string()),
        "exclude" => conditions.push(format!("NOT {AV1_PATH_CONDITION}")),
        _ => {}
    }

    let where_clause = if conditions.is_empty() {
        String::new()
    } else {
        format!("WHERE {}", conditions.join(" AND "))
    };

    (where_clause, params)
}

/// 絞り込み済みの動画を返す FROM 句の中身 (別名 `v`) と、その `?` に渡す値。
/// `collapse` のときはグループごとに代表の 1 件だけを残す。代表は表紙が条件に合えば表紙、
/// 合わなければグループ内の並び順で最初のもの。グループに入っていない動画はそのまま残る。
///
/// 順位を付けるのはグループに入っている動画だけにする (全件に付けると件数が多いとき遅く、
/// 並び替えの索引も使えない)。条件が 2 回現れるので、値も 2 回分になる
pub(super) fn video_source(
    where_clause: &str,
    params: Vec<rusqlite::types::Value>,
    collapse: bool,
) -> (String, Vec<rusqlite::types::Value>) {
    if !collapse {
        return (format!("videos v {where_clause}"), params);
    }
    let and = if where_clause.is_empty() { "WHERE".to_string() } else { format!("{where_clause} AND") };
    let source = format!(
        "videos v {and} (v.group_id IS NULL OR v.id IN (
            SELECT id FROM (
              SELECT v.id, ROW_NUMBER() OVER (
                PARTITION BY v.group_id
                ORDER BY CASE WHEN v.id = g.cover_video_id THEN 0 ELSE 1 END,
                         COALESCE(v.group_position, 0), v.id
              ) AS group_rn
              FROM videos v LEFT JOIN media_groups g ON g.id = v.group_id
              {and} v.group_id IS NOT NULL
            ) WHERE group_rn = 1))"
    );
    (source, [params.clone(), params].concat())
}
