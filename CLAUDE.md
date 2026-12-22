# Chuck Snap Stack

Tauri v2 製のメディア管理・ビューワーデスクトップアプリ。

## Tech Stack

| レイヤー | 技術 |
|---|---|
| デスクトップフレームワーク | Tauri v2 |
| フロントエンド | React 19 + TypeScript + Vite |
| UI プリミティブ | Radix UI (`radix-ui` 統合パッケージ) |
| スタイリング | Native CSS (CSS Modules + カスケードレイヤー + デザイントークン) |
| アイコン | Lucide React |
| アニメーション | Motion (`motion/react`) |
| 状態管理 | Zustand |
| バックエンド | Rust (Tauri コマンド) |
| メディア再生 | mpv (IPC ソケット経由サブプロセス) |
| DB | SQLite (rusqlite bundled) |

## アーキテクチャ

### mpv 統合 (IPC ソケット方式)

mpv をサブプロセスとして起動し、Unix ソケット (macOS/Linux) または名前付きパイプ (Windows) 経由で JSON IPC コマンドを送信する。

```
Frontend (React) → invoke() → Tauri Command (Rust) → mpv IPC Socket → mpv process
```

**mpv 起動コマンド例:**
```
mpv --idle --no-terminal --input-ipc-server=/tmp/mpv-socket <file>
```

**IPC コマンド形式:**
```json
{ "command": ["loadfile", "/path/to/video.mp4"] }
{ "command": ["get_property", "playback-time"] }
{ "command": ["set_property", "pause", true] }
```

### ディレクトリ構成

```
chuck-snap-stack/
├── CLAUDE.md
├── e2e/                        # E2E テスト (WebdriverIO + tauri-plugin-wdio-webdriver)
│   ├── specs/
│   └── wdio.conf.ts
├── src/                        # React フロントエンド
│   ├── components/
│   │   ├── Home/               # ダッシュボード (HomeView, 新着の件数・各サマリーカード)
│   │   ├── Library/            # メディアライブラリ UI (32 ファイル)
│   │   ├── Player/             # プレイヤー UI (mpv ウィンドウのラッパー)
│   │   ├── Settings/           # 設定パネル
│   │   └── common/             # 共通 UI コンポーネント
│   ├── hooks/                  # カスタムフック
│   ├── store/                  # Zustand ストア (12 ファイル)
│   ├── types/                  # TypeScript 型定義
│   ├── utils/                  # ユーティリティ関数
│   ├── lib/                    # メディアアイコン等
│   ├── i18n/                   # 国際化 (i18next)
│   └── App.tsx
├── src-tauri/                  # Rust/Tauri バックエンド
│   ├── src/
│   │   ├── commands/           # Tauri コマンド (149 個)
│   │   │   ├── library/        # ライブラリのファイルそのもの (scan / thumbnails: 画像を作る / probe: 情報を読む / files: 削除・移動 / subtitles / migrate)
│   │   │   ├── mpv.rs          # mpv プロセス管理・IPC
│   │   │   ├── db_videos/      # 動画 1 件ずつの DB 操作。mod.rs は `Video` と読み方だけ。使う場面ごとに filter / list / home / edit / add_remove / relocate / inherit / file_sizes / watch_dirs / thumbnails
│   │   │   ├── db_videos_scan.rs # ディレクトリスキャン・インポート・監視の反映 (その結果の型もここ)
│   │   │   ├── db_tags.rs      # タグ・カテゴリ DB
│   │   │   ├── db_playlists.rs # プレイリスト DB
│   │   │   ├── db_groups.rs    # グループ (シリーズ・別パターン) とファイル名からのまとめる候補
│   │   │   ├── db_settings.rs  # 設定 DB
│   │   │   ├── db_stats.rs     # ライブラリ統計
│   │   │   ├── storage.rs      # 容量の内訳・整理候補・サムネイルの掃除・ゴミ箱と退避フォルダ
│   │   │   ├── storage_duplicates.rs # 整理画面の重複検出 (中身の一致 + pHash)。抜き出しのハッシュは DB に取っておく。APFS のクローンは空く容量から除く
│   │   │   ├── storage_leftovers.rs # 途中で止まったダウンロード・変換の残りファイル
│   │   │   ├── file_identity.rs # ファイルの同一性 (デバイス番号と inode) の記録。名前の入れ替え・連番のずらし・閉じている間の移動を追う
│   │   │   ├── fs_clone.rs     # APFS のクローン情報 (共有していない容量・clone id、macOS の getattrlist)
│   │   │   ├── db_export.rs    # バックアップ・エクスポート
│   │   │   ├── download.rs     # HTTP ダウンロード
│   │   │   ├── transcode.rs    # ffmpeg 変換 (AV1 / HEVC / 音声だけ / トラック整理・切り詰め)
│   │   │   ├── transcode_playback.rs # 再生中に変換の ffmpeg を止める・間引く (SIGSTOP / SIGCONT、設定 transcode_during_playback)
│   │   │   ├── webp_thumb.rs   # サムネイルの WebP 書き出し (libwebp なしの ffmpeg は PNG 経由)
│   │   │   ├── ytdlp.rs        # yt-dlp 連携
│   │   │   ├── watcher.rs      # ファイルシステム監視
│   │   │   ├── window.rs       # ミニプレイヤーウィンドウ
│   │   │   ├── phash.rs        # 知覚的ハッシュ・重複検出
│   │   │   ├── media_probe.rs  # 映像の情報 (コーデック・解像度・fps) を ffprobe で調べて media_probe に保存。AV1 にしたときに減る割合の見積もり
│   │   │   ├── loudness.rs     # 動画ごとの音量の差をならす (ebur128 で測って media_loudness に保存、再生時に mpv の af で上げ下げ)・手での補正
│   │   │   ├── silent_audio.rs # 無音の音声トラックの検出 (volumedetect。既定は数十か所を読む簡易判定、thorough で全体を読む)
│   │   │   ├── link.rs         # URL メタデータ取得・リンクアセット DB
│   │   │   ├── system.rs       # ドライブ (ボリューム) ごとの容量。ホームのストレージ・整理画面のドライブ別
│   │   │   ├── settings.rs     # アプリ設定・パス検出
│   │   │   ├── utils.rs        # 検証ユーティリティ
│   │   │   └── mod.rs
│   │   ├── db/                 # SQLite スキーマ・クエリ
│   │   │   ├── mod.rs
│   │   │   ├── schema.rs       # 今の版のテーブル・インデックス (user_version で版を持つ)
│   │   │   ├── sql.rs          # SQL を組み立てる共通の部品 (LIKE のエスケープ `escape_like` / `escape_like_dir`)
│   │   │   └── migrations.rs   # 古い版の DB を今のスキーマに書き換える
│   │   ├── lib.rs              # Tauri ビルダー・状態管理・invoke_handler
│   │   └── main.rs             # エントリーポイント
│   ├── Cargo.toml
│   └── tauri.conf.json
└── .claude/commands/           # Claude Code カスタムスキル
```

### SQLite スキーマ

```sql
-- メディアファイル情報 (動画・音声・画像・リンク)。ファイルそのものとユーザーが付けた情報だけを持つ
CREATE TABLE videos (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  path           TEXT NOT NULL UNIQUE,
  title          TEXT,
  duration       REAL,
  thumbnail      TEXT,
  watched_at     TEXT,
  progress       REAL NOT NULL DEFAULT 0,          -- 再生位置 (秒)
  rating         INTEGER NOT NULL DEFAULT 0,
  created_at     TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
  category_id    INTEGER REFERENCES categories(id) ON DELETE SET NULL,
  has_audio      INTEGER,
  watch_count    INTEGER NOT NULL DEFAULT 0,
  media_type     TEXT NOT NULL DEFAULT 'video',    -- 'video' | 'audio' | 'image' | 'link' (CHECK)
  source_url     TEXT,
  status         TEXT NOT NULL DEFAULT 'inbox',    -- 'inbox' (新着) | 'active' | 'missing' (CHECK)
  source_type    TEXT,                             -- 'import' | 'download' | 'dragdrop' | 'watcher' | 'link'
  last_viewed_at TEXT,                             -- 最終視聴日時
  file_size      INTEGER,                          -- ファイルサイズ (bytes, ソート用キャッシュ)
  group_id       INTEGER REFERENCES media_groups(id) ON DELETE SET NULL,
  group_position INTEGER,                          -- グループ内の並び順
  volume_offset  REAL NOT NULL DEFAULT 0           -- 再生するときの音量の補正 (dB、手で付けたもの)
);

-- ↓ 計算し直せる解析結果のキャッシュ (video_id が主キー・ON DELETE CASCADE。行が無い = まだ調べていない)

-- 知覚的ハッシュ (重複検出用。u64 の 10 進文字列)
CREATE TABLE media_phash (video_id INTEGER PRIMARY KEY, phash TEXT NOT NULL);

-- 無音の音声トラック
CREATE TABLE media_silent_audio (
  video_id INTEGER PRIMARY KEY,
  silence  TEXT NOT NULL,           -- 'none' | 'partial' | 'all'
  streams  TEXT,                    -- 無音のトラックの番号 (ffprobe の index、カンマ区切り)
  bytes    INTEGER,                 -- 無音のトラックの容量の見込み (外すと空く)
  sampled  INTEGER NOT NULL DEFAULT 0  -- 1 = 数か所を読んだだけの簡易判定 (外す前に全体を読んで確かめる)
);

-- 重複の比較用の抜き出しのハッシュ
CREATE TABLE media_content_digest (
  video_id   INTEGER PRIMARY KEY,
  digest_key TEXT NOT NULL,         -- 計算したときの「サイズ:更新日時(ns)」。変わったら計算し直す
  digest     TEXT NOT NULL          -- hex
);

-- 測った音量。再生するときに動画どうしの音量の差をならす
CREATE TABLE media_loudness (
  video_id     INTEGER PRIMARY KEY,
  loudness_key TEXT NOT NULL,       -- 測ったときの「サイズ:更新日時(ns)」。サイズが videos.file_size と違えば測り直す
  lufs         REAL,                -- 統合ラウドネス。NULL = 音がない
  peak_db      REAL,                -- 最大の標本値 (dBFS)
  sampled      INTEGER NOT NULL DEFAULT 0,  -- 1 = 何か所かを読んだだけの見積もり (10 分以上の動画)
  measured_at  TEXT
);

-- ファイルの同一性。名前の変更・移動のあとも項目を同じファイルに結び付ける。
-- キャッシュと違いファイルが消えた後では取り直せないので消さない
CREATE TABLE media_file_identity (
  video_id     INTEGER PRIMARY KEY,   -- ON DELETE CASCADE
  dev          INTEGER NOT NULL,      -- デバイス番号 (st_dev)
  ino          INTEGER NOT NULL,      -- inode (st_ino)。(dev, ino) に索引
  identity_key TEXT NOT NULL,         -- 記録したときの「サイズ:更新日時(ns)」。inode と合わせて一致したときだけ同じファイルとみなす
  recorded_at  TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- グループ (シリーズ・同じ内容の別パターン)。ライブラリでは代表の 1 件にまとめて表示できる
CREATE TABLE media_groups (
  id             INTEGER PRIMARY KEY AUTOINCREMENT,
  name           TEXT NOT NULL,
  kind           TEXT NOT NULL DEFAULT 'variants', -- 'variants' | 'series'
  cover_video_id INTEGER REFERENCES videos(id) ON DELETE SET NULL, -- 代表 (NULL = 並び順で最初)
  created_at     TEXT DEFAULT CURRENT_TIMESTAMP
);

-- ffprobe で調べた映像の情報。整理画面の高ビットレートで減る割合の見積もりに使う
CREATE TABLE media_probe (
  video_id      INTEGER PRIMARY KEY REFERENCES videos(id) ON DELETE CASCADE,
  probe_key     TEXT NOT NULL,   -- 調べたときの「サイズ:更新日時(ns)」。サイズが videos.file_size と違えば調べ直す
  video_codec   TEXT,
  width         INTEGER,
  height        INTEGER,
  fps           REAL,
  video_bitrate INTEGER,         -- 映像だけ (bps)
  probed_at     TEXT DEFAULT CURRENT_TIMESTAMP
);

-- 再エンコード (AV1 / HEVC) しても十分に小さくならず、変換後のファイルを破棄した動画。整理画面の高ビットレートの一覧から外す
CREATE TABLE media_transcode_discarded (
  video_id     INTEGER NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
  mode         TEXT NOT NULL,    -- 'av1' | 'hevc' (CHECK)
  file_key     TEXT NOT NULL,    -- 変換したときの元ファイルの「サイズ:更新日時(ns)」。サイズが videos.file_size と違えば使わない
  input_bytes  INTEGER NOT NULL,
  output_bytes INTEGER NOT NULL,
  created_at   TEXT DEFAULT CURRENT_TIMESTAMP,
  PRIMARY KEY (video_id, mode)
);

-- カテゴリ (階層構造対応)
CREATE TABLE categories (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT NOT NULL,
  color      TEXT NOT NULL DEFAULT '#6366f1',
  parent_id  INTEGER REFERENCES categories(id),
  icon       TEXT DEFAULT NULL,
  created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

-- タグ
CREATE TABLE tags (
  id              INTEGER PRIMARY KEY AUTOINCREMENT,
  name            TEXT NOT NULL UNIQUE,
  color           TEXT NOT NULL DEFAULT '#6366f1',
  created_at      TEXT DEFAULT CURRENT_TIMESTAMP,
  tag_category_id INTEGER REFERENCES tag_categories(id),
  icon            TEXT DEFAULT NULL
);

CREATE TABLE tag_categories (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT NOT NULL UNIQUE,
  created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE video_tags (
  video_id INTEGER NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
  tag_id   INTEGER NOT NULL REFERENCES tags(id) ON DELETE CASCADE,
  PRIMARY KEY (video_id, tag_id)
);

-- プレイリスト
CREATE TABLE playlists (
  id         INTEGER PRIMARY KEY AUTOINCREMENT,
  name       TEXT NOT NULL,
  created_at TEXT DEFAULT CURRENT_TIMESTAMP
);

CREATE TABLE playlist_items (
  playlist_id INTEGER NOT NULL REFERENCES playlists(id) ON DELETE CASCADE,
  video_id    INTEGER NOT NULL REFERENCES videos(id) ON DELETE CASCADE,
  position    INTEGER,
  PRIMARY KEY (playlist_id, video_id)
);

CREATE TABLE smart_playlists (
  id          INTEGER PRIMARY KEY AUTOINCREMENT,
  name        TEXT NOT NULL,
  filter_json TEXT NOT NULL,
  created_at  TEXT DEFAULT CURRENT_TIMESTAMP
);

-- 監視フォルダ
CREATE TABLE watch_dirs (
  path                TEXT PRIMARY KEY,
  created_at          TEXT DEFAULT CURRENT_TIMESTAMP,
  use_dir_as_category INTEGER DEFAULT 0
);

-- アプリ設定
CREATE TABLE settings (
  key   TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
```

## UI 構成 (Radix UI + Native CSS + Lucide + Motion)

- デザインは「カジュアル」テーマ: 暖色寄りのニュートラル + ぶどう色 (violet) のアクセント、大きめの角丸、丸ゴシック (SF Rounded / ヒラギノ丸ゴ)、色付き背景の上に角丸パネルを並べるレイアウト
- `src/styles/reset.css` — 最小リセット (Tailwind v4 の preflight が元)。全要素 margin / padding 0・`border: 0 solid`、見出しは大きさを継承、リストは記号なし、画像は block、ボタン・入力欄はフォントと色を継承。モジュールはこの初期値を前提に書く
- `src/styles/tokens.css` — デザイントークン (`--color-*`, `--space-*`, `--radius-*` 等)。色は `light-dark()` で定義し、`color-scheme` で明暗が決まる
- ダークモード: 設定 `theme` (light / dark / auto、既定 auto = OS 追従)。`src/lib/theme.ts` が `<html class="light|dark">` を付け、`useTheme` が設定変更・OS の外観変更に追従する。起動時は `main.tsx` の `initTheme()` がキャッシュ (localStorage) から即適用してちらつきを防ぐ。ネイティブのタイトルバーも `setTheme` で合わせる (capability `core:window:allow-set-theme`)。切替は View Transitions でクロスフェード
- `src/components/ui/` — 共通プリミティブ。Radix ベース: Button, Dialog, ConfirmDialog, DropdownMenu, ContextMenu, Select, Tooltip, Popover, Tabs, SegmentedControl (ToggleGroup), Switch, Checkbox, RadioGroup, Slider, ScrollArea。Radix に無いもの: Input (ネイティブ input をトークンで装飾)。`import { Button } from "../ui"`
- ボタン・入力・選択は生の `<button>` / `<input>` / `<select>` を書かず ui の部品を使う (一覧の行・色見本・星評価・タグチップなど、ボタンの見た目でないクリック要素は例外)
- `src/components/Layout/` — アプリシェル・3 ペインレイアウト (ThreePaneLayout, PaneResizer, Pagination 等)
- コンポーネントのスタイルは隣接する `*.module.css` に `@layer ui { … }` で書き、値はトークンを使う。状態は `data-*` 属性 (Radix の `data-state` 等) でスタイルする
- レイヤー順序は `base, tokens, ui` (`src/index.css`)。`index.css` は `main.tsx` で最初に import すること (レイヤー順序を最初に確定させるため)
- アニメーションは `src/components/ui/motion.ts` のプリセットを使う。`prefers-reduced-motion` は `<MotionConfig reducedMotion="user">` で一括対応
  - hover / focus の色変化は CSS transition、出現・消滅・移動・サイズ変化は Motion
  - 条件付き表示は `AnimatePresence`。高さの開閉は `<Collapse>`、ストアの値が消えても退場中に中身を保つには `useFrozenWhileExiting` (`src/components/ui/presence.tsx`)
- ユーティリティクラスは無い。`className` にはモジュールのクラスだけを渡し、色は `tokens.css` のセマンティックトークン (`--color-*`) を使う。常に暗い面 (再生バーなど) は `color-scheme: dark` を付けると配下のトークンもダーク配色になる

## 開発コマンド

```bash
# 開発サーバー起動
pnpm tauri dev

# フロントエンドのみ
pnpm dev

# ビルド
pnpm tauri build

# 型チェック
pnpm tsc --noEmit

# Rust チェック
cd src-tauri && cargo check

# Rust テスト
cd src-tauri && cargo test

# ユニットテスト (Vitest)
pnpm test

# E2E テスト (WebdriverIO)
pnpm test:e2e:build   # デバッグビルド (初回・変更時)
pnpm test:e2e         # E2E テスト実行
```

## Tauri コマンドのパターン

### Rust 側 (src-tauri/src/commands/*.rs)

```rust
#[tauri::command]
pub async fn command_name(
    state: tauri::State<'_, AppState>,
    param: String,
) -> Result<ReturnType, String> {
    // エラーは .map_err(|e| e.to_string()) で String に変換
    do_something(&param).map_err(|e| e.to_string())
}
```

### 登録 (src-tauri/src/lib.rs)

```rust
.invoke_handler(tauri::generate_handler![
    commands::mpv::play,
    commands::library::scan_directory,
    // ...他 147 個のコマンド
])
```

### フロントエンド側 (src/hooks/ or コンポーネント)

```typescript
import { invoke } from '@tauri-apps/api/core';

const result = await invoke<ReturnType>('command_name', { param: 'value' });
```

## mpv IPC コマンド一覧

| 操作 | IPC コマンド |
|---|---|
| ファイル再生 | `["loadfile", path, "replace"]` |
| 一時停止/再開 | `["cycle", "pause"]` |
| 再生位置取得 | `["get_property", "playback-time"]` |
| 再生位置移動 | `["set_property", "playback-time", seconds]` |
| 音量設定 | `["set_property", "volume", 0-100]` |
| 速度設定 | `["set_property", "speed", 1.0]` |
| フルスクリーン | `["set_property", "fullscreen", true]` |
| 終了 | `["quit"]` |

## コーディング規約

- Rust: `snake_case`、エラーは `thiserror` クレートで定義
- TypeScript: `camelCase`、コンポーネントは `PascalCase`
- Tauri コマンド名: `snake_case` (Rust) / フロントエンドでも `snake_case` 文字列として呼ぶ
- 非同期: Rust は `tokio::spawn` / `async fn`、TS は `async/await`
- Zustand ストアは機能ごとにファイル分割 (`usePlayerStore`, `useLibraryStore`)

## Tauri イベント (進捗通知パターン)

長時間処理 (ダウンロード・トランスコード) は Tauri イベントで進捗を Frontend に Push する。

**イベントチャンネル一覧:**

| イベント | ペイロード | 説明 |
|---|---|---|
| `download://progress` | `{percent, downloaded, total, filename, speed}` | HTTP ダウンロード進捗 |
| `transcode://progress` | `{percent, filename}` | トランスコード進捗 |
| `transcode://held` | `boolean` | 再生中のため変換を止めている (設定「再生中の変換」が「止める」のとき) |
| `ytdlp://progress` | `{percent, filename, status}` | yt-dlp ダウンロード進捗 |
| `thumbnail://progress` | `{current, total}` | サムネイル生成進捗 |
| `phash://progress` | `{current, total}` | pHash 計算進捗 |
| `video-file-created` | `{path}` | ウォッチャー: ファイル追加検知 |
| `video-file-removed` | `{path}` | ウォッチャー: ファイル削除検知 |
| `video-file-renamed` | `{old_path, new_path, title}` | ウォッチャー: ファイルの名前の変更・監視フォルダ内の移動 |
| `video-dir-renamed` | `{old_dir, new_dir}` | ウォッチャー: 監視フォルダ内のフォルダの名前の変更・移動 (中のパスをまとめて付け替える) |
| `video-dir-removed` | `dir` | ウォッチャー: 監視フォルダ内のフォルダを外へ移した・ゴミ箱へ入れた (中を「見つからない」にする) |

```rust
// Rust 側: app.emit でイベント送信
app.emit("download://progress", DownloadProgress { percent, ... })?;

// キャンセルは AtomicBool で制御
if cancel_flag.load(Ordering::SeqCst) {
    // クリーンアップ (ファイル削除など)
    return Err("キャンセルされました".to_string());
}
```

```typescript
// TS 側: listen でイベント受信
import { listen } from '@tauri-apps/api/event';
const unlisten = await listen<DownloadProgress>('download://progress', (e) => {
  setPercent(e.payload.percent);
});
// クリーンアップ
unlisten();
```

## ファイルウォッチャー

`notify` クレートでメディアフォルダを監視。`start_watching` / `stop_watching` コマンドで制御。
イベント: `video-file-created` / `video-file-removed` → `useWatcher` フックで DB に反映。

- 追加は書き込みが終わってから送る (サイズと更新日時が 3 秒変わらなくなるまで待つ)。コピー・ダウンロードの途中を取り込まないため
- 名前の変更は OS で届き方が違う (macOS は変更前と変更後が別々の `RenameMode::Any`、Windows は `From` → `To`、Linux はそれに `Both` も)。`watcher::WatchState` が組にして `video-file-renamed` / `video-dir-renamed` にする。組にならない変更前の側 (ゴミ箱へ入れたときも) は削除 (フォルダなら `video-dir-removed`)、変更後の側は追加
- 監視で届いた削除・再スキャン (`db_rescan_all_dirs`) で見つからないファイルは、項目を消さず `status = 'missing'` にする (外付けドライブの抜き差し・ゴミ箱から戻すことがあるため)。同じパスに追加・名前の変更・再スキャンで戻ってきたら `active` に戻す (タグや評価はそのまま)。再スキャンは登録外のフォルダの項目を消すが、`missing` は残す (外れたドライブの監視フォルダを外した後でも戻せるように)
- 隠しフォルダ・隠しファイル (名前が `.` で始まる。`utils::is_hidden_below`) は監視・スキャンとも取り込まず、監視フォルダの外と同じに扱う。監視フォルダがドライブのいちばん上だと、ゴミ箱へ入れたファイルはドライブの `.Trashes` へ移るだけなので、名前の変更として組にすると新しい項目として取り込んでしまうため (`.Trashes` へ移した = 削除、そこから戻した = 追加)
- 削除が届いてもパスにファイルがあれば送らない (FSEvents は作成・削除の印をまとめて送るため。消すとタグや評価も消える)
- `useWatcher` はライブラリへの反映を届いた順に 1 つずつ行う
- 名前の入れ替え (a→tmp、b→a、tmp→b) や連番のずらしは、同じパスの「消えた」「現れた」が 1 つのイベントにまとまって届くのでイベントでは組にできない。監視の反映と再スキャンで、現れたファイルの同一性 (`file_identity::relink_by_identity`) を `media_file_identity` と照らし合わせて項目を移す。アプリを閉じている間の移動も再スキャンで追える
- 同一性は取り込んだあと (`db_fill_file_identities`、`generateThumbnails` の始めに呼ぶ)・監視で現れたとき・再スキャン・アプリで移したときに記録する。Windows は記録しない (パスだけで扱う)
- 移る先に別の項目がいたら、消さずに `missing` にしてパスを `元のパス#id` に空ける (`park_conflicting`)

## 注意事項

- mpv のパスは OS によって異なる。macOS: Homebrew `/opt/homebrew/bin/mpv`
- IPC ソケットパスは一時ディレクトリに作成し、アプリ終了時に削除する
- 大量のメディアファイルスキャンは `tokio::task::spawn_blocking` でブロッキング I/O を処理
- CPU 負荷の高い処理 (transcode) も `spawn_blocking` を使う
- 変換の ffmpeg は `utils::background_std_command` (macOS は `taskpolicy -c utility`) で優先度を下げて起動する。mpv は `--hwdec=auto-safe`。再生中の扱いは設定 `transcode_during_playback` (continue / throttle / pause、既定 continue) で、mpv の pause と idle-active から決めた「再生中」(`mpv::playing_flag`) を `transcode_playback::PlaybackGovernor` が見て ffmpeg に SIGSTOP / SIGCONT を送る (Unix のみ)
- AV1 変換は SVT-AV1 (`libsvtav1`) を優先し、無い ffmpeg (evermeet.cx の Intel Mac 向けビルドなど) では libaom (`libaom-av1`) で代わりにする。使えるエンコーダーは `ffmpeg -encoders` で調べる
- HEVC 変換 (`hevc_videotoolbox`) は Intel Mac で画質指定 `-q:v` が使えないためビットレート指定にしている。8 ビット入力は `-pix_fmt nv12` を明示しないと失敗する。libopus は `5.1(side)` 等の配置を受け付けないので `aformat` で並べ替える
- サムネイルは WebP 形式で生成 (ffmpeg 使用、`webp_thumb::ffmpeg_to_webp` を通す)。WebP の書き出しには libwebp 入りの ffmpeg が要るが、Homebrew の `ffmpeg` など libwebp なしの配布もあるため、書けない ffmpeg では PNG で取り出して `webp` クレートで非可逆 WebP にする。フロントエンドへは asset プロトコルで渡す
- 動画のサムネイルは速さのため、決まった位置以降の最初のキーフレームから作る (`-skip_frame nokey`)。同じ内容でも変換すると別の場面になりうるので、動画の pHash はサムネイルから計算せず、決まった位置 (`thumbnails::representative_seek`) ちょうどのフレームを取り出して計算する
- 重複の検出は整理画面の「重複」だけ (`get_duplicate_groups`、中身の一致 + pHash)。ヘッダーの重複ボタンも `openDuplicates` で同じ画面を開く。サムネイルを押すと `DuplicatePreviewDialog` で実際のファイルを見られる。1 本に似た動画を探すのは詳細画面の `db_find_similar_to_video`。pHash は `db_compute_video_phash` で `media_phash` に保存
- 重複の確認は呼ぶたびに増える `scanId` を渡し (`duplicateScan.ts`)、新しい確認を始める・`cancel_duplicate_scan` を呼ぶと古いほうが途中で止まる。整理画面の一覧の行 (`StorageCandidateRow`) は数百行並ぶのでメモ化してある。渡す関数は `useCallback` で固定し、JSX を props で渡さない。件数の多い処理の進み具合は `throttleProgress` で間引く
- 計算し直せる解析結果のキャッシュを新しく持つときは、`videos` に列を足さず別テーブル (`media_probe` / `media_phash` のように video_id を主キー・ON DELETE CASCADE) にする
- スキーマは `db/schema.rs` の `TABLES` / `INDEXES` が今の版のすべて。版は `PRAGMA user_version` (`SCHEMA_VERSION`) で持ち、変えるときは版を上げて `db/migrations.rs` の `migrate` に前の版からの書き換えを足す
- 動画を消すときは `db_videos::delete_videos` (`db_videos/add_remove.rs`) (タグ付け・プレイリスト・キャッシュは CASCADE で消える。手で消さない)。複数の文を書くときは `conn.unchecked_transaction()` でトランザクションにする (`BEGIN` を手で書かない)
- `Video` を読むときは `db_videos::VIDEO_COLUMNS` / `query_videos` を使う
- ファイルを分けるときは行数でなく責任で分ける。型はそれを返す・受け取る処理と同じファイルに置き、`mod.rs` に共通の置き場を作らない。子のファイルは `use super::*` でなく使う名前を挙げて import する
- 新着は `videos.status = 'inbox'`。ライブラリのカードに NEW の印、絞り込みの「新着」、ホームの件数で見せる。詳細を開いた (`db_update_last_viewed`)・再生した (`db_increment_watch_count`) ときに外れる。フォルダを登録したときの一括取り込み (`db_scan_and_import`) は新着にせず、再スキャン・監視・ダウンロード・ドラッグ＆ドロップで入ったものを新着にする
- 整理画面の高ビットレートは、AV1 にしたときに減る割合の見積もり (`media_probe::estimate_av1_saving`、解像度・fps・コーデック・ビットレートからの目安) の大きい順に並べる。もとから AV1 の動画と、再エンコードしても縮まず破棄した動画 (`media_transcode_discarded`) は出さない
- 音量をならす (設定 `normalize_loudness`、既定 on。目標は `loudness_target` の LUFS、既定 -18): `media_loudness` の測った音量と目標の差 (±の上限あり) に `videos.volume_offset` を足した量を、`play` (`videoId` を渡す) で mpv の `af` (`@loudness:lavfi=[volume=…]`、上げるときは `alimiter` も) にかける。loadfile の前に付け替える。補正や設定を変えたら再生中の動画にすぐ反映する。測っていない動画は再生を始めたときに裏で測り、`loudness://measured` を送る。補正は詳細画面と再生バーの `VolumeAdjust` で付ける
- 整理画面の確認 (映像の情報・pHash・無音の簡易判定) と音量の測定は `useBackgroundChecks` が何もしていないときに裏で進める (設定 `background_checks`、既定 on)。急がない ffmpeg は `utils::background_command` で起動し、macOS では `taskpolicy -c utility` で優先度を下げる
- AI タグ提案 (ONNX) は今は使わないので外してある。外す前のコードは `feature/ai-tagging` ブランチ
- rusqlite を直接使用 (tauri-plugin-sql は不使用)。SQL インジェクション対策でプリペアドステートメントを使う
- ダウンロード URL は SSRF 対策でバリデーション済み (プライベート IP・localhost・mDNS ブロック)
- mpv プロセス監視: `generation` カウンタで古いモニタスレッドを自動終了させる
