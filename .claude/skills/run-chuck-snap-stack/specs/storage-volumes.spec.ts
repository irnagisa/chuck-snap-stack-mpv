// 整理画面の「ドライブ別」と、種別・拡張子の内訳のドライブ切り替え。
// 内蔵ドライブ・ディスクイメージ (/Volumes/CSSTestDrive) ・外したドライブのファイルをテスト用 DB に入れて見る。
// 先にディスクイメージをマウントしておく:
//   hdiutil create -size 64m -fs APFS -volname CSSTestDrive <dmg> && hdiutil attach <dmg>
//   mkdir -p /Volumes/CSSTestDrive/media && head -c 20000000 /dev/zero > /Volumes/CSSTestDrive/media/clip.mkv
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/storage-volumes.spec.ts
import { execFileSync } from 'child_process'
import { OUT, TEST_DB, assertIsolated, clickAt, dialogCount, openTool, rectOf, shot } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()

describe('storage by drive', () => {
  it('shows each drive and switches the breakdown', async () => {
    await assertIsolated()

    execFileSync('mkdir', ['-p', OUT])
    const local = `${OUT}/local.mp4`
    execFileSync('sh', ['-c', `head -c 5000000 /dev/zero > ${local}`])
    sql(`insert into videos (path, title, status, file_size) values
           ('${local}', 'ローカル', 'active', 5000000),
           ('/Volumes/CSSTestDrive/media/clip.mkv', '外付け', 'active', 20000000),
           ('/Volumes/CSSGoneDrive/old.mp4', '外したドライブ', 'active', 7000000);`)
    await browser.refresh()
    await browser.pause(3000)

    await openTool('ストレージ整理')
    await browser.waitUntil(async () => (await dialogCount()) > 0, { timeout: 20000 })
    await browser.waitUntil(async () => (await rectOf('[role=dialog] h3')) !== null, { timeout: 30000 })
    await browser.pause(1000)

    const drives = await browser.execute(() =>
      [...document.querySelectorAll('[role=dialog] li[class*=volume_]')].map((li) => li.textContent),
    )
    console.log('DRIVES:', JSON.stringify(drives))
    await shot('storage-volumes-1-all')

    // 内訳をディスクイメージだけにする
    const pos = await browser.execute(() => {
      const el = [...document.querySelectorAll('[role=dialog] button')].find((b) => b.textContent?.trim() === 'CSSTestDrive')
      if (!el) return null
      const r = el.getBoundingClientRect()
      return { x: r.x + r.width / 2, y: r.y + r.height / 2 }
    })
    if (!pos) throw new Error('drive switch not found')
    await clickAt(pos.x, pos.y)
    await browser.pause(800)
    const bars = await browser.execute(() =>
      [...document.querySelectorAll('[role=dialog] [class*=barRow]')].map((r) => r.textContent),
    )
    console.log('BARS:', JSON.stringify(bars))
    await shot('storage-volumes-2-drive')
  })
})
