#!/usr/bin/env node
/**
 * update-onnxruntime.mjs
 *
 * ONNX Runtime 共有ライブラリを NuGet の Microsoft.ML.OnnxRuntime パッケージから
 * ダウンロードし、src-tauri/libs/{platform}/ に配置する。
 * (GitHub の microsoft/onnxruntime は 2026-11 から 404 で、Releases から取れなくなった)
 * macOS は arm64 と x64 のライブラリを lipo で 1 つ (universal) にまとめる。
 *
 * 使用例:
 *   pnpm update:onnxruntime                    # 現在の OS のみ
 *   pnpm update:onnxruntime -- --all            # macOS + Windows + Linux 全部
 *   pnpm update:onnxruntime -- --version 1.21.0
 *   pnpm update:onnxruntime -- --all --version 1.21.0
 *
 * 取得するバージョンは src-tauri/ort.version に記録する (--version 指定時は上書き)。
 * ダウンロードしたバイナリは .gitignore 済みのため git にはコミットされない。
 */

import { createWriteStream, existsSync, mkdirSync, rmSync, copyFileSync, writeFileSync } from 'node:fs';
import { readFile } from 'node:fs/promises';
import { join, dirname } from 'node:path';
import { fileURLToPath } from 'node:url';
import { spawn } from 'node:child_process';
import { tmpdir } from 'node:os';
import { randomBytes } from 'node:crypto';

const __dirname = dirname(fileURLToPath(import.meta.url));
const ROOT = join(__dirname, '..');
const LIBS_DIR = join(ROOT, 'src-tauri', 'libs');
const VERSION_FILE = join(ROOT, 'src-tauri', 'ort.version');

// ──────────────────────────────────────────────────────────────────────────────
// 引数パース
// ──────────────────────────────────────────────────────────────────────────────
const args = process.argv.slice(2);
const versionFlagIdx = args.indexOf('--version');
const allPlatforms = args.includes('--all');
const saveVersion = versionFlagIdx !== -1 && args[versionFlagIdx + 1];

let version;
if (versionFlagIdx !== -1 && args[versionFlagIdx + 1]) {
  version = args[versionFlagIdx + 1].trim();
} else {
  version = (await readFile(VERSION_FILE, 'utf8')).trim();
}

if (!version) {
  console.error('ERROR: バージョンが指定されていません。src-tauri/ort.version を確認するか --version を指定してください。');
  process.exit(1);
}

// ──────────────────────────────────────────────────────────────────────────────
// プラットフォーム定義
// ──────────────────────────────────────────────────────────────────────────────
const PLATFORMS = {
  macos: {
    // NuGet には universal が無いので、両方を取り出して lipo でまとめる
    runtimes: ['osx-arm64', 'osx-x64'],
    libName: 'libonnxruntime.dylib',
    destDir: 'macos',
    destName: 'libonnxruntime.dylib',
  },
  windows: {
    runtimes: ['win-x64'],
    libName: 'onnxruntime.dll',
    destDir: 'windows',
    destName: 'onnxruntime.dll',
  },
  linux: {
    runtimes: ['linux-x64'],
    libName: 'libonnxruntime.so',
    destDir: 'linux',
    destName: 'libonnxruntime.so',
  },
};

const NUGET_ID = 'microsoft.ml.onnxruntime';

// ──────────────────────────────────────────────────────────────────────────────
// ユーティリティ
// ──────────────────────────────────────────────────────────────────────────────

/** 現在の OS に対応するプラットフォームキーを返す */
function currentPlatform() {
  switch (process.platform) {
    case 'darwin': return 'macos';
    case 'win32': return 'windows';
    case 'linux': return 'linux';
    default:
      throw new Error(`Unsupported platform: ${process.platform}`);
  }
}

/** URL からファイルをストリームダウンロードし進捗を表示する */
async function downloadFile(url, dest) {
  console.log(`  Downloading: ${url}`);
  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`HTTP ${response.status} ${response.statusText}\n  URL: ${url}`);
  }
  const total = parseInt(response.headers.get('content-length') ?? '0', 10);
  let downloaded = 0;

  const writer = createWriteStream(dest);
  const reader = response.body.getReader();

  try {
    while (true) {
      const { done, value } = await reader.read();
      if (done) break;
      downloaded += value.length;

      if (total > 0) {
        const pct = Math.round((downloaded / total) * 100).toString().padStart(3);
        const dlMB = (downloaded / 1024 / 1024).toFixed(1).padStart(5);
        const totalMB = (total / 1024 / 1024).toFixed(1);
        process.stdout.write(`\r  ${pct}%  ${dlMB} / ${totalMB} MB`);
      } else {
        const dlMB = (downloaded / 1024 / 1024).toFixed(1);
        process.stdout.write(`\r  ${dlMB} MB`);
      }

      await new Promise((resolve, reject) => {
        writer.write(value, (err) => (err ? reject(err) : resolve()));
      });
    }
    process.stdout.write('\n');
  } finally {
    writer.destroy();
    await new Promise((resolve) => writer.on('close', resolve));
  }
}

/** 子プロセスを起動して完了を待つ */
function run(cmd, cmdArgs, opts = {}) {
  return new Promise((resolve, reject) => {
    const proc = spawn(cmd, cmdArgs, { stdio: 'inherit', ...opts });
    proc.on('close', (code) => {
      if (code === 0) resolve();
      else reject(new Error(`\`${cmd}\` exited with code ${code}`));
    });
    proc.on('error', (err) => {
      if (err.code === 'ENOENT') {
        reject(new Error(`Command not found: ${cmd}\n  ${err.message}`));
      } else {
        reject(err);
      }
    });
  });
}

// ──────────────────────────────────────────────────────────────────────────────
// プラットフォーム別インストール
// ──────────────────────────────────────────────────────────────────────────────

/** NuGet パッケージ (zip) をダウンロードして展開し、展開先を返す */
async function downloadPackage(tmpDir) {
  const url = `https://api.nuget.org/v3-flatcontainer/${NUGET_ID}/${version}/${NUGET_ID}.${version}.nupkg`;
  const archivePath = join(tmpDir, `${NUGET_ID}.${version}.zip`);
  await downloadFile(url, archivePath);

  console.log('  Extracting...');
  const extractedDir = join(tmpDir, 'pkg');
  mkdirSync(extractedDir, { recursive: true });
  if (process.platform === 'win32') {
    // Expand-Archive は nupkg の展開で失敗する (ExtractToDirectory の overload エラー)。
    // Windows 標準の bsdtar は zip を読める。PATH の先頭にある Git の GNU tar は zip を読めないので、パスを指定する
    const tar = join(process.env.SystemRoot ?? 'C:\\Windows', 'System32', 'tar.exe');
    await run(tar, ['-xf', archivePath, '-C', extractedDir, 'runtimes/*']);
  } else {
    await run('unzip', ['-q', '-o', archivePath, 'runtimes/*', '-d', extractedDir]);
  }
  return extractedDir;
}

async function updatePlatform(platform, extractedDir) {
  const cfg = PLATFORMS[platform];
  const libs = cfg.runtimes.map((rt) => join(extractedDir, 'runtimes', rt, 'native', cfg.libName));
  for (const lib of libs) {
    if (!existsSync(lib)) {
      throw new Error(`ライブラリファイルが見つかりません: ${lib}\n  パッケージの構造が変わった可能性があります。`);
    }
  }

  const destDir = join(LIBS_DIR, cfg.destDir);
  mkdirSync(destDir, { recursive: true });
  const destPath = join(destDir, cfg.destName);
  if (libs.length > 1) {
    if (process.platform !== 'darwin') {
      throw new Error('macOS 向けは lipo で arm64 と x64 をまとめるため、macOS で実行してください。');
    }
    await run('lipo', ['-create', ...libs, '-output', destPath]);
  } else {
    copyFileSync(libs[0], destPath);
  }
  console.log(`  Installed: src-tauri/libs/${cfg.destDir}/${cfg.destName}`);
}

// ──────────────────────────────────────────────────────────────────────────────
// メイン
// ──────────────────────────────────────────────────────────────────────────────

const targets = allPlatforms
  ? ['macos', 'windows', 'linux']
  : [currentPlatform()];

console.log(`ONNX Runtime ${version}  (${targets.join(', ')})`);
console.log('');

let hasError = false;
const tmpDir = join(tmpdir(), `ort-update-${randomBytes(4).toString('hex')}`);
mkdirSync(tmpDir, { recursive: true });
try {
  let extractedDir = null;
  try {
    extractedDir = await downloadPackage(tmpDir);
  } catch (err) {
    console.error(`  ERROR: ${err.message}`);
    hasError = true;
  }
  console.log('');
  if (extractedDir) {
    for (const platform of targets) {
      console.log(`[${platform}]`);
      try {
        await updatePlatform(platform, extractedDir);
      } catch (err) {
        console.error(`  ERROR: ${err.message}`);
        hasError = true;
      }
      console.log('');
    }
  }
} finally {
  rmSync(tmpDir, { recursive: true, force: true });
}

if (hasError) {
  console.error('一部のプラットフォームでエラーが発生しました。');
  process.exit(1);
}

// --version 指定時はバージョンファイルを更新
if (saveVersion) {
  writeFileSync(VERSION_FILE, `${version}\n`);
  console.log(`ort.version を ${version} に更新しました。`);
}

// 現在の OS 向けの Tauri バンドル用マージ設定ファイルを生成する。
// tauri build --config src-tauri/tauri.ort.conf.json で使用する。
// (tauri.conf.json に resources を直接書くと cargo check 時にファイル存在チェックで失敗するため)
if (!hasError) {
  const host = currentPlatform();
  const cfg = PLATFORMS[host];
  const ortConfPath = join(ROOT, 'src-tauri', 'tauri.ort.conf.json');
  const resourceKey = `libs/${cfg.destDir}/${cfg.destName}`;
  // 宛先はディレクトリ ("./") ではなくファイル名にする必要がある。
  // tauri-build がリソースコピーに fs::copy(src, dest) を使うため、
  // dest がディレクトリだと "Is a directory (os error 21)" で失敗する。
  const ortConf = { bundle: { resources: { [resourceKey]: cfg.destName } } };
  writeFileSync(ortConfPath, JSON.stringify(ortConf, null, 2) + '\n');
  console.log(`tauri.ort.conf.json を生成しました (${resourceKey} → ${cfg.destName})。`);
  console.log('リリースビルド: pnpm tauri build --config src-tauri/tauri.ort.conf.json');
}

console.log('完了。');
if (!allPlatforms) {
  console.log('ヒント: --all を付けると全プラットフォーム向けをまとめてダウンロードできます。');
}
