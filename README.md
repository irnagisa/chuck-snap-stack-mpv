<p align="center">
  <img src="public/icon.png" alt="" width="128">
</p>

<h1 align="center">Chuck Snap Stack</h1>

<p align="center">
  手元の動画・音声・画像を、ひとつのライブラリで整理して再生するデスクトップアプリ
</p>

<p align="center">
  <a href="https://github.com/irnagisa/chuck-snap-stack-mpv/actions/workflows/ci.yml"><img src="https://github.com/irnagisa/chuck-snap-stack-mpv/actions/workflows/ci.yml/badge.svg?branch=develop" alt="CI"></a>
  <a href="https://github.com/irnagisa/chuck-snap-stack-mpv/releases"><img src="https://img.shields.io/github/v/release/irnagisa/chuck-snap-stack-mpv" alt="Release"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-MIT-blue" alt="MIT License"></a>
</p>

フォルダを登録すると、中のメディアを取り込んでサムネイル付きで並べます。その後のファイルの追加・移動・削除も自動で追いかけます。再生は [mpv](https://mpv.io/) に任せているので、多くの形式をそのまま再生できます。

macOS / Windows / Linux で動きます。表示は日本語・English・简体中文に対応しています。

## できること

- **整理する** — タグ、階層カテゴリ、5 段階評価、プレイリスト。シリーズや画質違いはグループにまとめて 1 件として表示
- **探す** — 名前・パス・タグ・カテゴリの検索と、評価・視聴状態・長さなどでの絞り込み。条件はスマートプレイリストとして保存
- **再生する** — 続きから再生、キュー、A-B ループ、速度変更、字幕、ミニプレイヤー。動画ごとの音量の差も自動で揃える
- **容量を減らす** — 重複や高ビットレートの動画を見つけて、ゴミ箱へ移動、または AV1 / HEVC に変換
- **取り込む** — URL や yt-dlp からのダウンロード、ドラッグ&ドロップ
- **ほかの端末で見る** — 同じ LAN のスマホや PC のブラウザから閲覧・再生

## インストール

### 1. 必要なツールを入れる

| ツール | | 用途 |
|---|---|---|
| mpv | **必須** | 動画・音声の再生 |
| ffmpeg / ffprobe | 推奨 | サムネイルと波形の生成、変換、音量の測定、整理候補の確認 |
| yt-dlp | 任意 | 動画サイトからのダウンロード |

```bash
# macOS (Homebrew)
brew install mpv ffmpeg yt-dlp

# Ubuntu / Debian
sudo apt install mpv ffmpeg
```

Linux の yt-dlp と Windows の各ツールは、それぞれの公式サイトの案内に従って入れてください。PATH が通っていない場所に入れたときは、アプリの設定画面でパスを指定します。

### 2. アプリを入れる

[Releases](https://github.com/irnagisa/chuck-snap-stack-mpv/releases) から、OS に合ったファイルをダウンロードします。

| OS | ファイル |
|---|---|
| macOS (Apple Silicon) | `*_aarch64.dmg` |
| macOS (Intel) | `*_x64.dmg` |
| Windows | `*.exe` または `*.msi` |
| Linux | `*.AppImage` / `*.deb` / `*.rpm` |

コード署名はしていないので、初回の起動時に OS の警告が出ることがあります。

## はじめかた

1. ヘッダーの「フォルダ追加」でメディアの入ったフォルダを選びます。「フォルダ名をカテゴリに」をオンにすると、フォルダ名がカテゴリになります
2. 取り込みが終わると、サムネイルが順に作られます
3. カードを**クリック**すると詳細、**ダブルクリック**すると再生 (画像はビューア) が開きます。**右クリック**でタグ付けや移動などのメニューが出ます

### 検索の書き方

| 入力 | 意味 |
|---|---|
| `京都 旅行` | 両方の語を含む |
| `京都 -2023` | 「京都」を含み、「2023」を含まない |
| `"summer trip"` | 空白も含めて一致 |

### キーボードショートカット

設定画面で変更できます。

| キー | 操作 |
|---|---|
| `Space` | 一時停止 / 再開 |
| `←` / `→` | 5 秒戻る / 進む |
| `↑` / `↓` | 音量を上げる / 下げる |
| `F` | フルスクリーン |
| `N` / `P` | 次 / 前の動画 |
| `Esc` | 開いている画面を閉じる |

## 機能の詳細

### 対応形式

| 種別 | 形式 |
|---|---|
| 動画 | MP4, MKV, WebM, AVI, MOV, M4V, FLV, WMV, MPG, MPEG |
| 音声 | MP3, FLAC, AAC, WAV, OGG, Opus, M4A, WMA |
| 画像 | JPEG, PNG, GIF, WebP, BMP, TIFF, HEIC, AVIF |
| 字幕 | SRT, ASS, SSA, VTT, SUB |

### フォルダの監視

- 登録したフォルダの変化をライブラリに反映します。新しく入ったものには NEW の印が付き、開くか再生すると外れます
- 見つからなくなったファイルの情報はすぐには消しません。外付けドライブをつなぎ直したりゴミ箱から戻したりすれば、タグや評価は元のままです

### カテゴリモード

| モード | 動作 |
|---|---|
| Virtual (既定) | カテゴリはアプリの中だけに記録し、ファイルは動かさない |
| Sync | カテゴリを変えると、ファイルも対応するフォルダへ移動する |

### 変換

詳細画面の「変換・圧縮」から 1 本ずつ、またはストレージ整理画面からまとめて変換できます。

| 方法 | 内容 | 出力 |
|---|---|---|
| AV1 | 最も小さくなるが時間がかかる | `名前.av1.mkv` |
| HEVC | Mac のハードウェアで速く変換 (macOS のみ) | `名前.hevc.mkv` |
| 音声だけ | 映像はそのまま、大きな音声だけ Opus にする | `名前.opus.mkv` |
| トラック整理・切り詰め | 再エンコードせずに不要なトラックや前後を落とす | `名前.slim.mkv` |

- 出力は元のファイルと同じフォルダに作り、タグ・評価・視聴履歴などを引き継ぎます
- 十分に小さくならなかったときは、変換後のファイルを破棄して元のファイルを残します
- 元のファイルは残ります。完了後にゴミ箱へ移すオプションを選んだ場合も、変換結果の検証に通ったときだけ移します

### ストレージ整理

- ドライブ・メディア種別・拡張子ごとの容量を表示します
- 大きいファイル、未再生、長く見ていない、高ビットレート、重複、無音の音声トラックを一覧にします
- 重複は、中身が同じものに加えて見た目が似たものも探します
- 使われていないサムネイルや、中断したダウンロード・変換の残りファイルを片付けます

### LAN で見る

設定画面の「ウェブサーバー」で起動し、同じ LAN の端末のブラウザから開きます。

> [!WARNING]
> パスワードなどの認証はありません。起動中は同じネットワークの誰でもライブラリを見られるので、信頼できるネットワークでだけ使ってください。

### バックアップ

ヘッダーの「エクスポート / インポート」で、タグ・評価・プレイリストなどのライブラリ情報を JSON に保存・復元できます。メディアファイルそのものは含みません。

> [!CAUTION]
> インポートすると、今のライブラリの情報は置き換わります。

## 開発

[Tauri v2](https://v2.tauri.app/) 製です。フロントエンドは React 19 + TypeScript、バックエンドは Rust、データは SQLite に保存します。

Node.js、pnpm、Rust (stable) と、[Tauri の前提パッケージ](https://v2.tauri.app/start/prerequisites/)、上記の mpv・ffmpeg が必要です。

```bash
pnpm install
pnpm tauri dev      # 開発用に起動
pnpm tauri build    # 配布用にビルド
```

```bash
pnpm tsc --noEmit                # 型チェック
pnpm test                        # フロントエンドのテスト
cd src-tauri && cargo test       # Rust のテスト
```

E2E テストは、デバッグビルドを作ってから実行します。

```bash
pnpm test:e2e:build
pnpm test:e2e
```

設計や規約は [CLAUDE.md](CLAUDE.md)、変更履歴は [CHANGELOG.md](CHANGELOG.md) にあります。

## ライセンス

[MIT](LICENSE)
