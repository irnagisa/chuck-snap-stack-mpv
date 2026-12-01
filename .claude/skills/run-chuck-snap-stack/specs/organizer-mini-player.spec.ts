// ミニプレイヤー (中サイズ) の編集欄で、候補の行をゆっくり押してもカテゴリ・タグが選ばれ DB に入ること。
// テスト用 DB に動画・カテゴリ・タグを 1 件ずつ入れ、ffmpeg で作った動画を再生して操作する。
// 注: この環境ではウィンドウが OS の前面にならず入力欄に本当のフォーカスが入らないため、
// 「押した瞬間に blur で一覧が閉じる」不具合そのものは再現しない (それは VideoOrganizerPanel.test.tsx で見る)
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/organizer-mini-player.spec.ts
import { execFileSync } from 'child_process'
import { OUT, TEST_DB, assertIsolated, rectOf, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()

/** 押してから離すまで holdMs 待つクリック (待たない) */
const slowClickAt = (x: number, y: number, holdMs: number) =>
  browser
    .action('pointer', { parameters: { pointerType: 'mouse' } })
    .move({ x: Math.round(x), y: Math.round(y), origin: 'viewport' })
    .down()
    .pause(holdMs)
    .up()
    .perform()

/** 候補の一覧から文字が一致する行の中心 */
const optionRect = (text: string) =>
  browser.execute((t) => {
    const el = [...document.querySelectorAll('[role=option]')].find((o) => o.textContent?.includes(t)) as HTMLElement | undefined
    if (!el) return null
    const r = el.getBoundingClientRect()
    return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
  }, text)

describe('organizer panel in the mini player', () => {
  it('picks a category and a tag even when the button is held for 400ms', async () => {
    await assertIsolated()

    // 再生できる 60 秒の動画 (ミニプレイヤーは再生中にしか出ない)
    const file = `${OUT}/seed-video.mp4`
    execFileSync('ffmpeg', ['-y', '-loglevel', 'error', '-f', 'lavfi', '-i', 'testsrc=size=320x240:rate=15', '-t', '60', '-pix_fmt', 'yuv420p', file])
    sql(`insert into categories (name) values ('テスト映画');
         insert into tags (name) values ('テストタグ');
         insert into videos (path, title, status) values ('${file}', 'シード動画', 'active');`)
    await browser.refresh()

    await waitRect('[aria-label="シード動画"][tabindex="0"]', 20000)
    await browser.pause(500)
    // カードで Shift+Enter を押すと再生される
    await browser.execute(() => (document.querySelector('[aria-label="シード動画"][tabindex="0"]') as HTMLElement).focus())
    await browser
      .action('key')
      .down('\uE008').down('\uE007').up('\uE007').up('\uE008')
      .perform()
    // ミニプレイヤー (中サイズ) にする。ここは確かめたい操作ではないので JS で押す
    const jsClick = (sel: string) => browser.execute((q) => (document.querySelector(q) as HTMLElement).click(), sel)
    await waitRect('button[aria-label="ミニプレイヤーに切替"]', 15000)
    await browser.pause(1500)
    await jsClick('button[aria-label="ミニプレイヤーに切替"]')
    await browser.pause(1500)
    // 大きさは前回の設定が残るので、小さいときだけ中サイズにする
    if (await rectOf('button[aria-label="中サイズにする (評価・カテゴリ・タグを編集)"]')) {
      await jsClick('button[aria-label="中サイズにする (評価・カテゴリ・タグを編集)"]')
    }
    await browser.pause(2000)

    const catInput = await waitRect('input[aria-label="カテゴリを選択"]', 10000)
    await slowClickAt(catInput.x, catInput.y, 50)
    await browser.waitUntil(async () => (await optionRect('テスト映画')) !== null, { timeout: 5000 })
    const cat = (await optionRect('テスト映画'))!
    await slowClickAt(cat.x, cat.y, 400)
    await browser.pause(800)
    expect(sql(`select c.name from videos v join categories c on c.id = v.category_id`)).toBe('テスト映画')

    // ここでウィンドウが OS の前面から外れることがあり (document.hasFocus() が false)、入力欄を押しても届かない。
    // 確かめたいのは候補の行のクリックなので、入力欄へのフォーカスは JS で行う
    await waitRect('input[placeholder="タグを検索 / 新規作成..."]', 5000)
    await browser.execute(() => (document.querySelector('input[placeholder="タグを検索 / 新規作成..."]') as HTMLInputElement).focus())
    await browser.waitUntil(async () => (await optionRect('テストタグ')) !== null, { timeout: 5000 })
    const tag = (await optionRect('テストタグ'))!
    await slowClickAt(tag.x, tag.y, 400)
    await browser.pause(800)
    await shot('organizer-3-tag-picked')
    expect(sql(`select t.name from video_tags vt join tags t on t.id = vt.tag_id`)).toBe('テストタグ')
    // 選んだら候補の一覧は閉じる
    expect(await rectOf('[role=listbox]')).toBeNull()
  })
})
