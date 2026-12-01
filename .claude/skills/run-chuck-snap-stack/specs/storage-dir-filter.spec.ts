// 整理画面の整理候補を監視フォルダで絞る。
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/storage-dir-filter.spec.ts
import { execFileSync } from 'child_process'
import { realpathSync } from 'fs'
import { OUT, TEST_DB, assertIsolated, clickAt, dialogCount, openTool, rectOf, shot } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const rows = () =>
  browser.execute(() => [...document.querySelectorAll('[role=dialog] [class*=panel] label')].map((l) => l.textContent?.trim()))

describe('storage dir filter', () => {
  it('limits cleanup candidates to the chosen folder', async () => {
    await assertIsolated()

    // 画面は監視フォルダを実パスにして持つ (/tmp → /private/tmp) ので、DB にも実パスで入れる
    execFileSync('mkdir', ['-p', `${OUT}/dirA`, `${OUT}/dirB`])
    const root = realpathSync(OUT)
    const a = `${root}/dirA`
    const b = `${root}/dirB`
    for (const [p, n] of [[`${a}/a1.mp4`, 3000000], [`${a}/a2.mp4`, 2000000], [`${b}/b1.mp4`, 4000000]] as const) {
      execFileSync('sh', ['-c', `head -c ${n} /dev/zero > ${p}`])
    }
    sql(`insert into watch_dirs (path) values ('${a}'), ('${b}');
         insert into videos (path, title, status, file_size) values
           ('${a}/a1.mp4', 'A1', 'active', 3000000),
           ('${a}/a2.mp4', 'A2', 'active', 2000000),
           ('${b}/b1.mp4', 'B1', 'active', 4000000);`)
    await browser.refresh()
    await browser.pause(3000)

    await openTool('ストレージ整理')
    await browser.waitUntil(async () => (await dialogCount()) > 0, { timeout: 20000 })
    await browser.waitUntil(async () => (await rectOf('[role=dialog] [role=combobox]')) !== null, { timeout: 30000 })
    await browser.pause(1500)
    console.log('ALL:', JSON.stringify(await rows()))
    await browser.execute(() => document.querySelector('[role=combobox]')?.scrollIntoView({ block: 'center' }))
    await browser.pause(300)
    await shot('dir-1-all')

    // Radix Select は座標のクリックでは開かないことがあるので、キーボードで開く
    await browser.execute(() => (document.querySelector('[role=dialog] [role=combobox]') as HTMLElement).focus())
    await browser.keys(['Enter'])
    await browser.pause(600)
    await shot('dir-2-open')
    const opt = await browser.execute(() => {
      const el = [...document.querySelectorAll('[role=option]')].find((o) => o.textContent?.trim() === 'dirA')
      if (!el) return null
      const r = el.getBoundingClientRect()
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
    })
    if (!opt) throw new Error('option not found')
    await clickAt(opt.x, opt.y)
    await browser.pause(1500)
    console.log('DIR A:', JSON.stringify(await rows()))
    await shot('dir-3-filtered')
  })
})
