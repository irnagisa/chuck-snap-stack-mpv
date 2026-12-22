use std::process::Stdio;

use image::DynamicImage;
use serde::{Deserialize, Serialize};

use crate::commands::library::thumbnails::representative_seek;
use crate::commands::settings::SharedAppSettings;
use crate::db::DbState;

// ---------------------------------------------------------------------------
// pHash algorithm (DCT-based)
// ---------------------------------------------------------------------------

/// Resize `img` to 32×32 grayscale, apply 2D DCT, take the top-left 8×8
/// (64 lowest-frequency coefficients) and return a 64-bit hash where each
/// bit is 1 if the coefficient is above the mean, 0 otherwise.
fn phash_from_image(img: &DynamicImage) -> u64 {
    let small = img
        .resize_exact(32, 32, image::imageops::FilterType::Triangle)
        .to_luma8();

    let mut pixels = [[0f64; 32]; 32];
    for (y, row) in pixels.iter_mut().enumerate() {
        for (x, px) in row.iter_mut().enumerate() {
            *px = small.get_pixel(x as u32, y as u32).0[0] as f64;
        }
    }

    let dct = dct2d(&pixels);

    let mut values = [0f64; 64];
    for y in 0..8usize {
        for x in 0..8usize {
            values[y * 8 + x] = dct[y][x];
        }
    }

    // Exclude the DC component [0][0] (index 0) from the mean calculation.
    // DC dominates when included and collapses nearly all images to the same hash.
    // AC components (indices 1–63) carry the structural information.
    let mean = values[1..].iter().sum::<f64>() / 63.0;

    let mut hash = 0u64;
    for (i, &v) in values.iter().enumerate() {
        if v > mean {
            hash |= 1u64 << i;
        }
    }
    hash
}

fn dct1d(input: &[f64; 32]) -> [f64; 32] {
    let mut output = [0f64; 32];
    for (k, out) in output.iter_mut().enumerate() {
        let mut sum = 0f64;
        for (n, &x) in input.iter().enumerate() {
            sum += x
                * (std::f64::consts::PI * k as f64 * (2 * n + 1) as f64 / 64.0).cos();
        }
        *out = sum;
    }
    output
}

fn dct2d(pixels: &[[f64; 32]; 32]) -> [[f64; 32]; 32] {
    // DCT along rows
    let mut row_dct = [[0f64; 32]; 32];
    for y in 0..32 {
        row_dct[y] = dct1d(&pixels[y]);
    }
    // DCT along columns
    let mut result = [[0f64; 32]; 32];
    for x in 0..32 {
        let col: [f64; 32] = std::array::from_fn(|y| row_dct[y][x]);
        let col_dct = dct1d(&col);
        for y in 0..32 {
            result[y][x] = col_dct[y];
        }
    }
    result
}

pub fn hamming_distance(a: u64, b: u64) -> u32 {
    (a ^ b).count_ones()
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{DynamicImage, GrayImage, Luma};
    use rusqlite::Connection;
    use crate::db::schema::init_db;

    // ── Test image helpers ────────────────────────────────────────────────────

    /// Solid single-color image (32×32).
    fn solid_image(value: u8) -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_fn(32, 32, |_, _| Luma([value])))
    }

    /// Horizontal gradient: pixel at column x = x * 8 (0..=248).
    fn gradient_h() -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_fn(32, 32, |x, _| Luma([(x * 8) as u8])))
    }

    /// Inverse of gradient_h.
    fn gradient_h_inv() -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_fn(32, 32, |x, _| {
            Luma([255 - (x * 8) as u8])
        }))
    }

    /// Vertical gradient.
    fn gradient_v() -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_fn(32, 32, |_, y| Luma([(y * 8) as u8])))
    }

    /// Pseudo-random noise image (deterministic).
    /// Has high-frequency DCT content spread across many coefficients.
    fn noise_image() -> DynamicImage {
        DynamicImage::ImageLuma8(GrayImage::from_fn(32, 32, |x, y| {
            Luma([((x.wrapping_mul(37).wrapping_add(y.wrapping_mul(53)).wrapping_add(x.wrapping_mul(y))) % 256) as u8])
        }))
    }

    fn setup_db() -> Connection {
        let conn = Connection::open_in_memory().unwrap();
        init_db(&conn).unwrap();
        conn
    }

    // ── hamming_distance ─────────────────────────────────────────────────────

    #[test]
    fn hamming_identical_is_zero() {
        assert_eq!(hamming_distance(0, 0), 0);
        assert_eq!(hamming_distance(u64::MAX, u64::MAX), 0);
        assert_eq!(hamming_distance(0xDEAD_BEEF_CAFE_F00D, 0xDEAD_BEEF_CAFE_F00D), 0);
    }

    #[test]
    fn hamming_single_bit_is_one() {
        assert_eq!(hamming_distance(0, 1), 1);
        assert_eq!(hamming_distance(0, 1 << 63), 1);
    }

    #[test]
    fn hamming_all_bits_differ_is_64() {
        assert_eq!(hamming_distance(0, u64::MAX), 64);
    }

    #[test]
    fn hamming_is_symmetric() {
        let a = 0x1234_5678_9ABC_DEF0_u64;
        let b = 0xFEDC_BA98_7654_3210_u64;
        assert_eq!(hamming_distance(a, b), hamming_distance(b, a));
    }

    #[test]
    fn hamming_known_values() {
        // 0b0000_0000 vs 0b0000_1111 = 4 bits
        assert_eq!(hamming_distance(0, 0xF), 4);
        // 0b1010 vs 0b0101 = 4 bits
        assert_eq!(hamming_distance(0b1010, 0b0101), 4);
    }

    // ── dct1d ────────────────────────────────────────────────────────────────

    #[test]
    fn dct1d_zero_input_gives_zero_output() {
        let output = dct1d(&[0f64; 32]);
        for &v in &output {
            assert!(v.abs() < 1e-10, "expected 0, got {v}");
        }
    }

    #[test]
    fn dct1d_dc_component_equals_sum() {
        // For k=0: X[0] = Σ x[n] · cos(0) = Σ x[n]
        let input = [2f64; 32];
        let output = dct1d(&input);
        assert!(
            (output[0] - 64.0).abs() < 1e-9,
            "DC should be sum of inputs (32 × 2 = 64), got {}",
            output[0]
        );
    }

    #[test]
    fn dct1d_constant_signal_has_zero_ac() {
        // Constant signal → all AC components should be 0
        let input = [5f64; 32];
        let output = dct1d(&input);
        for (k, v) in output.iter().enumerate().skip(1) {
            assert!(
                v.abs() < 1e-9,
                "AC component k={k} should be ~0 for constant signal, got {v}"
            );
        }
    }

    // ── phash_from_image ────────────────────────────────────────────────────

    #[test]
    fn phash_is_deterministic() {
        let img = gradient_h();
        assert_eq!(phash_from_image(&img), phash_from_image(&img));
    }

    #[test]
    fn phash_same_image_distance_zero() {
        let img = gradient_h();
        let h = phash_from_image(&img);
        assert_eq!(hamming_distance(h, h), 0);
    }

    #[test]
    fn phash_different_orientations_differ() {
        // Horizontal gradient vs vertical gradient: both are linear ramps, just transposed.
        // DCT theory predicts exactly 8 bits differ (AC energy in row-0 vs col-0).
        let h_horiz = phash_from_image(&gradient_h());
        let h_vert = phash_from_image(&gradient_v());
        let d = hamming_distance(h_horiz, h_vert);
        // They must be distinguishable — distance should be within [1, 32].
        assert!(d > 0, "transposed gradients must produce different hashes");
        assert!(d <= 32, "transposed gradients should not be completely unrelated");
    }

    #[test]
    fn phash_smooth_vs_noise_differ_significantly() {
        // A smooth gradient and pseudo-random noise have very different DCT energy
        // distributions and should have a large Hamming distance.
        let h_smooth = phash_from_image(&gradient_h());
        let h_noise = phash_from_image(&noise_image());
        assert!(
            hamming_distance(h_smooth, h_noise) > 16,
            "smooth gradient and noise image should differ significantly, distance = {}",
            hamming_distance(h_smooth, h_noise)
        );
    }

    #[test]
    fn phash_inverse_image_differs_significantly() {
        let h_normal = phash_from_image(&gradient_h());
        let h_inv = phash_from_image(&gradient_h_inv());
        // Inverted image should have large Hamming distance (many bits flipped)
        assert!(
            hamming_distance(h_normal, h_inv) > 16,
            "gradient and its inverse should differ significantly, distance = {}",
            hamming_distance(h_normal, h_inv)
        );
    }

    #[test]
    fn phash_returns_u64() {
        // Smoke test — just verify the function runs without panic
        let _ = phash_from_image(&solid_image(128));
        let _ = phash_from_image(&solid_image(0));
        let _ = phash_from_image(&solid_image(255));
        let _ = phash_from_image(&gradient_h());
    }

    /// 変換してキーフレームの位置が変わっても、同じ場面から計算するので似た動画と判定できる
    #[tokio::test]
    #[ignore = "ffmpeg が必要"]
    async fn real_ffmpeg_phash_survives_reencoding() {
        let dir = std::env::temp_dir().join(format!("css-phash-it-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = |n: &str| dir.join(n).to_string_lossy().into_owned();
        let (a, b) = (path("a.mp4"), path("b.mp4"));
        let run = |args: &[&str]| {
            let ok = std::process::Command::new("ffmpeg").args(["-y", "-v", "error"]).args(args).status().unwrap();
            assert!(ok.success());
        };
        let enc = ["-c:v", "libx264", "-preset", "veryfast", "-sc_threshold", "0"];
        run(&[&["-f", "lavfi", "-i", "mandelbrot=s=640x360:r=30:end_scale=0.0001", "-t", "12"], &enc[..], &["-g", "250", &a]].concat());
        run(&[&["-i", &a], &enc[..], &["-crf", "30", "-g", "97", &b]].concat());
        let ha = phash_from_image(&extract_frame_with_ffmpeg(&a, "ffmpeg", Some(5.0)).await.unwrap());
        let hb = phash_from_image(&extract_frame_with_ffmpeg(&b, "ffmpeg", Some(5.0)).await.unwrap());
        assert!(hamming_distance(ha, hb) <= 4, "distance = {}", hamming_distance(ha, hb));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // ── DB schema ────────────────────────────────────────────────────────────

    #[test]
    fn phash_is_none_until_saved() {
        let conn = setup_db();
        conn.execute("INSERT INTO videos (path) VALUES ('/tmp/test.mp4')", []).unwrap();
        let id = conn.last_insert_rowid();
        assert_eq!(stored_phash(&conn, id).unwrap(), None);
        save_phash(&conn, id, "1").unwrap();
        save_phash(&conn, id, "12345678901234567890").unwrap();
        assert_eq!(stored_phash(&conn, id).unwrap().as_deref(), Some("12345678901234567890"));
    }

    #[test]
    fn save_phash_ignores_deleted_video() {
        let conn = setup_db();
        save_phash(&conn, 999, "1").unwrap();
        let n: i64 = conn.query_row("SELECT COUNT(*) FROM media_phash", [], |r| r.get(0)).unwrap();
        assert_eq!(n, 0);
    }
}

// ---------------------------------------------------------------------------
// Frame extraction via ffmpeg
// ---------------------------------------------------------------------------

/// `seek` ちょうどのフレームを取り出す。取り出せなければ先頭のフレームにする
async fn extract_frame_with_ffmpeg(
    video_path: &str,
    ffmpeg_path: &str,
    seek: Option<f64>,
) -> Result<DynamicImage, String> {
    // Deterministic temp filename based on path
    let name_hash = video_path
        .as_bytes()
        .iter()
        .fold(0u64, |h, &b| h.wrapping_mul(31).wrapping_add(b as u64));
    let tmp = std::env::temp_dir().join(format!("phash_{:016x}.jpg", name_hash));
    let tmp_arg = tmp.to_str().ok_or("invalid tmp path")?;

    let mut extracted = false;
    for ss in seek.into_iter().map(Some).chain([None]) {
        let mut cmd = crate::commands::utils::background_command(ffmpeg_path);
        cmd.arg("-y");
        if let Some(ss) = ss {
            cmd.args(["-ss", &ss.to_string()]);
        }
        let status = cmd
            .args(["-i", video_path, "-frames:v", "1", "-vf", "scale=320:-2", "-q:v", "2", tmp_arg])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .await
            .map_err(|e| e.to_string())?;
        if status.success() && tmp.metadata().is_ok_and(|m| m.len() > 0) {
            extracted = true;
            break;
        }
    }
    if !extracted {
        let _ = tokio::fs::remove_file(&tmp).await;
        return Err("ffmpeg frame extraction failed".to_string());
    }

    let result = tokio::task::spawn_blocking({
        let path = tmp.clone();
        move || image::open(&path).map_err(|e| e.to_string())
    })
    .await
    .map_err(|e| e.to_string());

    // Always clean up the temp file, regardless of success or failure
    let _ = tokio::fs::remove_file(&tmp).await;

    result?
}

// ---------------------------------------------------------------------------
// Tauri Commands
// ---------------------------------------------------------------------------

#[derive(Debug, Serialize, Deserialize)]
pub struct VideoForPhash {
    pub id: i64,
    pub path: String,
    pub thumbnail: Option<String>,
}

#[derive(Debug, Serialize, Deserialize, Clone)]
pub struct SimilarVideo {
    pub id: i64,
    pub path: String,
    pub title: Option<String>,
    pub thumbnail: Option<String>,
    pub duration: Option<f64>,
    pub phash: String,
}

/// 保存してある pHash (まだ計算していなければ None)
fn stored_phash(conn: &rusqlite::Connection, video_id: i64) -> rusqlite::Result<Option<String>> {
    use rusqlite::OptionalExtension;
    conn.query_row("SELECT phash FROM media_phash WHERE video_id = ?1", [video_id], |r| r.get(0))
        .optional()
}

/// pHash を保存する。計算の間に動画が消えていたら何もしない
fn save_phash(conn: &rusqlite::Connection, video_id: i64, phash: &str) -> rusqlite::Result<()> {
    conn.execute(
        "INSERT INTO media_phash (video_id, phash)
         SELECT id, ?2 FROM videos WHERE id = ?1
         ON CONFLICT(video_id) DO UPDATE SET phash = excluded.phash",
        rusqlite::params![video_id, phash],
    )?;
    Ok(())
}

/// Returns files (video or image) that have no pHash stored yet.
#[tauri::command]
pub async fn db_get_videos_without_phash(
    db_state: tauri::State<'_, DbState>,
) -> Result<Vec<VideoForPhash>, String> {
    let conn = db_state.conn_read()?;
    let mut stmt = conn
        .prepare(
            "SELECT id, path, thumbnail FROM videos v \
             WHERE media_type IN ('video', 'image') \
               AND NOT EXISTS (SELECT 1 FROM media_phash p WHERE p.video_id = v.id)",
        )
        .map_err(|e| e.to_string())?;

    let rows = stmt
        .query_map([], |row| {
            Ok(VideoForPhash {
                id: row.get(0)?,
                path: row.get(1)?,
                thumbnail: row.get(2)?,
            })
        })
        .map_err(|e| e.to_string())?;

    rows.collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())
}

/// 画像ファイルを読む。無い・読めないときは None
async fn open_image(path: &str) -> Option<DynamicImage> {
    let path = std::path::PathBuf::from(path);
    tokio::task::spawn_blocking(move || image::open(&path).ok()).await.ok().flatten()
}

/// 1 本の pHash を計算して保存する。
///
/// 動画はサムネイルを使わず、決まった位置のフレームを取り出して計算する。サムネイルはキーフレームから
/// 作るので、同じ内容でも変換してキーフレームの位置が変わると別の場面になり、似た動画として見つからない。
/// 画像はサムネイル (無ければ元の画像) から計算する
#[tauri::command]
pub async fn db_compute_video_phash(
    db_state: tauri::State<'_, DbState>,
    app_settings: tauri::State<'_, SharedAppSettings>,
    video_id: i64,
    video_path: String,
    thumbnail_path: Option<String>,
) -> Result<String, String> {
    if !std::path::Path::new(&video_path).exists() {
        return Err("File not found".to_string());
    }

    let (media_type, duration): (String, Option<f64>) = db_state
        .conn_read()?
        .query_row("SELECT media_type, duration FROM videos WHERE id = ?1", [video_id], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?;
    let ffmpeg_path = app_settings.lock().map_err(|e| e.to_string())?.ffmpeg_path.clone();
    let seek = representative_seek(duration);
    let thumbnail = thumbnail_path.filter(|t| !t.is_empty());

    let img = if media_type == "video" {
        match (extract_frame_with_ffmpeg(&video_path, &ffmpeg_path, seek).await, &thumbnail) {
            (Ok(img), _) => img,
            (Err(e), Some(t)) => open_image(t).await.ok_or(e)?,
            (Err(e), None) => return Err(e),
        }
    } else {
        let from_thumbnail = match &thumbnail {
            Some(t) => open_image(t).await,
            None => None,
        };
        match from_thumbnail {
            Some(img) => img,
            None => match open_image(&video_path).await {
                Some(img) => img,
                None => extract_frame_with_ffmpeg(&video_path, &ffmpeg_path, seek).await?,
            },
        }
    };

    let hash = tokio::task::spawn_blocking(move || phash_from_image(&img))
        .await
        .map_err(|e| e.to_string())?;

    let hash_str = hash.to_string();

    {
        let conn = db_state.conn()?;
        save_phash(&conn, video_id, &hash_str).map_err(|e| e.to_string())?;
    }

    Ok(hash_str)
}

/// Returns the stored pHash string for a video, or null if not yet computed.
#[tauri::command]
pub async fn db_get_video_stored_phash(
    db_state: tauri::State<'_, DbState>,
    video_id: i64,
) -> Result<Option<String>, String> {
    let conn = db_state.conn_read()?;
    stored_phash(&conn, video_id).map_err(|e| e.to_string())
}

/// Find videos visually similar to a specific video (by its id).
/// Returns other videos whose pHash is within `threshold` Hamming distance,
/// sorted by ascending distance (most similar first).
#[tauri::command]
pub async fn db_find_similar_to_video(
    db_state: tauri::State<'_, DbState>,
    video_id: i64,
    threshold: u32,
) -> Result<Vec<SimilarVideo>, String> {
    let conn = db_state.conn_read()?;

    // Fetch the pHash of the target video.
    let Some(target_phash) = stored_phash(&conn, video_id).map_err(|e| e.to_string())? else {
        return Ok(vec![]);
    };
    let target_hash: u64 = target_phash.parse().unwrap_or(0);

    // Fetch all other videos that have a pHash.
    let mut stmt = conn
        .prepare(
            "SELECT v.id, v.path, v.title, v.thumbnail, v.duration, p.phash \
             FROM videos v JOIN media_phash p ON p.video_id = v.id \
             WHERE v.id != ?1",
        )
        .map_err(|e| e.to_string())?;

    let mut rows: Vec<(SimilarVideo, u32)> = stmt
        .query_map(rusqlite::params![video_id], |row| {
            Ok(SimilarVideo {
                id: row.get(0)?,
                path: row.get(1)?,
                title: row.get(2)?,
                thumbnail: row.get(3)?,
                duration: row.get(4)?,
                phash: row.get(5)?,
            })
        })
        .map_err(|e| e.to_string())?
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?
        .into_iter()
        .filter_map(|v| {
            let h: u64 = v.phash.parse().unwrap_or(u64::MAX);
            let dist = hamming_distance(target_hash, h);
            if dist <= threshold { Some((v, dist)) } else { None }
        })
        .collect();

    // Sort most-similar first.
    rows.sort_by_key(|(_, d)| *d);

    Ok(rows.into_iter().map(|(v, _)| v).collect())
}
