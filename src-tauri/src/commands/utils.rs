use std::path::{Component, Path, PathBuf};
use unicode_normalization::UnicodeNormalization;

/// ライブラリに取り込むメディアの拡張子 (小文字)。スキャン・監視・パスの検証はすべてここを見る
pub const VIDEO_EXTENSIONS: &[&str] = &["mp4", "mkv", "webm", "avi", "mov", "m4v", "flv", "wmv", "mpg", "mpeg", "media"];
pub const AUDIO_EXTENSIONS: &[&str] = &["mp3", "flac", "aac", "wav", "ogg", "opus", "m4a", "wma"];
pub const IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tiff", "heic", "avif"];
const TEXT_EXTENSIONS: &[&str] = &["json", "txt", "csv", "tsv", "md", "xml", "yaml", "yml", "toml", "nfo", "srt", "vtt"];

/// 拡張子 (大文字小文字は問わない) から `videos.media_type` を決める。対応していない拡張子は None
pub fn media_type_for_ext(ext: &str) -> Option<&'static str> {
    let ext = ext.to_lowercase();
    let ext = ext.as_str();
    if VIDEO_EXTENSIONS.contains(&ext) {
        Some("video")
    } else if AUDIO_EXTENSIONS.contains(&ext) {
        Some("audio")
    } else if IMAGE_EXTENSIONS.contains(&ext) {
        Some("image")
    } else {
        None
    }
}

/// パスの拡張子から `videos.media_type` を決める。拡張子が無い・対応していないときは None
pub fn media_type_for_file(path: &Path) -> Option<&'static str> {
    path.extension().and_then(|e| e.to_str()).and_then(media_type_for_ext)
}

/// パス文字列から `videos.media_type` を決める。対応していない拡張子は `video` とみなす (DB に入れるとき用)
pub(crate) fn media_type_for_path(path: &str) -> &'static str {
    media_type_for_file(Path::new(path)).unwrap_or("video")
}

/// 名前が `.` で始まる (隠しファイル・隠しフォルダ)。外付けドライブのゴミ箱 `.Trashes`・`.Spotlight-V100`・
/// exFAT などで付く AppleDouble (`._名前`)・変換の退避フォルダ `.ChuckSnapStackTrash` など
pub(crate) fn is_hidden_name(name: &std::ffi::OsStr) -> bool {
    name.to_string_lossy().starts_with('.')
}

/// `root` の下で、途中のフォルダかそれ自身が隠しのもの。監視・スキャンでは取り込まない
/// (監視フォルダがドライブのいちばん上だと、ゴミ箱へ入れたファイルもその中に移ってくるため)。
/// `root` の下に無ければ false (`root` 自身のパスに隠しフォルダが含まれていても構わない)
pub(crate) fn is_hidden_below(root: &Path, path: &Path) -> bool {
    path.strip_prefix(root)
        .is_ok_and(|rel| rel.components().any(|c| matches!(c, Component::Normal(n) if is_hidden_name(n))))
}

/// パス文字列を Unicode 正規化形式 NFC に統一する。
///
/// macOS (APFS/HFS+) はファイル名に含まれる合成可能な文字 (濁点付き仮名など) を
/// NFD 分解形でファイルシステムから返す。DB の `videos.path` / `watch_dirs.path`
/// はバイト単位の文字列比較 (`=` / `LIKE` / `IN`) で突合されるため、書き込み・
/// 比較の全経路で正規化形式を統一しないと同一ファイルが別レコード扱いになったり
/// 既存レコードと一致せずスキャン・ウォッチャー更新が失敗したりする。
pub fn normalize_path_str(s: &str) -> String {
    s.nfc().collect()
}

/// 整理画面の確認など、急がない処理で ffmpeg / ffprobe を起動するときのコマンド。
/// macOS では `taskpolicy -c utility` を通して CPU と読み書きの優先度を下げ、
/// 再生や他のアプリの操作を先に回す (taskpolicy は exec で置き換わるので、pid は ffmpeg 自身になる)
pub fn background_command(program: &str) -> tokio::process::Command {
    tokio::process::Command::from(background_std_command(program))
}

/// `background_command` の同期版 (std::process::Command)。変換のように結果を急がない
/// 長い処理で使う。優先度を下げても空いている CPU は使い切るので、他に何もしていなければ速さはほぼ変わらない
pub fn background_std_command(program: &str) -> std::process::Command {
    #[cfg(target_os = "macos")]
    {
        const TASKPOLICY: &str = "/usr/sbin/taskpolicy";
        if Path::new(TASKPOLICY).exists() {
            let mut cmd = std::process::Command::new(TASKPOLICY);
            cmd.args(["-c", "utility", program]);
            return cmd;
        }
    }
    std::process::Command::new(program)
}

/// 絶対パスであり `..` コンポーネントや制御文字を含まないことを検証する。
pub fn validate_path(path: &str) -> Result<PathBuf, String> {
    // null バイト・改行文字はパスインジェクションに使われる可能性がある
    if path.contains('\0') || path.contains('\n') || path.contains('\r') {
        return Err(format!("パスに無効な制御文字が含まれています: {path}"));
    }
    let p = Path::new(path);
    if !p.is_absolute() {
        return Err(format!("絶対パスを指定してください: {path}"));
    }
    for component in p.components() {
        if component == Component::ParentDir {
            return Err(format!("パストラバーサルは許可されていません: {path}"));
        }
    }
    Ok(p.to_path_buf())
}

/// 動画ファイルのパスを検証する (絶対パス + `..` なし + 動画拡張子)。
pub fn validate_video_path(path: &str) -> Result<PathBuf, String> {
    let p = validate_path(path)?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !VIDEO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("動画ファイルのみ操作できます: {path}"));
    }
    Ok(p)
}

/// メディアファイルのパスを検証する (絶対パス + `..` なし + 動画/音声/画像拡張子)。
pub fn validate_media_path(path: &str) -> Result<PathBuf, String> {
    let p = validate_path(path)?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !VIDEO_EXTENSIONS.contains(&ext.as_str())
        && !AUDIO_EXTENSIONS.contains(&ext.as_str())
        && !IMAGE_EXTENSIONS.contains(&ext.as_str())
    {
        return Err(format!("対応メディアファイルのみ操作できます: {path}"));
    }
    Ok(p)
}

/// テキスト系ファイルのパスを検証する (絶対パス + `..` なし + テキスト拡張子)。
/// 任意ファイルの読み書きを防ぐため、許可する拡張子を明示的に限定する。
pub fn validate_text_path(path: &str) -> Result<PathBuf, String> {
    let p = validate_path(path)?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !TEXT_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!(
            "テキストファイル (.json, .txt, .csv 等) のみ操作できます: {path}"
        ));
    }
    Ok(p)
}

/// 画像出力パスを検証する (絶対パス + `..` なし + 画像拡張子)。
pub fn validate_image_output_path(path: &str) -> Result<PathBuf, String> {
    let p = validate_path(path)?;
    let ext = p
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_lowercase())
        .unwrap_or_default();
    if !IMAGE_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("画像ファイルパス (.jpg/.png 等) を指定してください: {path}"));
    }
    Ok(p)
}

/// 指定パスに同名ファイルが存在する場合、連番サフィックス (_2, _3, ...) を付与した
/// 一意なパスを返す。存在しない場合は元のパスをそのまま返す。
///
/// # 例
/// - `foo.mp4` が存在しない → `foo.mp4`
/// - `foo.mp4` が存在する → `foo_2.mp4`
/// - `foo.mp4`, `foo_2.mp4` が存在する → `foo_3.mp4`
pub fn resolve_unique_path(path: &Path) -> PathBuf {
    if !path.exists() {
        return path.to_path_buf();
    }
    let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut i = 2u32;
    loop {
        let candidate = dir.join(format!("{stem}_{i}{ext}"));
        if !candidate.exists() {
            return candidate;
        }
        i += 1;
        if i > 1000 {
            // 1000 件を超えても空きが見つからない場合はタイムスタンプで一意化する
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_millis())
                .unwrap_or(0);
            return dir.join(format!("{stem}_{ts}{ext}"));
        }
    }
}

/// ダウンロード URL を検証する (スキーム検証 + プライベート IP ブロック + 危険ポートブロック)。
pub fn validate_download_url(url: &str) -> Result<(), String> {
    if !url.starts_with("https://") && !url.starts_with("http://") {
        return Err("URL は https:// または http:// で始まる必要があります".to_string());
    }

    let without_scheme = url
        .strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
        .unwrap_or("");

    // ユーザー情報 (user:password@host) を拒否
    let authority = without_scheme.split('/').next().unwrap_or("");
    if authority.contains('@') {
        return Err("URL にユーザー情報を含めることはできません".to_string());
    }

    let host_port = authority;
    // IPv6 アドレス [::1] はポートを含む場合 [::1]:8080 の形式
    let (host, port_str) = if host_port.starts_with('[') {
        let host_part = host_port
            .split(']')
            .next()
            .unwrap_or("")
            .trim_start_matches('[');
        let port_part = host_port
            .split(']')
            .nth(1)
            .unwrap_or("")
            .trim_start_matches(':');
        (host_part.to_lowercase(), port_part.to_string())
    } else {
        let mut parts = host_port.splitn(2, ':');
        let h = parts.next().unwrap_or("").to_lowercase();
        let p = parts.next().unwrap_or("").to_string();
        (h, p)
    };

    // ポート番号を検証: 指定されている場合は許可リストに含まれるもののみ許可
    if !port_str.is_empty() {
        let port: u16 = port_str
            .parse()
            .map_err(|_| format!("不正なポート番号: {port_str}"))?;
        const ALLOWED_PORTS: &[u16] = &[80, 443, 8080, 8443];
        if !ALLOWED_PORTS.contains(&port) {
            return Err(format!(
                "ポート {port} は許可されていません。使用可能なポート: 80, 443, 8080, 8443"
            ));
        }
    }

    // ローカルホスト・ループバックをブロック
    const BLOCKED_HOSTS: &[&str] = &["localhost", "127.0.0.1", "0.0.0.0", "::1"];
    if BLOCKED_HOSTS.iter().any(|&h| host == h) {
        return Err("ローカルホストへのアクセスは許可されていません".to_string());
    }

    // mDNS (.local) ホスト名をブロック
    // .local ホスト名は mDNS 経由でプライベート IP に解決される可能性があり SSRF の原因となる
    if host.ends_with(".local") || host == "local" {
        return Err("mDNS (.local) ホストへのアクセスは許可されていません".to_string());
    }

    // プライベート IPv4 範囲をブロック (SSRF 対策)
    if let Ok(ip) = host.parse::<std::net::Ipv4Addr>() {
        let [a, b, ..] = ip.octets();
        if a == 10
            || a == 127
            || (a == 169 && b == 254)
            || (a == 172 && (16..=31).contains(&b))
            || (a == 192 && b == 168)
        {
            return Err(
                "プライベートネットワークへのアクセスは許可されていません".to_string(),
            );
        }
    }

    // プライベート IPv6 範囲をブロック (SSRF 対策)
    // ::1 (loopback), fc00::/7 (ULA), fe80::/10 (link-local), ff00::/8 (multicast), :: (unspecified)
    if let Ok(ip) = host.parse::<std::net::Ipv6Addr>() {
        let seg0 = ip.segments()[0];
        let is_ula = (seg0 & 0xfe00) == 0xfc00;        // fc00::/7
        let is_link_local = (seg0 & 0xffc0) == 0xfe80; // fe80::/10
        let is_multicast = (seg0 & 0xff00) == 0xff00;   // ff00::/8
        if ip.is_loopback() || ip.is_unspecified() || is_ula || is_link_local || is_multicast {
            return Err(
                "プライベートネットワークへのアクセスは許可されていません".to_string(),
            );
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // --- media_type_for_ext / media_type_for_file ---

    #[test]
    fn media_type_for_ext_covers_video_audio_image() {
        assert_eq!(media_type_for_ext("mp4"), Some("video"));
        assert_eq!(media_type_for_ext("MKV"), Some("video"));
        assert_eq!(media_type_for_ext("flac"), Some("audio"));
        assert_eq!(media_type_for_ext("JPG"), Some("image"));
        assert_eq!(media_type_for_ext("txt"), None);
    }

    #[test]
    fn media_type_for_file_uses_extension() {
        assert_eq!(media_type_for_file(Path::new("/a/b/song.m4a")), Some("audio"));
        assert_eq!(media_type_for_file(Path::new("/a/b/pic.HEIC")), Some("image"));
        assert_eq!(media_type_for_file(Path::new("/a/b/clip.webm")), Some("video"));
        assert_eq!(media_type_for_file(Path::new("/a/b/partial.mp4.part")), None);
        assert_eq!(media_type_for_file(Path::new("/a/b/noext")), None);
    }

    // --- normalize_path_str ---

    #[test]
    fn normalize_path_str_composes_nfd_kana_to_nfc() {
        // "が" (NFC, U+304C) vs "か" + 濁点結合文字 (NFD, U+304B U+3099)
        let nfc = "\u{304C}";
        let nfd = "\u{304B}\u{3099}";
        assert_ne!(nfc, nfd, "テストの前提: NFC と NFD はバイト列として異なる");
        assert_eq!(normalize_path_str(nfd), nfc);
    }

    #[test]
    fn normalize_path_str_is_idempotent_on_already_nfc_input() {
        let nfc = "\u{304C}";
        assert_eq!(normalize_path_str(nfc), nfc);
    }

    #[test]
    fn normalize_path_str_leaves_ascii_path_unchanged() {
        assert_eq!(normalize_path_str("/tmp/video.mp4"), "/tmp/video.mp4");
    }

    #[test]
    fn normalize_path_str_normalizes_full_path_with_nfd_component() {
        let path_with_nfd = "/Users/foo/\u{304B}\u{3099}\u{3044}\u{305F}\u{3099}\u{306F}.mp4";
        let expected = "/Users/foo/\u{304C}\u{3044}\u{3060}\u{306F}.mp4";
        assert_eq!(normalize_path_str(path_with_nfd), expected);
    }

    // --- validate_path ---

    #[test]
    fn validate_path_ok_absolute() {
        assert!(validate_path("/tmp/foo.mp4").is_ok());
    }

    #[test]
    fn validate_path_err_relative() {
        assert!(validate_path("foo/bar.mp4").is_err());
    }

    #[test]
    fn validate_path_err_traversal() {
        assert!(validate_path("/tmp/../etc/passwd").is_err());
    }

    #[test]
    fn validate_path_err_null_byte() {
        assert!(validate_path("/tmp/foo\0bar").is_err());
    }

    #[test]
    fn validate_path_err_newline() {
        assert!(validate_path("/tmp/foo\nbar").is_err());
    }

    // --- validate_video_path ---

    #[test]
    fn validate_video_path_ok_mp4() {
        assert!(validate_video_path("/tmp/video.mp4").is_ok());
    }

    #[test]
    fn validate_video_path_ok_mkv() {
        assert!(validate_video_path("/tmp/video.mkv").is_ok());
    }

    #[test]
    fn validate_video_path_ok_webm() {
        assert!(validate_video_path("/tmp/video.webm").is_ok());
    }

    #[test]
    fn validate_video_path_err_txt() {
        assert!(validate_video_path("/tmp/file.txt").is_err());
    }

    #[test]
    fn validate_video_path_err_jpg() {
        assert!(validate_video_path("/tmp/photo.jpg").is_err());
    }

    #[test]
    fn validate_video_path_err_no_extension() {
        assert!(validate_video_path("/tmp/noext").is_err());
    }

    // --- validate_media_path ---

    #[test]
    fn validate_media_path_ok_video() {
        assert!(validate_media_path("/tmp/video.mp4").is_ok());
    }

    #[test]
    fn validate_media_path_ok_audio() {
        assert!(validate_media_path("/tmp/music.mp3").is_ok());
    }

    #[test]
    fn validate_media_path_ok_image() {
        assert!(validate_media_path("/tmp/photo.jpg").is_ok());
    }

    #[test]
    fn validate_media_path_err_txt() {
        assert!(validate_media_path("/tmp/file.txt").is_err());
    }

    // --- validate_text_path ---

    #[test]
    fn validate_text_path_ok_json() {
        assert!(validate_text_path("/tmp/data.json").is_ok());
    }

    #[test]
    fn validate_text_path_ok_txt() {
        assert!(validate_text_path("/tmp/notes.txt").is_ok());
    }

    #[test]
    fn validate_text_path_ok_csv() {
        assert!(validate_text_path("/tmp/data.csv").is_ok());
    }

    #[test]
    fn validate_text_path_err_mp4() {
        assert!(validate_text_path("/tmp/video.mp4").is_err());
    }

    // --- validate_image_output_path ---

    #[test]
    fn validate_image_output_path_ok_jpg() {
        assert!(validate_image_output_path("/tmp/out.jpg").is_ok());
    }

    #[test]
    fn validate_image_output_path_ok_png() {
        assert!(validate_image_output_path("/tmp/out.png").is_ok());
    }

    #[test]
    fn validate_image_output_path_ok_webp() {
        assert!(validate_image_output_path("/tmp/out.webp").is_ok());
    }

    #[test]
    fn validate_image_output_path_err_mp4() {
        assert!(validate_image_output_path("/tmp/video.mp4").is_err());
    }

    #[test]
    fn validate_image_output_path_err_txt() {
        assert!(validate_image_output_path("/tmp/notes.txt").is_err());
    }

    // --- validate_download_url ---

    #[test]
    fn validate_download_url_ok_https() {
        assert!(validate_download_url("https://example.com/file.mp4").is_ok());
    }

    #[test]
    fn validate_download_url_ok_http() {
        assert!(validate_download_url("http://example.com/file.mp4").is_ok());
    }

    #[test]
    fn validate_download_url_ok_port_443() {
        assert!(validate_download_url("https://example.com:443/file.mp4").is_ok());
    }

    #[test]
    fn validate_download_url_ok_port_8080() {
        assert!(validate_download_url("http://example.com:8080/file.mp4").is_ok());
    }

    #[test]
    fn validate_download_url_err_ftp() {
        assert!(validate_download_url("ftp://example.com/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_localhost() {
        assert!(validate_download_url("http://localhost/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_loopback_ipv4() {
        assert!(validate_download_url("http://127.0.0.1/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_unspecified_ipv4() {
        assert!(validate_download_url("http://0.0.0.0/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_private_10x() {
        assert!(validate_download_url("http://10.1.2.3/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_private_172_16x() {
        assert!(validate_download_url("http://172.16.0.1/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_private_192_168() {
        assert!(validate_download_url("http://192.168.1.1/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_link_local_169_254() {
        assert!(validate_download_url("http://169.254.169.254/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_ipv6_loopback() {
        assert!(validate_download_url("http://[::1]/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_ipv6_ula() {
        assert!(validate_download_url("http://[fc00::1]/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_ipv6_link_local() {
        assert!(validate_download_url("http://[fe80::1]/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_ipv6_multicast() {
        assert!(validate_download_url("http://[ff00::1]/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_user_info() {
        assert!(validate_download_url("http://user:pass@example.com/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_mdns_local() {
        assert!(validate_download_url("http://myhost.local/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_disallowed_port() {
        assert!(validate_download_url("http://example.com:8888/file.mp4").is_err());
    }

    #[test]
    fn validate_download_url_err_invalid_port_str() {
        assert!(validate_download_url("http://example.com:abc/file.mp4").is_err());
    }
}
