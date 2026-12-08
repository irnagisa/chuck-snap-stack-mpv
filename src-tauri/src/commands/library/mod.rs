//! ライブラリのファイルそのものを扱うコマンド。テーマごとにファイルを分ける:
//! - `scan`: フォルダのスキャン
//! - `thumbnails`: 画像を作る (サムネイル・波形・フレームの書き出し)
//! - `probe`: ファイルの情報を読む (サイズ・音声の有無・映像の大きさ)
//! - `files`: ファイルの削除・ゴミ箱・移動・コピー・名前の変更
//! - `subtitles`: チャプターと字幕
//! - `migrate`: 監視フォルダ直下のファイルを Inbox サブフォルダへ移す (同期モード)

pub mod files;
pub mod migrate;
pub mod probe;
pub mod scan;
pub mod subtitles;
pub mod thumbnails;

// ほかのモジュールから `library::…` で使う名前
pub use self::scan::{scan_dir_core, ScanResult};
