//! 動画ごとの音量の差をならす。
//!
//! ffmpeg の ebur128 で各動画の音量 (ラウドネス、LUFS) を測って `media_loudness` に取っておき、
//! 再生するときに目標の音量 (設定 `loudness_target`) との差だけ上げ下げする (設定 `normalize_loudness`)。
//! 動画の中の音の強弱は変えず、動画どうしの差だけを揃える。
//! さらに動画ごとに手で付けた補正 (`videos.volume_offset`、dB) を足す。
//!
//! - 上げるときは mpv の音声フィルタにリミッターも挟み、音割れを防ぐ
//! - 長い動画は全体を読まず、全体に散らした何か所かを読んで測る (`sampled`)
//! - `loudness_key`: 測ったときの「サイズ:更新日時(ns)」。サイズが `videos.file_size` と食い違えば測り直す
//! - `lufs` が NULL = 音がない (音声トラックがない・無音)。上げ下げしない

use std::time::UNIX_EPOCH;

use serde::Serialize;

use super::settings::SharedAppSettings;
use super::transcode::probe_media;
use super::utils::{background_command, validate_video_path};
use crate::db::DbState;

/// 目標の音量の既定 (LUFS)
pub const DEFAULT_TARGET_LUFS: f64 = -18.0;
/// 設定で選べる目標の範囲
const TARGET_RANGE: (f64, f64) = (-30.0, -10.0);
/// 自動で上げ下げする幅の上限 (dB)。極端に小さい・大きい動画でも、これ以上は動かさない
const AUTO_GAIN_RANGE: (f64, f64) = (-15.0, 12.0);
/// 手での補正の範囲 (dB)
pub const OFFSET_RANGE: (f64, f64) = (-20.0, 20.0);
/// 自動と手での補正を足した全体の範囲 (dB)
const TOTAL_GAIN_RANGE: (f64, f64) = (-30.0, 20.0);
/// これより静かな測定結果は「音がない」とみなす (ebur128 は無音を -70 LUFS と返す)
const SILENT_LUFS: f64 = -60.0;
/// 0.05 dB 未満の上げ下げはしない
const GAIN_EPSILON: f64 = 0.05;
/// mpv の音声フィルタのラベル (付け替えるときに使う)
const AF_LABEL: &str = "@loudness";

/// これより短いファイルは全体を読む
const SAMPLE_MIN_DURATION: f64 = 600.0;
/// 長いファイルで読む箇所の数と、1 か所あたりの秒数 (合わせて 4 分)
const SAMPLE_WINDOWS: usize = 16;
const SAMPLE_SECS: f64 = 15.0;

/// まだ測っていない (測った後にファイルが変わった) 動画・音声の条件
pub(crate) const UNMEASURED_FILTER: &str = "media_type IN ('video', 'audio')
           AND status != 'missing'
           AND COALESCE(has_audio, 1) != 0
           AND NOT EXISTS (
             SELECT 1 FROM media_loudness ml
             WHERE ml.video_id = videos.id
               AND (videos.file_size IS NULL OR ml.loudness_key LIKE (videos.file_size || ':%')))";

/// 測った結果
#[derive(Serialize, Debug, Clone, Copy, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Loudness {
    /// 統合ラウドネス (LUFS)。音がなければ None
    pub lufs: Option<f64>,
    /// 最大の標本値 (dBFS)
    pub peak_db: Option<f64>,
    /// 何か所かを読んだだけの見積もり
    pub sampled: bool,
}

/// 詳細画面・再生バーに出す、1 本の動画の音量の調整
#[derive(Serialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct VolumeInfo {
    /// 測った結果。まだ測っていなければ None
    pub loudness: Option<Loudness>,
    /// 手で付けた補正 (dB)
    pub offset_db: f64,
    /// 自動で上げ下げする量 (dB)。揃えない設定・測っていない・音がないときは 0
    pub auto_gain_db: f64,
    /// 再生するときに実際にかける量 (dB)
    pub total_gain_db: f64,
    /// 設定で揃えるようにしているか
    pub normalize: bool,
    /// 目標の音量 (LUFS)
    pub target_lufs: f64,
}

#[derive(Serialize)]
pub struct UnmeasuredVideo {
    pub id: i64,
}

// ── 上げ下げの量 ─────────────────────────────────────────────────────────────

pub(crate) fn clamp_target(target: f64) -> f64 {
    if target.is_finite() {
        target.clamp(TARGET_RANGE.0, TARGET_RANGE.1)
    } else {
        DEFAULT_TARGET_LUFS
    }
}

pub(crate) fn clamp_offset(offset: f64) -> f64 {
    if offset.is_finite() {
        offset.clamp(OFFSET_RANGE.0, OFFSET_RANGE.1)
    } else {
        0.0
    }
}

/// 目標に揃えるための量 (dB)。音がなければ 0
fn auto_gain(lufs: Option<f64>, target: f64) -> f64 {
    match lufs {
        Some(l) if l.is_finite() && l > SILENT_LUFS => (target - l).clamp(AUTO_GAIN_RANGE.0, AUTO_GAIN_RANGE.1),
        _ => 0.0,
    }
}

fn total_gain(auto: f64, offset: f64) -> f64 {
    (auto + offset).clamp(TOTAL_GAIN_RANGE.0, TOTAL_GAIN_RANGE.1)
}

/// mpv の `af` に入れる値。上げ下げしないなら空 (フィルタを外す)。
/// 上げるときはリミッターで -1 dBFS (0.89) を超えないようにする (自動で音量を戻す `level` は切る)
pub(crate) fn af_for_gain(gain: f64) -> String {
    if !gain.is_finite() || gain.abs() < GAIN_EPSILON {
        return String::new();
    }
    let volume = format!("volume={gain:.2}dB");
    if gain > 0.0 {
        format!("{AF_LABEL}:lavfi=[{volume},alimiter=limit=0.89:level=0]")
    } else {
        format!("{AF_LABEL}:lavfi=[{volume}]")
    }
}

// ── ffmpeg の ebur128 ────────────────────────────────────────────────────────

/// ebur128 の最後の要約から、統合ラウドネス (I) と最大の標本値 (Peak) を読む
fn parse_summary(stderr: &str) -> (Option<f64>, Option<f64>) {
    let Some(summary) = stderr.rsplit("Summary:").next().filter(|_| stderr.contains("Summary:")) else {
        return (None, None);
    };
    let value = |label: &str| {
        summary.lines().find_map(|line| {
            let rest = line.trim().strip_prefix(label)?;
            let v = rest.split_whitespace().next()?;
            if v == "-inf" {
                Some(f64::NEG_INFINITY)
            } else {
                v.parse::<f64>().ok()
            }
        })
    };
    (value("I:"), value("Peak:"))
}

/// 読む区間 (開始秒, 長さ秒)。短いファイルは None (全体を読む)
fn sample_windows(duration: f64) -> Option<Vec<(f64, f64)>> {
    (duration >= SAMPLE_MIN_DURATION).then(|| {
        (0..SAMPLE_WINDOWS)
            .map(|k| {
                let center = duration * (k as f64 + 0.5) / SAMPLE_WINDOWS as f64;
                ((center - SAMPLE_SECS / 2.0).clamp(0.0, duration - SAMPLE_SECS), SAMPLE_SECS)
            })
            .collect()
    })
}

/// 区間ごとに開いた入力の音声トラック `index` をつなぎ、ebur128 で測るフィルタ
fn ebur128_graph(inputs: usize, index: usize) -> String {
    let joined: String = (0..inputs).map(|i| format!("[{i}:{index}]")).collect();
    let concat = if inputs > 1 { format!("concat=n={inputs}:v=0:a=1,") } else { String::new() };
    format!("{joined}{concat}ebur128=peak=sample:framelog=quiet[out]")
}

async fn run_ebur128(ffmpeg_path: &str, path: &str, index: usize, windows: &[(f64, f64)]) -> Result<(Option<f64>, Option<f64>), String> {
    let mut cmd = background_command(ffmpeg_path);
    cmd.args(["-nostdin", "-hide_banner", "-nostats", "-v", "info"]);
    if windows.is_empty() {
        cmd.args(["-vn", "-sn", "-dn", "-i", path]);
    }
    for (start, len) in windows {
        cmd.args(["-vn", "-sn", "-dn", "-ss", &format!("{start:.3}"), "-t", &format!("{len:.3}"), "-i", path]);
    }
    cmd.args(["-filter_complex", &ebur128_graph(windows.len().max(1), index)]);
    cmd.args(["-map", "[out]", "-f", "null", "-"]);
    let out = cmd
        .stdin(std::process::Stdio::null())
        .kill_on_drop(true)
        .output()
        .await
        .map_err(|e| format!("ffmpeg 起動失敗: {e}"))?;
    let stderr = String::from_utf8_lossy(&out.stderr);
    if !out.status.success() {
        let tail: Vec<&str> = stderr.lines().rev().take(3).collect();
        return Err(format!("音量を測れませんでした: {}", tail.into_iter().rev().collect::<Vec<_>>().join(" / ")));
    }
    let (lufs, peak) = parse_summary(&stderr);
    if lufs.is_none() {
        return Err("音量を測れませんでした (ffmpeg の出力を読めません)".to_string());
    }
    Ok((lufs, peak))
}

/// ファイルの音量を測る。mpv が既定で選ぶのと同じく、最初の音声トラックを測る
async fn measure(ffmpeg_path: &str, ffprobe_path: &str, path: &str) -> Result<Loudness, String> {
    let info = probe_media(ffprobe_path, path).await?;
    let Some(audio) = info.streams.iter().find(|s| s.codec_type == "audio") else {
        return Ok(Loudness { lufs: None, peak_db: None, sampled: false });
    };
    let (result, sampled) = match sample_windows(info.duration) {
        Some(windows) => match run_ebur128(ffmpeg_path, path, audio.index, &windows).await {
            Ok(r) => (r, true),
            // 途中を読めない形式は全体を読む
            Err(e) => {
                log::debug!("[loudness] 一部だけ読めませんでした ({path}): {e}");
                (run_ebur128(ffmpeg_path, path, audio.index, &[]).await?, false)
            }
        },
        None => (run_ebur128(ffmpeg_path, path, audio.index, &[]).await?, false),
    };
    let (lufs, peak) = result;
    Ok(Loudness {
        lufs: lufs.filter(|l| l.is_finite() && *l > SILENT_LUFS),
        peak_db: peak.filter(|p| p.is_finite()),
        sampled,
    })
}

// ── DB ───────────────────────────────────────────────────────────────────────

fn file_key(meta: &std::fs::Metadata) -> Option<String> {
    let mtime = meta.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos();
    Some(format!("{}:{mtime}", meta.len()))
}

fn save(conn: &rusqlite::Connection, video_id: i64, key: &str, l: &Loudness) -> Result<(), String> {
    // 測っている間に消えた動画の分は入れない
    conn.execute(
        "INSERT INTO media_loudness (video_id, loudness_key, lufs, peak_db, sampled, measured_at)
         SELECT id, ?2, ?3, ?4, ?5, CURRENT_TIMESTAMP FROM videos WHERE id = ?1
         ON CONFLICT(video_id) DO UPDATE SET loudness_key = excluded.loudness_key, lufs = excluded.lufs,
             peak_db = excluded.peak_db, sampled = excluded.sampled, measured_at = excluded.measured_at",
        rusqlite::params![video_id, key, l.lufs, l.peak_db, l.sampled as i64],
    )
    .map(|_| ())
    .map_err(|e| e.to_string())
}

/// 保存済みの結果と手での補正。測っていない (またはファイルが変わった) なら結果は None。動画がなければエラー
fn load(conn: &rusqlite::Connection, video_id: i64) -> Result<(Option<Loudness>, f64), String> {
    conn.query_row(
        "SELECT v.volume_offset, ml.video_id IS NOT NULL, ml.lufs, ml.peak_db, COALESCE(ml.sampled, 0)
         FROM videos v
         LEFT JOIN media_loudness ml ON ml.video_id = v.id
           AND (v.file_size IS NULL OR ml.loudness_key LIKE (v.file_size || ':%'))
         WHERE v.id = ?1",
        [video_id],
        |r| {
            let measured: bool = r.get(1)?;
            let loudness = measured
                .then(|| -> rusqlite::Result<Loudness> {
                    Ok(Loudness { lufs: r.get(2)?, peak_db: r.get(3)?, sampled: r.get::<_, i64>(4)? != 0 })
                })
                .transpose()?;
            Ok((loudness, r.get::<_, f64>(0)?))
        },
    )
    .map_err(|e| format!("動画が見つかりません: {e}"))
}

/// 設定の「揃える」と「目標」
#[derive(Clone, Copy, Debug)]
pub(crate) struct Policy {
    pub normalize: bool,
    pub target: f64,
}

impl Policy {
    pub(crate) fn from_settings(settings: &SharedAppSettings) -> Result<Self, String> {
        let s = settings.lock().map_err(|e| e.to_string())?;
        Ok(Policy { normalize: s.normalize_loudness, target: clamp_target(s.loudness_target) })
    }
}

fn volume_info(loudness: Option<Loudness>, offset: f64, policy: Policy) -> VolumeInfo {
    let auto = if policy.normalize { auto_gain(loudness.and_then(|l| l.lufs), policy.target) } else { 0.0 };
    VolumeInfo {
        loudness,
        offset_db: offset,
        auto_gain_db: auto,
        total_gain_db: total_gain(auto, offset),
        normalize: policy.normalize,
        target_lufs: policy.target,
    }
}

/// 1 本の動画の音量の調整 (DB から)
pub(crate) fn volume_info_for(conn: &rusqlite::Connection, video_id: i64, policy: Policy) -> Result<VolumeInfo, String> {
    let (loudness, offset) = load(conn, video_id)?;
    Ok(volume_info(loudness, offset, policy))
}

/// まだ測っていない動画。最近追加したもの・よく見るものから
fn query_unmeasured(conn: &rusqlite::Connection, limit: Option<i64>) -> Result<Vec<UnmeasuredVideo>, String> {
    let mut stmt = conn
        .prepare(&format!(
            "SELECT id FROM videos WHERE {UNMEASURED_FILTER}
             ORDER BY last_viewed_at IS NULL, last_viewed_at DESC, created_at DESC, id DESC LIMIT ?1"
        ))
        .map_err(|e| e.to_string())?;
    let rows = stmt
        .query_map([limit.filter(|n| *n >= 0).unwrap_or(-1)], |r| Ok(UnmeasuredVideo { id: r.get(0)? }))
        .map_err(|e| e.to_string())?;
    rows.collect::<Result<Vec<_>, _>>().map_err(|e| e.to_string())
}

/// 1 本の動画の音量を測って保存する
pub(crate) async fn measure_and_save(db_state: &DbState, settings: &SharedAppSettings, video_id: i64) -> Result<Loudness, String> {
    let path: String = {
        let conn = db_state.conn_read()?;
        conn.query_row("SELECT path FROM videos WHERE id = ?1", [video_id], |r| r.get(0))
            .map_err(|e| format!("動画が見つかりません: {e}"))?
    };
    validate_video_path(&path)?;
    let (ffmpeg_path, ffprobe_path) = {
        let s = settings.lock().map_err(|e| e.to_string())?;
        (s.ffmpeg_path.clone(), s.ffprobe_path.clone())
    };
    let meta = tokio::fs::metadata(&path).await.map_err(|e| format!("ファイルを読めません: {e}"))?;
    let key = file_key(&meta).ok_or("ファイルの更新日時を読めません")?;
    let loudness = measure(&ffmpeg_path, &ffprobe_path, &path).await?;
    let conn = db_state.conn()?;
    save(&conn, video_id, &key, &loudness)?;
    Ok(loudness)
}

// ── Tauri コマンド ───────────────────────────────────────────────────────────

/// まだ音量を測っていない動画・音声 (`limit` 件まで)
#[tauri::command]
pub async fn get_videos_without_loudness(
    db_state: tauri::State<'_, DbState>,
    limit: Option<i64>,
) -> Result<Vec<UnmeasuredVideo>, String> {
    let conn = db_state.conn_read()?;
    query_unmeasured(&conn, limit)
}

/// 1 本の動画の音量を測って保存し、調整を返す。再生中の動画なら測った結果をすぐ反映する
#[tauri::command]
pub async fn measure_loudness(
    db_state: tauri::State<'_, DbState>,
    app_settings: tauri::State<'_, SharedAppSettings>,
    mpv_state: tauri::State<'_, super::mpv::SharedMpvState>,
    video_id: i64,
) -> Result<VolumeInfo, String> {
    measure_and_save(&db_state, &app_settings, video_id).await?;
    let info = {
        let conn = db_state.conn_read()?;
        volume_info_for(&conn, video_id, Policy::from_settings(&app_settings)?)?
    };
    super::mpv::apply_gain_if_current(&mpv_state, video_id, info.total_gain_db);
    Ok(info)
}

/// 1 本の動画の音量の調整
#[tauri::command]
pub async fn get_volume_info(
    db_state: tauri::State<'_, DbState>,
    app_settings: tauri::State<'_, SharedAppSettings>,
    video_id: i64,
) -> Result<VolumeInfo, String> {
    let conn = db_state.conn_read()?;
    volume_info_for(&conn, video_id, Policy::from_settings(&app_settings)?)
}

/// 動画ごとの補正 (dB) を保存する。再生中の動画ならすぐ反映する
#[tauri::command]
pub async fn set_volume_offset(
    db_state: tauri::State<'_, DbState>,
    app_settings: tauri::State<'_, SharedAppSettings>,
    mpv_state: tauri::State<'_, super::mpv::SharedMpvState>,
    video_id: i64,
    offset_db: f64,
) -> Result<VolumeInfo, String> {
    let offset = (clamp_offset(offset_db) * 10.0).round() / 10.0;
    let info = {
        let conn = db_state.conn()?;
        let updated = conn
            .execute("UPDATE videos SET volume_offset = ?1 WHERE id = ?2", rusqlite::params![offset, video_id])
            .map_err(|e| e.to_string())?;
        if updated == 0 {
            return Err("動画が見つかりません".to_string());
        }
        volume_info_for(&conn, video_id, Policy::from_settings(&app_settings)?)?
    };
    super::mpv::apply_gain_if_current(&mpv_state, video_id, info.total_gain_db);
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::schema::init_db;

    const POLICY: Policy = Policy { normalize: true, target: -18.0 };

    #[test]
    fn parse_summary_reads_integrated_and_peak() {
        let stderr = "\
[Parsed_ebur128_0 @ 0x1] t: 0.1 M: -120.7 S: -120.7 I: -70.0 LUFS
[Parsed_ebur128_1 @ 0x7f] Summary:

  Integrated loudness:
    I:         -41.8 LUFS
    Threshold: -51.8 LUFS

  Loudness range:
    LRA:         0.0 LU

  Sample peak:
    Peak:      -38.1 dBFS
";
        assert_eq!(parse_summary(stderr), (Some(-41.8), Some(-38.1)));
        assert_eq!(parse_summary("no summary"), (None, None));
        let silent = "Summary:\n  Integrated loudness:\n    I: -70.0 LUFS\n  Sample peak:\n    Peak: -inf dBFS\n";
        assert_eq!(parse_summary(silent), (Some(-70.0), Some(f64::NEG_INFINITY)));
    }

    #[test]
    fn gain_moves_toward_target_within_limits() {
        assert_eq!(auto_gain(Some(-24.0), -18.0), 6.0);
        assert_eq!(auto_gain(Some(-10.0), -18.0), -8.0);
        assert_eq!(auto_gain(Some(-45.0), -18.0), AUTO_GAIN_RANGE.1, "上げすぎない");
        assert_eq!(auto_gain(Some(-1.0), -18.0), AUTO_GAIN_RANGE.0, "下げすぎない");
        assert_eq!(auto_gain(None, -18.0), 0.0, "音がなければ動かさない");
        assert_eq!(auto_gain(Some(-70.0), -18.0), 0.0);
        assert_eq!(total_gain(10.0, 15.0), TOTAL_GAIN_RANGE.1);
        assert_eq!(clamp_offset(f64::NAN), 0.0);
        assert_eq!(clamp_target(-50.0), TARGET_RANGE.0);
    }

    #[test]
    fn af_adds_limiter_only_when_boosting() {
        assert_eq!(af_for_gain(0.0), "");
        assert_eq!(af_for_gain(0.01), "");
        assert_eq!(af_for_gain(-6.0), "@loudness:lavfi=[volume=-6.00dB]");
        assert_eq!(af_for_gain(4.5), "@loudness:lavfi=[volume=4.50dB,alimiter=limit=0.89:level=0]");
    }

    #[test]
    fn windows_cover_long_files_and_graph_concats_them() {
        assert!(sample_windows(300.0).is_none());
        let w = sample_windows(3600.0).unwrap();
        assert_eq!(w.len(), SAMPLE_WINDOWS);
        assert!(w.iter().all(|(s, l)| *s >= 0.0 && s + l <= 3600.0));
        assert_eq!(ebur128_graph(1, 2), "[0:2]ebur128=peak=sample:framelog=quiet[out]");
        assert_eq!(ebur128_graph(2, 1), "[0:1][1:1]concat=n=2:v=0:a=1,ebur128=peak=sample:framelog=quiet[out]");
    }

    #[test]
    fn stored_loudness_is_used_only_while_file_size_matches() {
        let conn = rusqlite::Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        conn.execute("INSERT INTO videos (path, media_type, status, file_size) VALUES ('/m/a.mp4', 'video', 'active', 100)", [])
            .unwrap();
        let a = conn.last_insert_rowid();
        conn.execute("INSERT INTO videos (path, media_type, status) VALUES ('/m/b.jpg', 'image', 'active')", []).unwrap();

        let ids = |conn: &rusqlite::Connection| -> Vec<i64> {
            query_unmeasured(conn, None).unwrap().into_iter().map(|v| v.id).collect()
        };
        assert_eq!(ids(&conn), vec![a], "画像は測らない");
        let info = volume_info_for(&conn, a, POLICY).unwrap();
        assert_eq!((info.loudness, info.total_gain_db), (None, 0.0));

        save(&conn, a, "100:1", &Loudness { lufs: Some(-24.0), peak_db: Some(-3.0), sampled: true }).unwrap();
        conn.execute("UPDATE videos SET volume_offset = -2 WHERE id = ?1", [a]).unwrap();
        assert!(ids(&conn).is_empty());
        let info = volume_info_for(&conn, a, POLICY).unwrap();
        assert_eq!(info.loudness.unwrap().lufs, Some(-24.0));
        assert_eq!((info.auto_gain_db, info.offset_db, info.total_gain_db), (6.0, -2.0, 4.0));

        let off = volume_info_for(&conn, a, Policy { normalize: false, target: -18.0 }).unwrap();
        assert_eq!((off.auto_gain_db, off.total_gain_db), (0.0, -2.0), "揃えない設定でも手の補正は効く");

        // ファイルが変わったら測り直す
        conn.execute("UPDATE videos SET file_size = 200 WHERE id = ?1", [a]).unwrap();
        assert_eq!(ids(&conn), vec![a]);
        assert_eq!(volume_info_for(&conn, a, POLICY).unwrap().loudness, None);

        assert!(volume_info_for(&conn, 9999, POLICY).is_err());
        save(&conn, 9999, "1:1", &Loudness { lufs: None, peak_db: None, sampled: false }).unwrap();
        let rows: i64 = conn.query_row("SELECT COUNT(*) FROM media_loudness WHERE video_id = 9999", [], |r| r.get(0)).unwrap();
        assert_eq!(rows, 0, "消えた動画の分は入れない");
    }

    /// 実際の ffmpeg で、-20 dB の音と、それより 10 dB 大きい音の差を測れるか (ffmpeg がない環境では飛ばす)
    #[tokio::test]
    async fn measures_loudness_with_real_ffmpeg() {
        let (ffmpeg, ffprobe) = ("ffmpeg", "ffprobe");
        if std::process::Command::new(ffmpeg).arg("-version").output().is_err() {
            return;
        }
        let dir = std::env::temp_dir().join(format!("loudness_test_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let make = |name: &str, db: i32, secs: u32| {
            let out = dir.join(name);
            let status = std::process::Command::new(ffmpeg)
                .args(["-v", "error", "-y", "-f", "lavfi", "-i", &format!("sine=f=440:r=8000:d={secs}")])
                .args(["-af", &format!("volume={db}dB"), "-c:a", "pcm_s16le"])
                .arg(&out)
                .status()
                .unwrap();
            assert!(status.success());
            out
        };
        let quiet = make("quiet.wav", -20, 20);
        let loud = make("loud.wav", -10, 20);
        let long = make("long.wav", -20, 700);
        let q = measure(ffmpeg, ffprobe, quiet.to_str().unwrap()).await.unwrap();
        let l = measure(ffmpeg, ffprobe, loud.to_str().unwrap()).await.unwrap();
        let s = measure(ffmpeg, ffprobe, long.to_str().unwrap()).await.unwrap();
        let _ = std::fs::remove_dir_all(&dir);

        let (q, l) = (q.lufs.unwrap(), l.lufs.unwrap());
        assert!(((l - q) - 10.0).abs() < 0.5, "{q} / {l}");
        assert!(!s.sampled || (s.lufs.unwrap() - q).abs() < 0.5, "何か所かを読んでも同じ値になる");
        assert!(s.sampled);
    }
}
