// ホームを開いたとき、隠したライブラリ (.parked) がホームの上に描かれないこと。
// content-visibility に対応していない WebKit (macOS 14 / Safari 17) で隠せていなかった
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/kept-view-home.spec.ts
import { assertIsolated, shot, waitRect } from '../helpers'

describe('kept view', () => {
  it('hides the parked library behind the home view', async () => {
    await assertIsolated()
    await browser.execute(() => {
      const tab = [...document.querySelectorAll('button, [role=radio], [role=tab]')].find((b) => b.textContent?.trim() === 'ライブラリ') as HTMLElement
      tab.click()
    })
    await browser.pause(800)
    await browser.execute(() => {
      const tab = [...document.querySelectorAll('button, [role=radio], [role=tab]')].find((b) => b.textContent?.trim() === 'ホーム') as HTMLElement
      tab.click()
    })
    await browser.pause(1500)
    await waitRect('[class*="parked"]', 5000)
    const r = await browser.execute(() => {
      const parked = document.querySelector('[class*="parked"]') as HTMLElement
      const top = document.elementFromPoint(window.innerWidth / 2, window.innerHeight / 2)
      return { visibility: getComputedStyle(parked).visibility, centerInParked: parked.contains(top) }
    })
    console.log('KEPT', JSON.stringify(r))
    await shot('kept-view-home')
    expect(r.visibility).toBe('hidden')
    expect(r.centerInParked).toBe(false)
  })
})
