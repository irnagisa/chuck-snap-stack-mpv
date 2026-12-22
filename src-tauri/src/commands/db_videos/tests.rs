use rusqlite::Connection;
use super::add_remove::delete_videos;
use super::relocate::move_video_path;
use super::inherit::{inherit_video_metadata, take_over_group_cover};
use crate::db::schema::init_db;

fn setup() -> Connection {
    let conn = Connection::open_in_memory().unwrap();
    init_db(&conn).unwrap();
    conn
}

fn insert_video(conn: &Connection, path: &str) -> i64 {
    conn.execute(
        "INSERT INTO videos (path, status) VALUES (?1, 'active')",
        [path],
    )
    .unwrap();
    conn.last_insert_rowid()
}

fn insert_tag(conn: &Connection, name: &str) -> i64 {
    conn.execute("INSERT INTO tags (name) VALUES (?1)", [name]).unwrap();
    conn.last_insert_rowid()
}

fn insert_playlist(conn: &Connection, name: &str) -> i64 {
    conn.execute("INSERT INTO playlists (name) VALUES (?1)", [name]).unwrap();
    conn.last_insert_rowid()
}

fn count_rows(conn: &Connection, table: &str) -> i64 {
    conn.query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0))
        .unwrap()
}

// ── delete_videos / move_video_path ──────────────────────────────────────

#[test]
fn delete_videos_cascades_to_tags_playlists_and_caches() {
    let conn = setup();
    let v1 = insert_video(&conn, "/tmp/m1.mp4");
    let v2 = insert_video(&conn, "/tmp/m2.mp4");
    let v3 = insert_video(&conn, "/tmp/m3.mp4");
    let tag = insert_tag(&conn, "comedy");
    let pl = insert_playlist(&conn, "My List");
    for v in [v1, v2, v3] {
        conn.execute("INSERT INTO video_tags VALUES (?1, ?2)", [v, tag]).unwrap();
        conn.execute("INSERT INTO playlist_items VALUES (?1, ?2, 0)", [pl, v]).unwrap();
        conn.execute("INSERT INTO media_phash VALUES (?1, '1')", [v]).unwrap();
    }

    delete_videos(&conn, &[v1, v2, 9999]).unwrap();

    let remaining: i64 = conn.query_row("SELECT id FROM videos", [], |r| r.get(0)).unwrap();
    assert_eq!(remaining, v3);
    assert_eq!(count_rows(&conn, "video_tags"), 1);
    assert_eq!(count_rows(&conn, "playlist_items"), 1);
    assert_eq!(count_rows(&conn, "media_phash"), 1);
    delete_videos(&conn, &[]).unwrap();
    assert_eq!(count_rows(&conn, "videos"), 1);
}

#[test]
fn delete_videos_handles_more_than_one_batch() {
    let conn = setup();
    let ids: Vec<i64> = (0..450).map(|i| insert_video(&conn, &format!("/tmp/{i}.mp4"))).collect();
    delete_videos(&conn, &ids).unwrap();
    assert_eq!(count_rows(&conn, "videos"), 0);
}

#[test]
fn move_video_path_replaces_row_already_at_destination() {
    let conn = setup();
    let moved = insert_video(&conn, "/tmp/old.mp4");
    insert_video(&conn, "/tmp/new.mp4"); // ウォッチャーが先に入れた行
    conn.execute("UPDATE videos SET thumbnail = '', file_size = 10 WHERE id = ?1", [moved]).unwrap();

    assert!(move_video_path(&conn, moved, "/tmp/new.mp4").unwrap());

    let (id, thumb, size): (i64, Option<String>, Option<i64>) = conn
        .query_row("SELECT id, thumbnail, file_size FROM videos", [], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
        .unwrap();
    assert_eq!(count_rows(&conn, "videos"), 1);
    assert_eq!((id, thumb, size), (moved, None, None));
    assert!(!move_video_path(&conn, 9999, "/tmp/x.mp4").unwrap());
}

// ── cascade behavior ────────────────────────────────────────────────────────

#[test]
fn deleting_tag_cascades_video_tags() {
    let conn = setup();
    let vid = insert_video(&conn, "/tmp/tagged.mp4");
    let tag = insert_tag(&conn, "sci-fi");
    conn.execute("INSERT INTO video_tags VALUES (?1, ?2)", [vid, tag]).unwrap();
    assert_eq!(count_rows(&conn, "video_tags"), 1);

    conn.execute("DELETE FROM tags WHERE id = ?1", [tag]).unwrap();
    assert_eq!(count_rows(&conn, "video_tags"), 0);
    // Video itself should still exist
    assert_eq!(count_rows(&conn, "videos"), 1);
}

#[test]
fn deleting_playlist_cascades_playlist_items() {
    let conn = setup();
    let vid = insert_video(&conn, "/tmp/inlist.mp4");
    let pl = insert_playlist(&conn, "Cascade Test");
    conn.execute(
        "INSERT INTO playlist_items (playlist_id, video_id, position) VALUES (?1, ?2, 1)",
        [pl, vid],
    )
    .unwrap();
    assert_eq!(count_rows(&conn, "playlist_items"), 1);

    conn.execute("DELETE FROM playlists WHERE id = ?1", [pl]).unwrap();
    assert_eq!(count_rows(&conn, "playlist_items"), 0);
    // Video itself should still exist
    assert_eq!(count_rows(&conn, "videos"), 1);
}

// ── db_add_video_from_path ─────────────────────────────────────────────────

#[test]
fn add_video_from_path_inserts_row() {
    let conn = setup();
    conn.execute(
        "INSERT OR IGNORE INTO videos (path, title, media_type, source_url, status, source_type)
         VALUES (?1, ?2, ?3, ?4, 'inbox', ?5)",
        rusqlite::params!["/tmp/new.mp4", "New Video", "video", Option::<String>::None, "local"],
    )
    .unwrap();
    assert_eq!(count_rows(&conn, "videos"), 1);
    let title: String = conn
        .query_row("SELECT title FROM videos WHERE path = '/tmp/new.mp4'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "New Video");
}

#[test]
fn add_video_from_path_duplicate_is_ignored() {
    let conn = setup();
    let sql = "INSERT OR IGNORE INTO videos (path, title, media_type, status, source_type)
               VALUES (?1, ?2, 'video', 'inbox', 'local')";
    conn.execute(sql, rusqlite::params!["/tmp/dup.mp4", "First"]).unwrap();
    conn.execute(sql, rusqlite::params!["/tmp/dup.mp4", "Second"]).unwrap();
    assert_eq!(count_rows(&conn, "videos"), 1);
    let title: String = conn
        .query_row("SELECT title FROM videos WHERE path = '/tmp/dup.mp4'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(title, "First"); // Second was ignored
}

// ── watch_dir operations ───────────────────────────────────────────────────

#[test]
fn add_and_remove_watch_dir() {
    let conn = setup();
    conn.execute(
        "INSERT OR IGNORE INTO watch_dirs (path, use_dir_as_category) VALUES (?1, 0)",
        ["/media/videos"],
    )
    .unwrap();
    assert_eq!(count_rows(&conn, "watch_dirs"), 1);

    conn.execute("DELETE FROM watch_dirs WHERE path = ?1", ["/media/videos"]).unwrap();
    assert_eq!(count_rows(&conn, "watch_dirs"), 0);
}

#[test]
fn add_duplicate_watch_dir_is_ignored() {
    let conn = setup();
    let sql = "INSERT OR IGNORE INTO watch_dirs (path, use_dir_as_category) VALUES (?1, 0)";
    conn.execute(sql, ["/media/videos"]).unwrap();
    conn.execute(sql, ["/media/videos"]).unwrap();
    assert_eq!(count_rows(&conn, "watch_dirs"), 1);
}

// ── fill_missing_file_sizes / sort_column ─────────────────────────────────

#[test]
fn sort_column_maps_file_size_and_falls_back_to_created_at() {
    assert_eq!(super::list::sort_column("file_size", 0), "COALESCE(v.file_size, -1)");
    assert_eq!(super::list::sort_column("unknown; DROP TABLE videos", 0), "v.created_at");
}

#[test]
fn fill_missing_file_sizes_stores_size_and_skips_missing_files() {
    let dir = std::env::temp_dir().join(format!(
        "css-filesize-test-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let db_path = dir.join("test.db");
    let media = dir.join("a.mp4");
    std::fs::write(&media, vec![0u8; 1234]).unwrap();

    let writer = Connection::open(&db_path).unwrap();
    init_db(&writer).unwrap();
    let existing = insert_video(&writer, media.to_str().unwrap());
    let missing = insert_video(&writer, dir.join("nope.mp4").to_str().unwrap());
    let reader = Connection::open(&db_path).unwrap();
    let state = crate::db::DbState {
        writer: std::sync::Mutex::new(writer),
        reader: std::sync::Mutex::new(reader),
    };

    super::file_sizes::fill_missing_file_sizes(&state).unwrap();

    let conn = state.conn().unwrap();
    let size_of = |id: i64| -> Option<i64> {
        conn.query_row("SELECT file_size FROM videos WHERE id = ?1", [id], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(size_of(existing), Some(1234));
    assert_eq!(size_of(missing), None);
    drop(conn);
    drop(state);
    let _ = std::fs::remove_dir_all(&dir);
}

// ── filter_av1 ───────────────────────────────────────────────────────────

fn filtered_paths(conn: &Connection, av1: &str) -> Vec<String> {
    filtered_paths_with(conn, serde_json::json!({ "filterAv1": av1 }))
}

/// 既定の条件に `overrides` を重ねて絞り込む
fn filtered_paths_with(conn: &Connection, overrides: serde_json::Value) -> Vec<String> {
    let mut json = serde_json::json!({
        "filterSearch": "", "filterCategoryId": null, "filterTagIds": [],
        "filterTagMode": "and", "filterMinRating": 0, "filterHasAudio": null,
        "filterMinDuration": 0.0, "filterMaxDuration": null, "filterWatchedStatus": "all",
        "filterWatchDir": null, "filterMediaType": "all", "filterAv1": "all",
        "filterSortBy": "created_at", "filterSortOrder": "asc",
        "currentPage": 1, "pageSize": 100,
    });
    for (k, v) in overrides.as_object().unwrap() {
        json[k] = v.clone();
    }
    let filter: super::filter::VideoFilter = serde_json::from_value(json).unwrap();
    let (where_clause, params) = super::filter::build_where_clause(conn, &filter);
    let mut stmt = conn
        .prepare(&format!("SELECT v.path FROM videos v {where_clause} ORDER BY v.id"))
        .unwrap();
    stmt.query_map(rusqlite::params_from_iter(params), |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap()
}

#[test]
fn filter_av1_matches_transcode_output_names() {
    let conn = setup();
    for p in ["/v/a.mp4", "/v/a.av1.mkv", "/v/b.av1_2.mkv", "/v/C.AV1.MKV", "/v/av1.mkv", "/v/x.av1.mkv.part"] {
        insert_video(&conn, p);
    }
    assert_eq!(filtered_paths(&conn, "only"), ["/v/a.av1.mkv", "/v/b.av1_2.mkv", "/v/C.AV1.MKV"]);
    assert_eq!(filtered_paths(&conn, "exclude"), ["/v/a.mp4", "/v/av1.mkv", "/v/x.av1.mkv.part"]);
    assert_eq!(filtered_paths(&conn, "all").len(), 6);
}

// ── search ───────────────────────────────────────────────────────────────

/// 検索の速さを件数ごとに測る (1 万〜10 万件)。SQLite も最適化して動くよう --release で:
/// `cargo test --release --lib bench_search -- --ignored --nocapture`
#[test]
#[ignore]
fn bench_search() {
    use std::time::Instant;
    let words = ["猫", "犬", "旅行", "ライブ", "まとめ", "2023", "2024", "vlog", "music", "ゲーム実況", "料理", "風景"];
    for n in [10_000usize, 50_000, 100_000] {
        let conn = setup();
        let tx = conn.unchecked_transaction().unwrap();
        for t in 0..2000 { tx.execute("INSERT INTO tags (name) VALUES (?1)", [format!("タグ{t}")]).unwrap(); }
        for c in 0..50 { tx.execute("INSERT INTO categories (name) VALUES (?1)", [format!("カテゴリ{c}")]).unwrap(); }
        let mut seed: u64 = 1;
        let mut rnd = |m: usize| { seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407); ((seed >> 33) as usize) % m };
        for i in 0..n {
            let title = format!("{} {} 第{}回 {}", words[rnd(words.len())], words[rnd(words.len())], i % 300, words[rnd(words.len())]);
            let path = format!("/Users/someone/Movies/ライブラリ/{}/{}/{title} {i}.mp4", words[rnd(words.len())], 2015 + rnd(10));
            tx.execute("INSERT INTO videos (path, title, category_id, status) VALUES (?1, ?2, ?3, 'active')",
                rusqlite::params![path, title, (rnd(50) + 1) as i64]).unwrap();
            let id = tx.last_insert_rowid();
            for _ in 0..5 { tx.execute("INSERT OR IGNORE INTO video_tags VALUES (?1, ?2)", rusqlite::params![id, (rnd(2000) + 1) as i64]).unwrap(); }
        }
        tx.commit().unwrap();
        for q in ["", "猫", "旅行 2024", "ゲーム実況", "タグ123", "-猫 旅行", "存在しない語"] {
            let mut json = serde_json::json!({
                "filterSearch": q, "filterCategoryId": null, "filterTagIds": [],
                "filterTagMode": "and", "filterMinRating": 0, "filterHasAudio": null,
                "filterMinDuration": 0.0, "filterMaxDuration": null, "filterWatchedStatus": "all",
                "filterWatchDir": null, "filterMediaType": "all", "filterAv1": "all",
                "filterSortBy": "created_at", "filterSortOrder": "desc",
                "currentPage": 1, "pageSize": 100,
            });
            json["filterSearch"] = serde_json::json!(q);
            let filter: super::filter::VideoFilter = serde_json::from_value(json).unwrap();
            let runs = 5;
            let t0 = Instant::now();
            let mut total = 0i64;
            for _ in 0..runs {
                let (w, p) = super::filter::build_where_clause(&conn, &filter);
                let (source, p) = super::filter::video_source(&w, p, false);
                total = conn.query_row(&format!("SELECT COUNT(*) FROM {source}"), rusqlite::params_from_iter(p.iter()), |r| r.get(0)).unwrap();
                let mut stmt = conn.prepare(&format!("SELECT v.id FROM {source} ORDER BY v.created_at DESC, v.id DESC LIMIT 100")).unwrap();
                let _: Vec<i64> = stmt.query_map(rusqlite::params_from_iter(p.iter()), |r| r.get(0)).unwrap().map(Result::unwrap).collect();
            }
            eprintln!("n={n:>6} q={q:<12} hits={total:>6} {:>7.1} ms", t0.elapsed().as_secs_f64() * 1000.0 / runs as f64);
        }
    }
}

fn search(conn: &Connection, q: &str) -> Vec<String> {
    filtered_paths_with(conn, serde_json::json!({ "filterSearch": q }))
}

#[test]
fn parse_search_terms_splits_words_quotes_and_exclusions() {
    use super::filter::{parse_search_terms, SearchTerm};
    let t = |text: &str, exclude| SearchTerm { text: text.to_string(), exclude };
    assert_eq!(parse_search_terms("  猫\u{3000}2024 "), [t("猫", false), t("2024", false)]);
    assert_eq!(parse_search_terms("-犬 \"a b\" -\"c d\""), [t("犬", true), t("a b", false), t("c d", true)]);
    assert_eq!(parse_search_terms("a - b"), [t("a", false), t("-", false), t("b", false)]);
    assert_eq!(parse_search_terms("\"\" -\"\"  "), []);
    assert_eq!(parse_search_terms("\"unterminated"), [t("unterminated", false)]);
}

#[test]
fn search_requires_every_word_and_matches_tags_and_categories() {
    let conn = setup();
    let cat = {
        conn.execute("INSERT INTO categories (name) VALUES ('旅行')", []).unwrap();
        conn.last_insert_rowid()
    };
    let a = insert_video(&conn, "/v/猫 2024.mp4");
    insert_video(&conn, "/v/猫 2023.mp4");
    let c = insert_video(&conn, "/v/clip.mp4");
    let tag = insert_tag(&conn, "猫");
    conn.execute("INSERT INTO video_tags (video_id, tag_id) VALUES (?1, ?2)", [c, tag]).unwrap();
    conn.execute("UPDATE videos SET category_id = ?1, title = '海' WHERE id = ?2", [cat, a]).unwrap();

    assert_eq!(search(&conn, "猫 2024"), ["/v/猫 2024.mp4"]);
    assert_eq!(search(&conn, "猫"), ["/v/猫 2024.mp4", "/v/猫 2023.mp4", "/v/clip.mp4"]);
    assert_eq!(search(&conn, "旅行"), ["/v/猫 2024.mp4"]);
    assert_eq!(search(&conn, "海"), ["/v/猫 2024.mp4"]);
    // 除外の語。title が NULL の動画も残る
    assert_eq!(search(&conn, "猫 -2024"), ["/v/猫 2023.mp4", "/v/clip.mp4"]);
    assert_eq!(search(&conn, "-猫"), Vec::<String>::new());
    assert_eq!(search(&conn, "   ").len(), 3);
}

#[test]
fn excluding_a_tag_or_category_keeps_videos_without_them() {
    // カテゴリもタグも無い動画は、除外の語で消えない (category_id が NULL でも)
    let conn = setup();
    conn.execute("INSERT INTO categories (name) VALUES ('旅行')", []).unwrap();
    let cat = conn.last_insert_rowid();
    let tagged = insert_video(&conn, "/v/a.mp4");
    let in_cat = insert_video(&conn, "/v/b.mp4");
    insert_video(&conn, "/v/plain.mp4");
    let tag = insert_tag(&conn, "猫");
    conn.execute("INSERT INTO video_tags (video_id, tag_id) VALUES (?1, ?2)", [tagged, tag]).unwrap();
    conn.execute("UPDATE videos SET category_id = ?1 WHERE id = ?2", [cat, in_cat]).unwrap();

    assert_eq!(search(&conn, "-猫"), ["/v/b.mp4", "/v/plain.mp4"]);
    assert_eq!(search(&conn, "-旅行"), ["/v/a.mp4", "/v/plain.mp4"]);
    assert_eq!(search(&conn, "-猫 -旅行"), ["/v/plain.mp4"]);
}

#[test]
fn search_treats_like_wildcards_literally() {
    let conn = setup();
    for p in ["/v/100%.mp4", "/v/1000.mp4", "/v/a_b.mp4", "/v/axb.mp4", "/v/x!y.mp4"] {
        insert_video(&conn, p);
    }
    assert_eq!(search(&conn, "100%"), ["/v/100%.mp4"]);
    assert_eq!(search(&conn, "a_b"), ["/v/a_b.mp4"]);
    assert_eq!(search(&conn, "x!y"), ["/v/x!y.mp4"]);
}

// ── sort ─────────────────────────────────────────────────────────────────

fn sorted_ids(conn: &Connection, sort_by: &str, order: &str, seed: i64) -> Vec<i64> {
    let sort_col = super::list::sort_column(sort_by, seed);
    let dir = if order == "asc" { "ASC" } else { "DESC" };
    let mut stmt = conn
        .prepare(&format!("SELECT v.id FROM videos v ORDER BY {sort_col} {dir}, v.id {dir}"))
        .unwrap();
    stmt.query_map([], |r| r.get(0)).unwrap().collect::<Result<_, _>>().unwrap()
}

#[test]
fn sort_by_title_last_viewed_and_watch_count() {
    let conn = setup();
    let b = insert_video(&conn, "/v/b.mp4");
    let a = insert_video(&conn, "/v/A.mp4");
    let c = insert_video(&conn, "/v/c.mp4");
    conn.execute("UPDATE videos SET title = 'banana' WHERE id = ?1", [b]).unwrap();
    conn.execute("UPDATE videos SET title = 'apple' WHERE id = ?1", [a]).unwrap();
    // c は title が無いのでパスで並ぶ
    assert_eq!(sorted_ids(&conn, "title", "asc", 0), [c, a, b]);

    conn.execute("UPDATE videos SET last_viewed_at = '2026-01-02' WHERE id = ?1", [a]).unwrap();
    conn.execute("UPDATE videos SET last_viewed_at = '2026-03-04' WHERE id = ?1", [c]).unwrap();
    // 見ていないもの (NULL) は新しい順の最後
    assert_eq!(sorted_ids(&conn, "last_viewed_at", "desc", 0), [c, a, b]);

    conn.execute("UPDATE videos SET watch_count = 5 WHERE id = ?1", [b]).unwrap();
    conn.execute("UPDATE videos SET watch_count = 2 WHERE id = ?1", [c]).unwrap();
    assert_eq!(sorted_ids(&conn, "watch_count", "desc", 0), [b, c, a]);
}

#[test]
fn sort_random_is_stable_per_seed_and_shuffles() {
    let conn = setup();
    let ids: Vec<i64> = (0..200).map(|i| insert_video(&conn, &format!("/v/{i}.mp4"))).collect();
    let first = sorted_ids(&conn, "random", "asc", 42);
    assert_eq!(first, sorted_ids(&conn, "random", "asc", 42));
    assert_ne!(first, ids);
    assert_ne!(first, sorted_ids(&conn, "random", "asc", 43));
    let mut sorted = first.clone();
    sorted.sort();
    assert_eq!(sorted, ids);
    // 負の種や大きな種でも溢れずに並ぶ
    assert_eq!(sorted_ids(&conn, "random", "asc", i64::MIN).len(), 200);
    assert_eq!(sorted_ids(&conn, "random", "asc", i64::MAX).len(), 200);
}

#[test]
fn filter_new_only_selects_unopened_items() {
    let conn = setup();
    for (p, status) in [("/v/new.mp4", "inbox"), ("/v/seen.mp4", "active"), ("/v/gone.mp4", "missing")] {
        let id = insert_video(&conn, p);
        conn.execute("UPDATE videos SET status = ?1 WHERE id = ?2", rusqlite::params![status, id]).unwrap();
    }
    assert_eq!(filtered_paths_with(&conn, serde_json::json!({ "filterNewOnly": true })), ["/v/new.mp4"]);
    // 省いたら絞り込まない (保存済みのスマートプレイリストなど)
    assert_eq!(filtered_paths_with(&conn, serde_json::json!({})).len(), 3);
}

#[test]
fn clear_new_only_touches_new_items() {
    let conn = setup();
    let mut ids = Vec::new();
    for (p, status) in [("/v/new.mp4", "inbox"), ("/v/seen.mp4", "active"), ("/v/gone.mp4", "missing")] {
        let id = insert_video(&conn, p);
        conn.execute("UPDATE videos SET status = ?1 WHERE id = ?2", rusqlite::params![status, id]).unwrap();
        ids.push(id);
    }
    for &id in &ids {
        conn.execute(&format!("UPDATE videos SET {} WHERE id = ?1", super::edit::CLEAR_NEW), [id]).unwrap();
    }
    let statuses: Vec<String> = ids
        .iter()
        .map(|&id| conn.query_row("SELECT status FROM videos WHERE id = ?1", [id], |r| r.get(0)).unwrap())
        .collect();
    assert_eq!(statuses, ["active", "active", "missing"]);
}

#[test]
fn filter_has_audio_can_select_silent_tracks() {
    let conn = setup();
    for (p, has_audio, silence) in [
        ("/v/loud.mp4", Some(1), Some("none")),
        ("/v/all.mp4", Some(1), Some("all")),
        ("/v/part.mp4", Some(1), Some("partial")),
        ("/v/unchecked.mp4", Some(1), None),
        ("/v/mute.mp4", Some(0), None),
    ] {
        let id = insert_video(&conn, p);
        conn.execute("UPDATE videos SET has_audio = ?1 WHERE id = ?2", rusqlite::params![has_audio, id])
            .unwrap();
        if let Some(silence) = silence {
            conn.execute(
                "INSERT INTO media_silent_audio (video_id, silence) VALUES (?1, ?2)",
                rusqlite::params![id, silence],
            )
            .unwrap();
        }
    }
    let with = |v: i64| filtered_paths_with(&conn, serde_json::json!({ "filterHasAudio": v }));
    assert_eq!(with(2), ["/v/all.mp4", "/v/part.mp4"]);
    assert_eq!(with(1).len(), 4, "音声ありは従来どおりトラックの有無で選ぶ");
    assert_eq!(with(0), ["/v/mute.mp4"]);
}

#[test]
fn collapse_groups_keeps_one_representative_per_group() {
    use crate::commands::db_groups::{create_group, KIND_SERIES};
    let conn = setup();
    let a = insert_video(&conn, "/v/ep1.mp4");
    let b = insert_video(&conn, "/v/ep2.mp4");
    let c = insert_video(&conn, "/v/ep3.mp4");
    insert_video(&conn, "/v/solo.mp4");
    let g = create_group(&conn, "show", KIND_SERIES, &[a, b, c]).unwrap();
    let collapsed = |conn: &Connection, extra: &str| -> Vec<String> {
        let mut json = serde_json::json!({
            "filterSearch": extra, "filterCategoryId": null, "filterTagIds": [],
            "filterTagMode": "and", "filterMinRating": 0, "filterHasAudio": null,
            "filterMinDuration": 0.0, "filterMaxDuration": null, "filterWatchedStatus": "all",
            "filterWatchDir": null, "filterMediaType": "all",
            "filterSortBy": "created_at", "filterSortOrder": "asc",
            "currentPage": 1, "pageSize": 100,
        });
        json["filterCollapseGroups"] = serde_json::json!(true);
        let filter: super::filter::VideoFilter = serde_json::from_value(json).unwrap();
        let (where_clause, params) = super::filter::build_where_clause(conn, &filter);
        let (source, params) = super::filter::video_source(&where_clause, params, true);
        let mut stmt = conn.prepare(&format!("SELECT v.path FROM {source} ORDER BY v.id")).unwrap();
        stmt.query_map(rusqlite::params_from_iter(params), |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap()
    };
    assert_eq!(collapsed(&conn, ""), ["/v/ep1.mp4", "/v/solo.mp4"], "並び順で最初のものが代表");
    conn.execute("UPDATE media_groups SET cover_video_id = ?1 WHERE id = ?2", [c, g]).unwrap();
    assert_eq!(collapsed(&conn, ""), ["/v/ep3.mp4", "/v/solo.mp4"], "代表を決めればそれを出す");
    assert_eq!(collapsed(&conn, "ep2"), ["/v/ep2.mp4"], "代表が条件に合わなければ合うものを出す");
}

#[test]
fn filter_av1_defaults_to_all_when_missing() {
    let filter: super::filter::VideoFilter = serde_json::from_value(serde_json::json!({
        "filterSearch": "", "filterCategoryId": null, "filterTagIds": [],
        "filterTagMode": "and", "filterMinRating": 0, "filterHasAudio": null,
        "filterMinDuration": 0.0, "filterMaxDuration": null, "filterWatchedStatus": "all",
        "filterWatchDir": null, "filterMediaType": "all",
        "filterSortBy": "created_at", "filterSortOrder": "asc",
        "currentPage": 1, "pageSize": 100,
    }))
    .unwrap();
    assert_eq!(filter.filter_av1, "all");
}

#[test]
fn transcoded_copy_inherits_metadata_tags_and_group_slot() {
    let conn = setup();
    let a = insert_video(&conn, "/m/ep1.mp4");
    let src = insert_video(&conn, "/m/ep2.mp4");
    let c = insert_video(&conn, "/m/ep3.mp4");
    conn.execute("INSERT INTO categories (name) VALUES ('cat')", []).unwrap();
    let cat = conn.last_insert_rowid();
    conn.execute(
        "UPDATE videos SET title = 'Ep 2', rating = 4, created_at = '2020-01-01 00:00:00', category_id = ?2,
                watched_at = '2024-05-01', progress = 12.5, watch_count = 3, last_viewed_at = '2024-05-02',
                source_url = 'https://example.com/v', source_type = 'import', volume_offset = -3.5
         WHERE id = ?1",
        rusqlite::params![src, cat],
    ).unwrap();
    let tag = insert_tag(&conn, "t");
    conn.execute("INSERT INTO video_tags (video_id, tag_id) VALUES (?1, ?2)", [src, tag]).unwrap();
    let gid = crate::commands::db_groups::create_group(&conn, "S", "series", &[a, src, c]).unwrap();
    conn.execute(
        "INSERT INTO videos (path, title, status, source_type) VALUES ('/m/ep2.av1.mkv', 'ep2', 'inbox', 'download')",
        [],
    ).unwrap();
    let dst = conn.last_insert_rowid();

    inherit_video_metadata(&conn, src, dst).unwrap();

    let row: (String, i64, String, i64, String, f64, i64, String, String, String) = conn.query_row(
        "SELECT title, rating, created_at, category_id, status, progress, watch_count, last_viewed_at, source_url, source_type
         FROM videos WHERE id = ?1",
        [dst],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?, r.get(6)?, r.get(7)?, r.get(8)?, r.get(9)?)),
    ).unwrap();
    assert_eq!(row, ("Ep 2".into(), 4, "2020-01-01 00:00:00".into(), cat, "active".into(), 12.5, 3,
                     "2024-05-02".into(), "https://example.com/v".into(), "import".into()));
    let offset: f64 = conn.query_row("SELECT volume_offset FROM videos WHERE id = ?1", [dst], |r| r.get(0)).unwrap();
    assert_eq!(offset, -3.5);
    let tags: i64 = conn.query_row("SELECT COUNT(*) FROM video_tags WHERE video_id = ?1", [dst], |r| r.get(0)).unwrap();
    assert_eq!(tags, 1);
    let members: Vec<i64> = crate::commands::db_groups::get_group(&conn, gid).unwrap().unwrap()
        .members.into_iter().map(|v| v.id).collect();
    assert_eq!(members, vec![a, src, dst, c]);
}

#[test]
fn transcoded_copy_joins_playlists_right_after_source_and_takes_over_cover() {
    let conn = setup();
    let other = insert_video(&conn, "/m/a.mp4");
    let src = insert_video(&conn, "/m/b.mp4");
    let dst = insert_video(&conn, "/m/b.av1.mkv");
    let pl = insert_playlist(&conn, "p");
    conn.execute("INSERT INTO playlist_items VALUES (?1, ?2, 1)", [pl, other]).unwrap();
    conn.execute("INSERT INTO playlist_items VALUES (?1, ?2, 2)", [pl, src]).unwrap();
    let last = insert_video(&conn, "/m/c.mp4");
    conn.execute("INSERT INTO playlist_items VALUES (?1, ?2, 3)", [pl, last]).unwrap();
    let gid = crate::commands::db_groups::create_group(&conn, "g", "variants", &[other, src]).unwrap();
    conn.execute("UPDATE media_groups SET cover_video_id = ?1 WHERE id = ?2", [src, gid]).unwrap();

    inherit_video_metadata(&conn, src, dst).unwrap();
    let order = |conn: &Connection| -> Vec<i64> {
        let mut stmt = conn
            .prepare("SELECT video_id FROM playlist_items WHERE playlist_id = ?1 ORDER BY position")
            .unwrap();
        stmt.query_map([pl], |r| r.get(0)).unwrap().map(|r| r.unwrap()).collect()
    };
    // 元を残しても、元のすぐ後ろに入る
    assert_eq!(order(&conn), vec![other, src, dst, last]);
    // もう一度呼んでも二重には入らない
    inherit_video_metadata(&conn, src, dst).unwrap();
    assert_eq!(order(&conn), vec![other, src, dst, last]);

    take_over_group_cover(&conn, src, dst).unwrap();
    delete_videos(&conn, &[src]).unwrap();
    assert_eq!(order(&conn), vec![other, dst, last]);
    let cover: Option<i64> = conn.query_row(
        "SELECT cover_video_id FROM media_groups WHERE id = ?1", [gid], |r| r.get(0),
    ).unwrap();
    assert_eq!(cover, Some(dst));
}
