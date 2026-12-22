//! ファイルの同一性 (デバイス番号と inode) を記録して、名前の変更・移動のあとも項目を同じファイルに結び付ける。
//!
//! 監視のイベントだけでは追えない場合がある: 名前の入れ替え (a→tmp、b→a、tmp→b) や連番のずらし
//! (ep2→ep3、ep1→ep2) では同じパスに「消えた」「現れた」が重なって 1 つのイベントにまとまって届く。
//! アプリを閉じている間に移したものも、再スキャンでは新しいファイルにしか見えない。
//! 同じドライブの中の名前の変更・移動では inode が変わらないので、現れたファイルの inode を記録と
//! 照らし合わせて、どの項目のファイルかを決める。
//!
//! 記録は `media_file_identity` (video_id ごとに 1 行、動画を消すと CASCADE で消える)。
//! 解析結果のキャッシュと違い、ファイルが消えた後では取り直せないので、消える前に記録しておく:
//! 取り込んだあと (`db_fill_file_identities`)・監視で現れたとき・再スキャン・アプリで移したとき。
//!
//! 取り違えを防ぐため、inode に加えて記録したときの「サイズ:更新日時(ns)」も一致したときだけ同じファイルとみなす
//! (名前の変更・移動では変わらない)。消えたファイルの inode が使い回されても、別のファイルとは結び付かない。
//! Windows では inode に当たるものを安定して取れないので記録せず、これまで通りパスだけで扱う。

use std::collections::HashSet;
use std::path::Path;
use std::time::UNIX_EPOCH;

use rusqlite::{Connection, OptionalExtension};
use tauri::State;

use crate::db::DbState;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct FileIdentity {
    dev: i64,
    ino: i64,
    /// 「サイズ:更新日時(ns)」
    key: String,
}

/// パスにあるファイルの同一性。ファイルが無い・調べられない・Windows では None
pub(crate) fn identity_of(path: &Path) -> Option<FileIdentity> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let meta = std::fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
        // SQLite の INTEGER は符号付き 64 ビットなので、ビットをそのまま入れる
        Some(FileIdentity { dev: meta.dev() as i64, ino: meta.ino() as i64, key: format!("{}:{mtime}", meta.len()) })
    }
    #[cfg(not(unix))]
    {
        let _ = path;
        None
    }
}

fn upsert(conn: &Connection, video_id: i64, ident: &FileIdentity) -> Result<(), String> {
    conn.execute(
        "INSERT INTO media_file_identity (video_id, dev, ino, identity_key) VALUES (?1, ?2, ?3, ?4)
         ON CONFLICT (video_id) DO UPDATE SET
           dev = excluded.dev, ino = excluded.ino, identity_key = excluded.identity_key,
           recorded_at = CURRENT_TIMESTAMP
         WHERE dev != excluded.dev OR ino != excluded.ino OR identity_key != excluded.identity_key",
        rusqlite::params![video_id, ident.dev, ident.ino, ident.key],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// パスにある項目の同一性を、今のファイルで記録し直す (変わっていなければ書かない)
pub(crate) fn record_identities_for_paths(conn: &Connection, paths: &[&str]) -> Result<(), String> {
    let mut find = conn.prepare_cached("SELECT id FROM videos WHERE path = ?1").map_err(|e| e.to_string())?;
    for path in paths {
        let Some(ident) = identity_of(Path::new(path)) else { continue };
        let id: Option<i64> = find.query_row([path], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        if let Some(id) = id {
            upsert(conn, id, &ident)?;
        }
    }
    Ok(())
}

/// 現れたファイル (監視で現れた・再スキャンで見つけた新しいパス) を、同一性の記録で項目に結び付ける。
///
/// 記録と一致し、もとのパスにはもうそのファイルが無い項目があれば、その項目をここへ移す
/// (「見つからない」なら元に戻す)。移る先にいた項目は、自分も別の場所へ移るのでなければ「見つからない」にして
/// パスを空ける (パスは重ならないよう `元のパス#id` にする。ファイルが戻ってくればまたここで結び付く)。
///
/// 結び付けた・もとから合っていたパスを返す。呼び出し側はそれ以外を今まで通り追加する
/// (`INSERT OR IGNORE` なら、結び付けたパスにはもう項目があるので何も起きない)。
/// 書き換えは何文にも分かれるので、呼び出し側のトランザクションの中で呼ぶ
pub(crate) fn relink_by_identity(conn: &Connection, arrivals: &[(&str, &str)]) -> Result<HashSet<String>, String> {
    let mut handled: HashSet<String> = HashSet::new();
    // (項目, 移る先, タイトル)
    let mut moves: Vec<(i64, String, String)> = Vec::new();
    let mut moving: HashSet<i64> = HashSet::new();
    {
        let mut candidates = conn
            .prepare_cached(
                "SELECT v.id, v.path FROM media_file_identity i JOIN videos v ON v.id = i.video_id
                 WHERE i.dev = ?1 AND i.ino = ?2 AND i.identity_key = ?3
                 ORDER BY v.status = 'missing' DESC, v.id",
            )
            .map_err(|e| e.to_string())?;
        for &(path, title) in arrivals {
            if handled.contains(path) {
                continue;
            }
            let Some(ident) = identity_of(Path::new(path)) else { continue };
            let found: Vec<(i64, String)> = candidates
                .query_map(rusqlite::params![ident.dev, ident.ino, ident.key], |r| Ok((r.get(0)?, r.get(1)?)))
                .map_err(|e| e.to_string())?
                .collect::<rusqlite::Result<_>>()
                .map_err(|e| e.to_string())?;
            if found.iter().any(|(_, p)| p == path) {
                // もとからこのパスの項目のファイル
                handled.insert(path.to_string());
                continue;
            }
            // もとのパスにまだ同じファイルがあるもの (ハードリンク) は移ってきたのではない
            let owner = found
                .into_iter()
                .find(|(id, p)| !moving.contains(id) && identity_of(Path::new(p)).as_ref() != Some(&ident));
            if let Some((id, _)) = owner {
                moving.insert(id);
                moves.push((id, path.to_string(), title.to_string()));
                handled.insert(path.to_string());
            }
        }
    }
    if moves.is_empty() {
        return Ok(handled);
    }

    let mut occupant_of =
        conn.prepare_cached("SELECT id FROM videos WHERE path = ?1").map_err(|e| e.to_string())?;
    let mut displaced: Vec<(i64, String)> = Vec::new();
    for (id, path, _) in &moves {
        let occupant: Option<i64> =
            occupant_of.query_row([path], |r| r.get(0)).optional().map_err(|e| e.to_string())?;
        if let Some(occ) = occupant {
            if occ != *id && !moving.contains(&occ) {
                displaced.push((occ, path.clone()));
            }
        }
    }

    // path は UNIQUE なので、入れ替え (a↔b) でもぶつからないよう、いったん仮のパスにしてから付け替える
    for id in moving.iter().copied().chain(displaced.iter().map(|(id, _)| *id)) {
        conn.execute("UPDATE videos SET path = ?1 WHERE id = ?2", rusqlite::params![format!("\u{1}relink:{id}"), id])
            .map_err(|e| e.to_string())?;
    }
    for (id, path, title) in &moves {
        conn.execute(
            "UPDATE videos SET path = ?1, title = ?2,
                    status = CASE WHEN status = 'missing' THEN 'active' ELSE status END
             WHERE id = ?3",
            rusqlite::params![path, title, id],
        )
        .map_err(|e| e.to_string())?;
    }
    for (id, path) in &displaced {
        conn.execute(
            "UPDATE videos SET path = ?1, status = 'missing' WHERE id = ?2",
            rusqlite::params![format!("{path}#{id}"), id],
        )
        .map_err(|e| e.to_string())?;
    }
    Ok(handled)
}

/// `path` にいる `exclude_id` 以外の項目を「見つからない」にしてパスを空ける (消さない)。
/// 監視で名前の変更を反映するときに、移る先に別の項目がいたら呼ぶ
pub(crate) fn park_conflicting(conn: &Connection, path: &str, exclude_id: i64) -> Result<(), String> {
    conn.execute(
        "UPDATE videos SET path = path || '#' || id, status = 'missing' WHERE path = ?1 AND id != ?2",
        rusqlite::params![path, exclude_id],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

/// 同一性の記録が無い項目 (取り込んだばかり・この仕組みより前からある項目) を記録する。記録した件数を返す。
/// ファイルを調べる間は DB をふさがない
#[tauri::command]
pub async fn db_fill_file_identities(state: State<'_, DbState>) -> Result<usize, String> {
    let rows: Vec<(i64, String)> = {
        let conn = state.conn_read()?;
        let mut stmt = conn
            .prepare(
                "SELECT v.id, v.path FROM videos v
                 LEFT JOIN media_file_identity i ON i.video_id = v.id
                 WHERE i.video_id IS NULL AND v.media_type != 'link' AND v.status != 'missing'",
            )
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
            .map_err(|e| e.to_string())?
            .collect::<rusqlite::Result<_>>()
            .map_err(|e| e.to_string())?;
        rows
    };
    if rows.is_empty() {
        return Ok(0);
    }
    let found: Vec<(i64, FileIdentity)> = tokio::task::spawn_blocking(move || {
        rows.into_iter().filter_map(|(id, p)| identity_of(Path::new(&p)).map(|i| (id, i))).collect()
    })
    .await
    .map_err(|e| e.to_string())?;
    let conn = state.conn()?;
    let tx = conn.unchecked_transaction().map_err(|e| e.to_string())?;
    for (id, ident) in &found {
        // 調べている間に消された項目は飛ばす (外部キーで失敗させない)
        tx.execute(
            "INSERT OR IGNORE INTO media_file_identity (video_id, dev, ino, identity_key)
             SELECT ?1, ?2, ?3, ?4 WHERE EXISTS (SELECT 1 FROM videos WHERE id = ?1)",
            rusqlite::params![id, ident.dev, ident.ino, ident.key],
        )
        .map_err(|e| e.to_string())?;
    }
    tx.commit().map_err(|e| e.to_string())?;
    Ok(found.len())
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    struct Fixture {
        dir: std::path::PathBuf,
        conn: Connection,
    }

    impl Fixture {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!("file_identity_{name}_{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            let conn = Connection::open_in_memory().unwrap();
            crate::db::schema::init_db(&conn).unwrap();
            Self { dir, conn }
        }
        fn p(&self, rel: &str) -> String {
            self.dir.join(rel).to_string_lossy().into_owned()
        }
        /// ファイルを作って項目にし、同一性を記録する
        fn add(&self, rel: &str, body: &[u8]) -> i64 {
            std::fs::write(self.p(rel), body).unwrap();
            self.conn
                .execute("INSERT INTO videos (path, title, status) VALUES (?1, ?2, 'active')", [self.p(rel), rel.into()])
                .unwrap();
            let id = self.conn.last_insert_rowid();
            record_identities_for_paths(&self.conn, &[&self.p(rel)]).unwrap();
            id
        }
        fn mv(&self, from: &str, to: &str) {
            std::fs::rename(self.p(from), self.p(to)).unwrap();
        }
        fn row(&self, id: i64) -> (String, String) {
            self.conn
                .query_row("SELECT path, status FROM videos WHERE id = ?1", [id], |r| Ok((r.get(0)?, r.get(1)?)))
                .unwrap()
        }
        fn relink(&self, rels: &[&str]) -> HashSet<String> {
            let paths: Vec<String> = rels.iter().map(|r| self.p(r)).collect();
            let arrivals: Vec<(&str, &str)> = paths.iter().map(|p| (p.as_str(), "t")).collect();
            relink_by_identity(&self.conn, &arrivals).unwrap()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    #[test]
    fn swap_follows_the_files() {
        let f = Fixture::new("swap");
        let a = f.add("a.mp4", b"aaaa");
        let b = f.add("b.mp4", b"bb");
        f.mv("a.mp4", "tmp.mp4");
        f.mv("b.mp4", "a.mp4");
        f.mv("tmp.mp4", "b.mp4");
        let handled = f.relink(&["b.mp4", "a.mp4"]);
        assert_eq!(handled.len(), 2);
        assert_eq!(f.row(a), (f.p("b.mp4"), "active".into()));
        assert_eq!(f.row(b), (f.p("a.mp4"), "active".into()));
    }

    #[test]
    fn shift_follows_the_files() {
        let f = Fixture::new("shift");
        let e1 = f.add("ep1.mp4", b"1");
        let e2 = f.add("ep2.mp4", b"22");
        let e3 = f.add("ep3.mp4", b"333");
        f.mv("ep3.mp4", "ep4.mp4");
        f.mv("ep2.mp4", "ep3.mp4");
        f.mv("ep1.mp4", "ep2.mp4");
        f.relink(&["ep2.mp4", "ep3.mp4", "ep4.mp4"]);
        assert_eq!(f.row(e1).0, f.p("ep2.mp4"));
        assert_eq!(f.row(e2).0, f.p("ep3.mp4"));
        assert_eq!(f.row(e3).0, f.p("ep4.mp4"));
    }

    #[test]
    fn missing_item_comes_back_under_another_name() {
        let f = Fixture::new("back");
        let a = f.add("a.mp4", b"aaaa");
        f.conn.execute("UPDATE videos SET status = 'missing' WHERE id = ?1", [a]).unwrap();
        f.mv("a.mp4", "renamed.mp4");
        f.relink(&["renamed.mp4"]);
        assert_eq!(f.row(a), (f.p("renamed.mp4"), "active".into()));
    }

    #[test]
    fn overwritten_item_is_parked_as_missing_not_deleted() {
        let f = Fixture::new("overwrite");
        let a = f.add("a.mp4", b"aaaa");
        let b = f.add("b.mp4", b"bb");
        // b で a を上書き (a の中身はもう無い)
        f.mv("b.mp4", "a.mp4");
        f.relink(&["a.mp4"]);
        assert_eq!(f.row(b), (f.p("a.mp4"), "active".into()));
        assert_eq!(f.row(a), (format!("{}#{a}", f.p("a.mp4")), "missing".into()));
    }

    #[test]
    fn changed_file_is_not_linked() {
        let f = Fixture::new("changed");
        let a = f.add("a.mp4", b"aaaa");
        f.mv("a.mp4", "b.mp4");
        std::fs::write(f.p("b.mp4"), b"different size").unwrap();
        assert!(f.relink(&["b.mp4"]).is_empty());
        assert_eq!(f.row(a).0, f.p("a.mp4"));
    }

    #[test]
    fn hard_link_is_not_treated_as_a_move() {
        let f = Fixture::new("hardlink");
        let a = f.add("a.mp4", b"aaaa");
        std::fs::hard_link(f.p("a.mp4"), f.p("link.mp4")).unwrap();
        assert!(f.relink(&["link.mp4"]).is_empty());
        assert_eq!(f.row(a).0, f.p("a.mp4"));
    }

    #[test]
    fn unchanged_path_is_handled_without_moving() {
        let f = Fixture::new("same");
        let a = f.add("a.mp4", b"aaaa");
        assert_eq!(f.relink(&["a.mp4"]).len(), 1);
        assert_eq!(f.row(a).0, f.p("a.mp4"));
    }
}
