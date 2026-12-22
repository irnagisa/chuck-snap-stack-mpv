//! ディスク (ボリューム) の容量。
//!
//! ホームの「ストレージ」と整理画面の「ドライブ別」で使う。出すのはホームフォルダのあるボリュームと、
//! ライブラリのファイル・監視フォルダ (整理画面ではアプリのデータも) があるボリューム

use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;
use sysinfo::Disks;
use tauri::{AppHandle, Manager};

use crate::db::DbState;

/// ボリューム 1 つの容量
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    /// ボリューム名 (macOS は「Macintosh HD」など)。取れなければマウント先の名前
    pub name: String,
    pub mount_point: String,
    pub total_bytes: u64,
    pub available_bytes: u64,
    pub used_bytes: u64,
    /// 外付け・取り外せるドライブ
    pub removable: bool,
    /// ホームフォルダのあるボリューム
    pub is_home: bool,
}

/// ホームの「ストレージ」に出すボリューム
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct DiskInfo {
    #[serde(flatten)]
    pub volume: VolumeInfo,
    /// このボリュームにあるライブラリのファイルの合計 (videos.file_size。未取得の行は数えない)
    pub library_bytes: u64,
    pub library_count: u64,
}

#[derive(Debug, Clone)]
pub(crate) struct Mount {
    name: String,
    mount_point: PathBuf,
    total: u64,
    available: u64,
    removable: bool,
}

/// マウントの一覧と、パスがどのマウントにあるかの判定
pub(crate) struct Volumes<F> {
    mounts: Vec<Mount>,
    home: Option<usize>,
    /// フォルダがあるか。外付けを外していると、そのパスがルートのボリュームに当たってしまうのを防ぐ
    exists: F,
    /// フォルダごとに 1 回だけ有無を調べる
    dir_cache: HashMap<PathBuf, Option<usize>>,
}

impl<F: Fn(&Path) -> bool> Volumes<F> {
    pub(crate) fn new(mut mounts: Vec<Mount>, home: &Path, exists: F) -> Self {
        // 同じマウント先が重なって出ることがあるので 1 つにする
        mounts.sort_by(|a, b| a.mount_point.cmp(&b.mount_point));
        mounts.dedup_by(|a, b| a.mount_point == b.mount_point);
        let home = Self::deepest(&mounts, home);
        Self { mounts, home, exists, dir_cache: HashMap::new() }
    }

    /// path を含むマウントのうち、いちばん深いもの
    fn deepest(mounts: &[Mount], path: &Path) -> Option<usize> {
        mounts
            .iter()
            .enumerate()
            .filter(|(_, m)| path.starts_with(&m.mount_point))
            .max_by_key(|(_, m)| m.mount_point.as_os_str().len())
            .map(|(i, _)| i)
    }

    /// フォルダのあるボリューム (フォルダが無ければ None)
    pub(crate) fn of_dir(&mut self, dir: &Path) -> Option<usize> {
        if let Some(&i) = self.dir_cache.get(dir) {
            return i;
        }
        let i = if (self.exists)(dir) { Self::deepest(&self.mounts, dir) } else { None };
        self.dir_cache.insert(dir.to_path_buf(), i);
        i
    }

    /// ファイルのあるボリューム。フォルダが無い (外したドライブ) か、絶対パスでなければ None
    pub(crate) fn of_file(&mut self, path: &str) -> Option<usize> {
        let parent = Path::new(path).parent().filter(|d| d.is_absolute())?;
        self.of_dir(parent)
    }

    pub(crate) fn info(&self, i: usize) -> VolumeInfo {
        let m = &self.mounts[i];
        VolumeInfo {
            name: m.name.clone(),
            mount_point: m.mount_point.to_string_lossy().into_owned(),
            total_bytes: m.total,
            available_bytes: m.available,
            used_bytes: m.total.saturating_sub(m.available),
            removable: m.removable,
            is_home: Some(i) == self.home,
        }
    }

    /// 出すボリュームの順: ホームを先頭に、残りはマウント先の順
    pub(crate) fn ordered(&self, picked: impl IntoIterator<Item = usize>) -> Vec<usize> {
        let mut v: Vec<usize> = picked.into_iter().collect::<BTreeSet<_>>().into_iter().collect();
        v.sort_by(|&a, &b| {
            (Some(b) == self.home)
                .cmp(&(Some(a) == self.home))
                .then_with(|| self.mounts[a].mount_point.cmp(&self.mounts[b].mount_point))
        });
        v
    }

    /// ホームと監視フォルダのあるボリューム (ファイルが無くても出すもの)
    pub(crate) fn base_set(&mut self, watch_dirs: &[String]) -> BTreeSet<usize> {
        let mut set: BTreeSet<usize> = self.home.into_iter().collect();
        for dir in watch_dirs {
            if let Some(i) = self.of_dir(Path::new(dir)) {
                set.insert(i);
            }
        }
        set
    }
}

pub(crate) fn system_mounts() -> Vec<Mount> {
    let disks = match Disks::new_with_refreshed_list() {
        Ok(disks) => disks,
        Err(e) => {
            log::warn!("ドライブの一覧を取得できませんでした: {e}");
            return Vec::new();
        }
    };
    disks
        .iter()
        .map(|d| {
            let mount_point = d.mount_point().to_path_buf();
            let name = d.name().to_string_lossy().trim().to_string();
            let name = if name.is_empty() {
                mount_point
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_else(|| mount_point.to_string_lossy().into_owned())
            } else {
                name
            };
            Mount {
                name,
                mount_point,
                total: d.total_space(),
                available: d.available_space(),
                removable: d.is_removable(),
            }
        })
        .filter(|m| m.total > 0)
        .collect()
}

/// いまのマウントで判定する `Volumes`
pub(crate) fn system_volumes(app: &AppHandle) -> Volumes<fn(&Path) -> bool> {
    let home = app.path().home_dir().unwrap_or_else(|_| PathBuf::from("/"));
    Volumes::new(system_mounts(), &home, |p: &Path| p.is_dir())
}

pub(crate) fn watch_dirs(conn: &rusqlite::Connection) -> Result<Vec<String>, String> {
    conn.prepare("SELECT path FROM watch_dirs")
        .and_then(|mut stmt| stmt.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>())
        .map_err(|e| e.to_string())
}

/// ライブラリのファイルの (パス, 容量)
type LibraryFiles = Vec<(String, Option<u64>)>;

fn library_files(conn: &rusqlite::Connection) -> Result<LibraryFiles, String> {
    conn.prepare("SELECT path, file_size FROM videos WHERE media_type != 'link' AND status != 'missing'")
        .and_then(|mut stmt| {
            stmt.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?.and_then(|s| u64::try_from(s).ok())))
            })?
            .collect::<Result<Vec<_>, _>>()
        })
        .map_err(|e| e.to_string())
}

/// ホームに出すボリュームを選び、ボリュームごとのライブラリの件数・容量を数える
fn pick_disks<F: Fn(&Path) -> bool>(
    volumes: &mut Volumes<F>,
    watch_dirs: &[String],
    files: &[(String, Option<u64>)],
) -> Vec<DiskInfo> {
    let mut usage: HashMap<usize, (u64, u64)> =
        volumes.base_set(watch_dirs).into_iter().map(|i| (i, (0, 0))).collect();
    for (path, size) in files {
        if let Some(i) = volumes.of_file(path) {
            let e = usage.entry(i).or_default();
            e.0 += 1;
            e.1 += size.unwrap_or(0);
        }
    }
    volumes
        .ordered(usage.keys().copied())
        .into_iter()
        .map(|i| DiskInfo { volume: volumes.info(i), library_count: usage[&i].0, library_bytes: usage[&i].1 })
        .collect()
}

#[tauri::command]
pub async fn get_disk_info(app: AppHandle) -> Result<Vec<DiskInfo>, String> {
    tokio::task::spawn_blocking(move || -> Result<Vec<DiskInfo>, String> {
        let read = || -> Result<_, String> {
            let state = app.state::<DbState>();
            let conn = state.conn_read()?;
            Ok((library_files(&conn)?, watch_dirs(&conn)?))
        };
        let (files, watch_dirs) = read().unwrap_or_else(|e| {
            log::warn!("[system] ライブラリのパスを読めませんでした: {e}");
            (Vec::new(), Vec::new())
        });
        let disks = pick_disks(&mut system_volumes(&app), &watch_dirs, &files);
        if disks.is_empty() {
            return Err("ディスク情報を取得できませんでした".to_string());
        }
        Ok(disks)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn mount(name: &str, at: &str, removable: bool) -> Mount {
        Mount { name: name.into(), mount_point: at.into(), total: 1000, available: 400, removable }
    }

    pub(crate) fn mounts() -> Vec<Mount> {
        vec![
            mount("Macintosh HD", "/", false),
            mount("Data", "/System/Volumes/Data", false),
            mount("Ext", "/Volumes/Ext", true),
            mount("NAS", "/Volumes/NAS", false),
        ]
    }

    fn files(v: &[(&str, Option<u64>)]) -> LibraryFiles {
        v.iter().map(|(p, s)| (p.to_string(), *s)).collect()
    }

    #[test]
    fn home_volume_only_when_library_is_on_it() {
        let mut vols = Volumes::new(mounts(), Path::new("/Users/me"), |_: &Path| true);
        let disks = pick_disks(&mut vols, &[], &files(&[("/Users/me/Movies/a.mp4", Some(10))]));
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].volume.name, "Macintosh HD");
        assert!(disks[0].volume.is_home);
        assert_eq!((disks[0].library_count, disks[0].library_bytes), (1, 10));
        assert_eq!(disks[0].volume.used_bytes, 600);
    }

    #[test]
    fn includes_external_volumes_with_files_or_watch_dirs() {
        let fs = files(&[
            ("/Volumes/Ext/v/a.mp4", Some(100)),
            ("/Volumes/Ext/v/b.mp4", None),
            ("/Users/me/c.mp4", Some(5)),
        ]);
        let watch = vec!["/Volumes/NAS/media".to_string()];
        let mut vols = Volumes::new(mounts(), Path::new("/Users/me"), |_: &Path| true);
        let disks = pick_disks(&mut vols, &watch, &fs);
        let names: Vec<_> = disks.iter().map(|d| d.volume.name.as_str()).collect();
        assert_eq!(names, ["Macintosh HD", "Ext", "NAS"]);
        assert_eq!((disks[1].library_count, disks[1].library_bytes), (2, 100));
        assert!(disks[1].volume.removable);
        assert_eq!((disks[2].library_count, disks[2].library_bytes), (0, 0));
    }

    #[test]
    fn skips_files_on_unmounted_volumes() {
        // 外付けを外していると /Volumes/Gone は無く、ルートに数えてはいけない
        let watch = vec!["/Volumes/Gone".to_string()];
        let mut vols =
            Volumes::new(mounts(), Path::new("/Users/me"), |p: &Path| !p.starts_with("/Volumes/Gone"));
        let disks = pick_disks(&mut vols, &watch, &files(&[("/Volumes/Gone/a.mp4", Some(100))]));
        assert_eq!(disks.len(), 1);
        assert_eq!(disks[0].library_count, 0);
    }

    #[test]
    fn dedups_mount_points_and_ignores_relative_paths() {
        let mut ms = mounts();
        ms.push(mount("Ext", "/Volumes/Ext", true));
        let fs = files(&[("/Volumes/Ext/a.mp4", Some(1)), ("https://example.com/x", None)]);
        let mut vols = Volumes::new(ms, Path::new("/Users/me"), |_: &Path| true);
        let disks = pick_disks(&mut vols, &[], &fs);
        assert_eq!(disks.iter().filter(|d| d.volume.mount_point == "/Volumes/Ext").count(), 1);
    }
}
