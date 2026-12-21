// 重複ボタンが整理画面の重複の一覧を開き、実際のファイルをプレビューできること。
// ミニプレイヤーから再生中のファイルを移動・削除でき、削除したら次の動画に進むこと。
// 注: ゴミ箱は本物の OS のゴミ箱なので使わず、「ファイルも削除」で確かめる
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/duplicates-and-mini-actions.spec.ts
import { execFileSync } from 'child_process'
import { existsSync, mkdirSync } from 'fs'
import { homedir } from 'os'
import { TEST_DB, assertIsolated, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const jsClick = (sel: string) => browser.execute((q) => (document.querySelector(q) as HTMLElement).click(), sel)
const clickText = (text: string) =>
  browser.execute((t) => {
    const el = [...document.querySelectorAll('[role=dialog] button')].find((b) => b.textContent?.includes(t)) as HTMLElement
    el.click()
  }, text)
const videoState = () =>
  browser.execute(() => {
    const v = document.querySelector('[role=dialog] video') as HTMLVideoElement | null
    return v && { src: decodeURIComponent(v.src), w: v.videoWidth, t: v.currentTime, err: v.error?.code ?? null }
  })
const innerSize = () => browser.execute(() => [window.innerWidth, window.innerHeight])

describe('duplicates and mini player actions', () => {
  it('previews duplicates, then moves and deletes from the mini player', async () => {
    await assertIsolated()
    // プレビュー (asset プロトコル) はホームの下しか読めない。driver が終わりに消すテスト用の場所に置く
    const root = `${homedir()}/Library/Caches/com.irnagisa.chuck-snap-stack.e2etest/media`
    const [a, b] = [`${root}/dirA`, `${root}/dirB`]
    mkdirSync(a, { recursive: true })
    mkdirSync(b, { recursive: true })
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'lavfi', '-i', 'testsrc=size=640x360:rate=15', '-t', '60', '-pix_fmt', 'yuv420p', `${a}/one.mp4`])
    execFileSync('cp', [`${a}/one.mp4`, `${a}/two.mp4`])
    const size = execFileSync('stat', ['-f', '%z', `${a}/one.mp4`]).toString().trim()
    sql(`insert into watch_dirs (path) values ('${a}'), ('${b}');
         insert into videos (path, title, status, file_size, duration) values
           ('${a}/one.mp4', '動画1', 'active', ${size}, 60), ('${a}/two.mp4', '動画2', 'active', ${size}, 60);`)
    // 既定の mpv が使えない環境では MPV_PATH で別の mpv を渡す
    if (process.env.MPV_PATH) sql(`insert or replace into settings (key, value) values ('mpv_path', '${process.env.MPV_PATH}')`)
    await browser.refresh()
    await browser.pause(3000)

    await waitRect('button[aria-label="重複の整理"]', 20000)
    await jsClick('button[aria-label="重複の整理"]')
    await waitRect('button[aria-label="動画2 をプレビュー"]', 30000)
    await browser.pause(2000)
    await shot('dup-1-list')
    await jsClick('button[aria-label="動画2 をプレビュー"]')
    await browser.pause(3000)
    const first = await videoState()
    console.log('PREVIEW:', JSON.stringify(first))
    await shot('dup-2-preview')
    expect(first?.w).toBe(640)
    expect(first?.t).toBeGreaterThan(0)
    const other = first!.src.endsWith('two.mp4') ? 'one.mp4' : 'two.mp4'
    await browser.execute(() => {
      const btns = [...document.querySelectorAll('[role=dialog] button')] as HTMLButtonElement[]
      btns.find((x) => /(前|次)のファイル/.test(x.textContent ?? '') && !x.disabled)!.click()
    })
    await browser.pause(1500)
    const second = await videoState()
    console.log('SWITCHED:', JSON.stringify(second))
    expect(second?.src.endsWith(other)).toBe(true)
    // 再生位置を引き継ぐ (ウィンドウが背面だと WebKit が再生を進めないことがあるので、戻っていないことだけ見る)
    expect(second?.t).toBeGreaterThan(first!.t - 0.1)

    // ── ミニプレイヤー ──
    await browser.refresh()
    await browser.pause(4000)
    await waitRect('[aria-label="動画1"][tabindex="0"]', 20000)
    // ウィンドウが OS の前面にないと本物のキー操作が届かないので、イベントを直接送る (Shift+Enter で再生)
    await browser.execute(() => {
      const card = document.querySelector('[aria-label="動画1"][tabindex="0"]') as HTMLElement
      card.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', shiftKey: true, bubbles: true }))
    })
    await browser.pause(3000)
    await shot('mini-0-playing')
    await waitRect('button[aria-label="ミニプレイヤーに切替"]', 15000)
    await browser.pause(1500)
    await jsClick('button[aria-label="ミニプレイヤーに切替"]')
    await browser.pause(1500)
    await shot('mini-1-compact')
    const compact = await innerSize()

    await jsClick('button[aria-label="別のフォルダへ移動"]')
    await browser.pause(1200)
    await shot('mini-2-move')
    await jsClick(`[role=dialog] [role=radio][value="${b}"]`)
    await browser.pause(300)
    await clickText('移動')
    await browser.pause(2500)
    console.log('MOVED:', sql('select title, path from videos'), 'SIZE:', compact, await innerSize())
    expect(existsSync(`${b}/one.mp4`)).toBe(true)
    expect(sql(`select path from videos where title = '動画1'`)).toBe(`${b}/one.mp4`)
    expect(await innerSize()).toEqual(compact)

    await jsClick('button[aria-label="削除"]')
    await browser.pause(1200)
    await shot('mini-3-delete')
    await clickText('ファイルも削除')
    // 移した先の追加は監視が書き込みの終わりを待ってから届くので、それより長く待つ
    await browser.pause(6000)
    await shot('mini-4-after-delete')
    console.log('AFTER:', sql('select title from videos'), await browser.execute(() => document.body.innerText.slice(0, 200)))
    expect(existsSync(`${b}/one.mp4`)).toBe(false)
    expect(sql('select title from videos')).toBe('動画2')
  })
})
