// 整理画面を開いた直後と集計後で、各項目の位置がどれだけ動くか (前回の集計を先に出す・枠を先に出す)。
// 1 回目は前回の集計が無い (枠と — だけ)、2 回目は localStorage の前回の集計から出る。
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/storage-layout-shift.spec.ts
import { execFileSync } from 'child_process'
import { OUT, TEST_DB, assertIsolated, clickAt, dialogCount, rectOf, shot } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()

/** ツールボタンを押し、その直後から 3 秒間、見出しの位置とタイルの値を毎フレーム記録する */
async function openAndSample(label: string) {
  const btn = await rectOf(`button[aria-label="${label}"]`)
  if (!btn) throw new Error('tool button not found')
  await browser.execute(() => {
    const w = window as unknown as { __samples: unknown[] }
    w.__samples = []
    const start = performance.now()
    const tick = () => {
      const t = Math.round(performance.now() - start)
      const dialog = document.querySelector('[role=dialog]')
      if (dialog) {
        const heads = [...dialog.querySelectorAll('h3')].map((h) => `${h.textContent}@${Math.round(h.getBoundingClientRect().top)}`)
        const tiles = [...dialog.querySelectorAll('[class*=tileValue]')].map((v) => v.textContent)
        const stale = dialog.querySelector('[data-stale]') !== null
        w.__samples.push({ t, stale, tiles: tiles.join(' | '), heads: heads.join(', ') })
      }
      if (t < 3000) requestAnimationFrame(tick)
    }
    requestAnimationFrame(tick)
  })
  await clickAt(btn.x, btn.y)
  await browser.pause(3500)
  const samples = (await browser.execute(() => (window as unknown as { __samples: unknown[] }).__samples)) as {
    t: number
    stale: boolean
    tiles: string
    heads: string
  }[]
  // 変わったフレームだけ出す
  let prev = ''
  for (const s of samples) {
    const key = `${s.stale}|${s.tiles}|${s.heads}`
    if (key !== prev) console.log(`[${label}] t=${s.t}ms stale=${s.stale}\n  tiles: ${s.tiles}\n  heads: ${s.heads}`)
    prev = key
  }
}

describe('storage layout shift', () => {
  it('keeps the layout while loading', async () => {
    await assertIsolated()

    execFileSync('mkdir', ['-p', OUT])
    const local = `${OUT}/local.mp4`
    execFileSync('sh', ['-c', `head -c 5000000 /dev/zero > ${local}`])
    sql(`insert into videos (path, title, status, file_size) values ('${local}', 'ローカル', 'active', 5000000);`)
    await browser.refresh()
    await browser.pause(3000)

    console.log('=== 1 回目 (前回の集計なし) ===')
    await openAndSample('ストレージ整理')
    await shot('shift-1-loaded')

    // 閉じる
    const close = await rectOf('[role=dialog] button[aria-label="閉じる"]')
    if (!close) throw new Error('close button not found')
    await clickAt(close.x, close.y)
    await browser.waitUntil(async () => (await dialogCount()) === 0, { timeout: 5000 })
    await browser.pause(500)

    console.log('=== 2 回目 (前回の集計あり) ===')
    await openAndSample('ストレージ整理')
    await shot('shift-2-loaded')
  })
})
