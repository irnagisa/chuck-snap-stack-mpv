// CPU を埋めた状態でも mpv との連携 (起動・一時停止・シーク) が切れないこと。
// コア数の 2 倍の `yes` で CPU を埋めてから再生を始め、画面の操作が mpv に届くかを
// 別の接続 (get_playback_time) で確かめる。mpv を SIGSTOP で数秒止めて固まった状態も作る。
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/mpv-under-load.spec.ts
import { ChildProcess, execFileSync, spawn } from 'child_process'
import { cpus } from 'os'
import { OUT, TEST_DB, assertIsolated, rectOf, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const PAUSE = 'button[aria-label="一時停止 (Space)"]'
const PLAY = 'button[aria-label="再生 (Space)"]'
const hogs: ChildProcess[] = []

/** mpv に別の接続で今の再生位置を聞く (画面の表示ではなく mpv 自身の値) */
const mpvTime = () =>
  browser.execute(async () => {
    try {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      return (await (window as any).__TAURI_INTERNALS__.invoke('get_playback_time')) as number
    } catch (e) {
      return `error: ${e}`
    }
  })
const jsClick = (sel: string) => browser.execute((q) => (document.querySelector(q) as HTMLElement | null)?.click(), sel)
const mpvPid = () => {
  try {
    return execFileSync('pgrep', ['-f', 'input-ipc-server=.*mpv-chuck']).toString().trim().split('\n')[0]
  } catch {
    return null
  }
}
const log = (...a: unknown[]) => console.log('[load-test]', ...a)

describe('mpv under heavy load', () => {
  after(() => {
    for (const h of hogs) h.kill('SIGKILL')
    const pid = mpvPid()
    if (pid) execFileSync('kill', ['-CONT', pid])
  })

  it('starts, pauses, seeks and survives a frozen mpv', async () => {
    await assertIsolated()

    const file = `${OUT}/seed-video.mp4`
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'lavfi', '-i', 'testsrc=size=1280x720:rate=30', '-t', '120', '-pix_fmt', 'yuv420p', file])
    sql(`insert into videos (path, title, status) values ('${file}', 'シード動画', 'active');`)
    await browser.refresh()
    await waitRect('[aria-label="シード動画"][tabindex="0"]', 20000)

    // CPU を埋める
    const n = cpus().length * 2
    for (let i = 0; i < n; i++) hogs.push(spawn('yes', [], { stdio: 'ignore' }))
    log(`started ${n} CPU hogs`)
    await browser.pause(3000)

    // 1) 重い中で再生を始める。play が成功したときだけ再生バーが出る
    const t0 = Date.now()
    await browser.execute(() => (document.querySelector('[aria-label="シード動画"][tabindex="0"]') as HTMLElement).focus())
    await browser.action('key').down('').down('').up('').up('').perform()
    const bar = await waitRect(PAUSE, 30000).catch(() => null)
    log(`player bar after ${Date.now() - t0}ms: ${bar ? 'shown' : 'NOT shown'}`)
    await shot('load-1-started')
    expect(bar).not.toBeNull()

    // mpv が実際に進んでいるか
    await browser.pause(3000)
    const a = await mpvTime()
    await browser.pause(2000)
    const b = await mpvTime()
    log(`playing: ${a} -> ${b}`)
    expect(typeof b === 'number' && typeof a === 'number' && b > a).toBe(true)

    // 2) 一時停止が mpv に届く
    await jsClick(PAUSE)
    await waitRect(PLAY, 10000)
    await browser.pause(1500)
    const p1 = await mpvTime()
    await browser.pause(2000)
    const p2 = await mpvTime()
    log(`paused: ${p1} -> ${p2}`)
    expect(p1).toBe(p2)

    // 3) シーク (画面のストアを通さず Tauri コマンドで) が mpv に届く
    await browser.execute(async () => {
      // eslint-disable-next-line @typescript-eslint/no-explicit-any
      await (window as any).__TAURI_INTERNALS__.invoke('seek', { seconds: 60 })
    })
    await browser.pause(1500)
    const s = await mpvTime()
    log(`after seek to 60: ${s}`)
    expect(typeof s === 'number' && Math.abs(s - 60) < 2).toBe(true)

    // 4) mpv を 8 秒止める (重さで固まった状態)。その間に再生を押し、戻ったら届いていること
    const pid = mpvPid()
    log(`mpv pid: ${pid}`)
    execFileSync('kill', ['-STOP', pid!])
    const tc = Date.now()
    await jsClick(PLAY)
    log(`resume click returned after ${Date.now() - tc}ms while mpv frozen`)
    await browser.pause(8000)
    execFileSync('kill', ['-CONT', pid!])
    await browser.pause(3000)
    const r1 = await mpvTime()
    await browser.pause(2000)
    const r2 = await mpvTime()
    log(`after unfreeze: ${r1} -> ${r2}`)
    await shot('load-2-after-freeze')
    expect(typeof r2 === 'number' && typeof r1 === 'number' && r2 > r1).toBe(true)
    // 再生バーが残っている (mpv://closed になっていない)
    expect(await rectOf(PAUSE)).not.toBeNull()
    expect(mpvPid()).toBe(pid)

    // 5) 重い中で次の操作 (一時停止) もまだ届く
    await jsClick(PAUSE)
    await browser.pause(1500)
    const q1 = await mpvTime()
    await browser.pause(2000)
    const q2 = await mpvTime()
    log(`paused again: ${q1} -> ${q2}`)
    expect(q1).toBe(q2)
  })
})
