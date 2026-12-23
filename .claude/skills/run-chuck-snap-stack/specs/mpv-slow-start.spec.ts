// mpv の起動が遅いとき (重い処理の最中) でも再生が始まり、操作が届くこと。
// 起動前に 6 秒待つラッパーを mpv のパスに設定して再生する (直す前は 3 秒で play がエラーになり、操作できない mpv が残った)。
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/mpv-slow-start.spec.ts
import { execFileSync } from 'child_process'
import { chmodSync, writeFileSync } from 'fs'
import { OUT, TEST_DB, assertIsolated, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const which = (cmd: string) => execFileSync('which', [cmd]).toString().trim()
const log = (...a: unknown[]) => console.log('[slow-start]', ...a)
const invoke = (cmd: string, args?: object) =>
  browser.execute(async (c, a) => {
    try {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return { ok: await (window as any).__TAURI_INTERNALS__.invoke(c, a) }
    } catch (e) {
      return { err: String(e) }
    }
  }, cmd, args ?? {})

describe('slow mpv startup', () => {
  after(() => {
    try { execFileSync('pkill', ['-f', 'input-ipc-server=.*mpv-chuck']) } catch { /* none */ }
  })

  it('plays even when mpv takes 6 seconds to start', async () => {
    await assertIsolated()
    const file = `${OUT}/seed-video.mp4`
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'lavfi', '-i', 'testsrc=size=640x360:rate=30', '-t', '60', '-pix_fmt', 'yuv420p', file])
    sql(`insert into videos (path, title, status) values ('${file}', 'シード動画', 'active');`)
    await browser.refresh()
    await waitRect('[aria-label="シード動画"][tabindex="0"]', 20000)

    // 6 秒待ってから本物の mpv を起動するラッパー
    const slowMpv = `${OUT}/slow-mpv.sh`
    writeFileSync(slowMpv, `#!/bin/sh\nsleep 6\nexec '${which('mpv')}' "$@"\n`)
    chmodSync(slowMpv, 0o755)
    const set = await invoke('update_settings', {
      mpvPath: slowMpv, ffmpegPath: which('ffmpeg'), ffprobePath: which('ffprobe'),
      ytdlpPath: '', transcodeDuringPlayback: 'continue',
    })
    log('update_settings', JSON.stringify(set))

    const t0 = Date.now()
    const r = await invoke('play', { path: file, looping: false })
    log(`play returned after ${Date.now() - t0}ms: ${JSON.stringify(r)}`)
    await browser.pause(2000)
    const a = await invoke('get_playback_time')
    await invoke('pause_resume')
    await browser.pause(1000)
    const p1 = await invoke('get_playback_time')
    await browser.pause(2000)
    const p2 = await invoke('get_playback_time')
    log(`time ${JSON.stringify(a)}, paused ${JSON.stringify(p1)} -> ${JSON.stringify(p2)}`)
    await shot('slow-start')
    expect(r).toEqual({ ok: null })
    expect(typeof p1.ok === 'number' && p1.ok === p2.ok).toBe(true)
  })
})
