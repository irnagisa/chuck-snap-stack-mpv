//! 動画 (メディア) 1 件ずつの DB 操作。ここには `Video` とその読み方 (SELECT の列・行の変換) だけを置き、
//! ほかは使う場面ごとにファイルを分ける:
//! - `filter`: 一覧の絞り込み・検索の条件
//! - `list`: ライブラリの一覧 (ページ・シャッフル・ページの位置)
//! - `home`: ホームのカードの読み込み
//! - `edit`: 1 件の値の更新 (再生・評価・題名など)
//! - `add_remove`: ライブラリへの追加と削除
//! - `relocate`: ファイルの名前の変更・移動に合わせたパスの付け替え
//! - `inherit`: 変換したファイルへの引き継ぎ (評価・タグ・グループなどを写す)
//! - `file_sizes`: ファイルサイズの記録
//! - `watch_dirs`: 監視フォルダ
//! - `thumbnails`: サムネイルと音声の有無の一括更新

use serde::{Deserialize, Serialize};

pub mod add_remove;
pub mod edit;
pub mod file_sizes;
pub mod filter;
pub mod home;
pub mod inherit;
pub mod list;
pub mod relocate;
pub mod thumbnails;
pub mod watch_dirs;

#[cfg(test)]
mod tests;

// ほかのモジュールから `db_videos::…` で使う名前
pub(crate) use self::add_remove::delete_videos;
pub(crate) use self::file_sizes::fill_missing_file_sizes;

#[derive(Serialize, Deserialize, Clone)]
pub struct Video {
    pub id: i64,
    pub path: String,
    pub title: Option<String>,
    pub duration: Option<f64>,
    pub thumbnail: Option<String>,
    pub watched_at: Option<String>,
    pub progress: f64,
    pub rating: i64,
    pub category_id: Option<i64>,
    pub has_audio: Option<i64>,
    pub watch_count: i64,
    pub created_at: String,
    /// 'video' | 'audio' | 'image' | 'link'
    pub media_type: String,
    pub source_url: Option<String>,
    /// 'inbox' (新着: まだ開いていない) | 'active' | 'missing'
    pub status: String,
    pub source_type: Option<String>,
}

/// `Video` を読む SELECT の列 (`videos` の別名は `v`。`video_from_row` と順番を合わせる)
pub(crate) const VIDEO_COLUMNS: &str = "v.id, v.path, v.title, v.duration, v.thumbnail, v.watched_at,
     v.progress, v.rating, v.category_id, v.has_audio, v.watch_count,
     v.created_at, v.media_type, v.source_url, v.status, v.source_type";

/// `VIDEO_COLUMNS` の列の数 (後ろに列を足して読むときの番号)
pub(crate) const VIDEO_COLUMN_COUNT: usize = 16;

pub fn video_from_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<Video> {
    Ok(Video {
        id: r.get(0)?,
        path: r.get(1)?,
        title: r.get(2)?,
        duration: r.get(3)?,
        thumbnail: r.get(4)?,
        watched_at: r.get(5)?,
        progress: r.get(6)?,
        rating: r.get(7)?,
        category_id: r.get(8)?,
        has_audio: r.get(9)?,
        watch_count: r.get(10)?,
        created_at: r.get(11)?,
        media_type: r.get(12)?,
        source_url: r.get(13)?,
        status: r.get(14)?,
        source_type: r.get(15)?,
    })
}

/// `SELECT {VIDEO_COLUMNS} {rest}` の結果を返す。`rest` は FROM 以降 (`videos` の別名は `v`)
pub(crate) fn query_videos<P: rusqlite::Params>(
    conn: &rusqlite::Connection,
    rest: &str,
    params: P,
) -> rusqlite::Result<Vec<Video>> {
    let mut stmt = conn.prepare(&format!("SELECT {VIDEO_COLUMNS} {rest}"))?;
    let rows = stmt.query_map(params, video_from_row)?;
    rows.collect()
}
