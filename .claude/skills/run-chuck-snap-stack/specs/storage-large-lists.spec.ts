// 整理画面の長い一覧 (重複 200 グループ・高ビットレート) が固まらず、選択と切り替えができること。
// 実際のファイルは無い項目を DB に入れて確かめる (ffprobe は失敗し、一覧だけが出る)
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/storage-large-lists.spec.ts
import { execFileSync } from 'child_process'
import { TEST_DB, assertIsolated, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const jsClick = (sel: string) => browser.execute((q) => (document.querySelector(q) as HTMLElement).click(), sel)
const pickKind = (label: string) =>
  browser.execute((t) => {
    ;([...document.querySelectorAll('[role=dialog] [role=radio]')].find((b) => b.textContent?.includes(t)) as HTMLElement).click()
  }, label)
const rows = () => browser.execute(() => document.querySelectorAll('[role=dialog] label [role=checkbox]').length)
/** 1 行を選んで画面に反映されるまでの時間 (ms)。5 回の中央値 */
const toggleMs = () =>
  browser.execute(async () => {
    const times: number[] = []
    for (let i = 0; i < 5; i++) {
      const box = document.querySelectorAll('[role=dialog] label [role=checkbox]')[3 + i] as HTMLElement
      const start = performance.now()
      box.click()
      while (box.getAttribute('data-state') !== 'checked' && performance.now() - start < 2000) await Promise.resolve()
      void document.body.offsetHeight
      times.push(performance.now() - start)
      await new Promise((r) => setTimeout(r, 50))
    }
    return Math.round(times.sort((a, b) => a - b)[2])
  })

describe('storage large lists', () => {
  it('stays responsive with 200 duplicate groups', async () => {
    await assertIsolated()
    // 4 件ずつ同じ pHash。長さをグループごとに変えて別のグループにする
    sql(`with recursive n(i) as (select 0 union all select i + 1 from n where i < 999)
         insert into videos (path, title, status, file_size, duration)
           select '/nonexistent/v' || i || '.mp4', '動画' || i, 'active', 2000000000 + i, 100 + (i / 4) * 10 from n;
         insert into media_phash (video_id, phash)
           select id, 81985529216486895 + ((id - 1) / 4) * 1000003 from videos;`)
    await browser.refresh()
    await browser.pause(3000)
    await waitRect('button[aria-label="重複の整理"]', 20000)
    await jsClick('button[aria-label="重複の整理"]')
    await waitRect('[role=dialog] label [role=checkbox]', 20000)
    await browser.pause(1500)
    console.log('DUP rows:', await rows(), 'toggle ms:', await toggleMs())
    await shot('large-1-duplicates')
    expect(await rows()).toBeGreaterThan(500)

    await pickKind('高ビットレート')
    await browser.pause(2500)
    console.log('BITRATE rows:', await rows(), 'toggle ms:', await toggleMs())
    await shot('large-2-bitrate')
    expect(await rows()).toBeGreaterThan(100)

    // 一覧の端まで送っても行が描かれる (content-visibility)
    await browser.execute(() => {
      const all = document.querySelectorAll('[role=dialog] label [role=checkbox]')
      all[all.length - 1].scrollIntoView({ block: 'end' })
    })
    await browser.pause(800)
    await shot('large-3-bitrate-end')

    await pickKind('重複')
    await browser.pause(1500)
    expect(await rows()).toBeGreaterThan(500)
  })
})
