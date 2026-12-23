// 重複のプレビューで、縦長の動画 (音声なしの短いものが多い) でも再生のコントロールが出ること。
// コントロールは画面に写るだけで DOM から見えないので、video の大きさが映像の縦横比になっているかを出してスクリーンショットで見る
//   .claude/skills/run-chuck-snap-stack/driver.sh run .claude/skills/run-chuck-snap-stack/specs/dup-preview-controls.spec.ts
import { execFileSync } from 'child_process'
import { mkdirSync } from 'fs'
import { homedir } from 'os'
import { TEST_DB, assertIsolated, shot, waitRect } from '../helpers'

const sql = (q: string) => execFileSync('sqlite3', [TEST_DB, q]).toString().trim()
const jsClick = (sel: string) => browser.execute((q) => (document.querySelector(q) as HTMLElement).click(), sel)
const state = () =>
  browser.execute(() => {
    const ds = document.querySelectorAll('[role=dialog]'); const v = ds[ds.length - 1]?.querySelector('video') as HTMLVideoElement | null
    if (!v) return { dialogs: ds.length, text: ds[ds.length - 1]?.textContent?.slice(0, 300) }
    return { src: decodeURIComponent(v.src).split('/').pop(), dialogs: ds.length, controls: v.controls, w: v.videoWidth, paused: v.paused, muted: v.muted, t: v.currentTime,
      audio: (v as any).audioTracks?.length, video: (v as any).videoTracks?.length, err: v.error?.code ?? null }
  })

describe('duplicate preview controls', () => {
  it('shows controls for videos without audio', async () => {
    await assertIsolated()
    const root = `${homedir()}/Library/Caches/com.irnagisa.chuck-snap-stack.e2etest/media`
    mkdirSync(root, { recursive: true })
    const ff = (args: string[]) => execFileSync('ffmpeg', ['-y', '-loglevel', 'error', ...args])
    ff(['-f', 'lavfi', '-i', 'testsrc=size=640x360:rate=15', '-t', '30', '-pix_fmt', 'yuv420p', `${root}/na1.mp4`])
    ff(['-f', 'lavfi', '-i', 'testsrc2=size=640x360:rate=15', '-f', 'lavfi', '-i', 'sine', '-t', '30', '-pix_fmt', 'yuv420p', '-shortest', `${root}/wa1.mp4`])
    execFileSync('cp', [`${root}/na1.mp4`, `${root}/na2.mp4`])
    execFileSync('cp', [`${root}/wa1.mp4`, `${root}/wa2.mp4`])
    const sz = (f: string) => execFileSync('stat', ['-f', '%z', `${root}/${f}`]).toString().trim()
    sql(`insert into watch_dirs (path) values ('${root}');
         insert into videos (path, title, status, file_size, duration, has_audio) values
           ('${root}/na1.mp4', '無音1', 'active', ${sz('na1.mp4')}, 30, 0), ('${root}/na2.mp4', '無音2', 'active', ${sz('na2.mp4')}, 30, 0),
           ('${root}/wa1.mp4', '有音1', 'active', ${sz('wa1.mp4')}, 30, 1), ('${root}/wa2.mp4', '有音2', 'active', ${sz('wa2.mp4')}, 30, 1);`)
    // REAL_FILES に 1 行 1 パスのファイルを渡すと、その実ファイルの複製でも確かめる
    const names = process.env.ONLY_REAL ? [] : ['有音2', '無音2']
    if (process.env.REAL_FILES) {
      const files = require('fs').readFileSync(process.env.REAL_FILES, 'utf8').trim().split('\n').map((l: string) => l.split('|')[0])
      files.forEach((f: string, i: number) => {
        const ext = f.split('.').pop()
        execFileSync('cp', [f, `${root}/r${i}a.${ext}`]); execFileSync('cp', [f, `${root}/r${i}b.${ext}`])
        const s1 = sz(`r${i}a.${ext}`)
        sql(`insert into videos (path, title, status, file_size, duration, has_audio) values
          ('${root}/r${i}a.${ext}', '実${i}a', 'active', ${s1}, 10, 0), ('${root}/r${i}b.${ext}', '実${i}b', 'active', ${s1}, 10, 0);`)
        names.push(`実${i}b`)
      })
    }
    for (const name of names) {
      await browser.refresh()
      await browser.pause(2500)
      await waitRect('button[aria-label="重複の整理"]', 20000)
      await jsClick('button[aria-label="重複の整理"]')
      await waitRect(`button[aria-label="${name} をプレビュー"]`, 30000)
      await browser.pause(1000)
      await jsClick(`button[aria-label="${name} をプレビュー"]`)
      await browser.pause(2500)
      console.log(name, JSON.stringify(await state()), await browser.execute(() => { const v = [...document.querySelectorAll('[role=dialog] video')].pop() as HTMLVideoElement | undefined; if (!v) return null; const r = v.getBoundingClientRect(); return [Math.round(r.width), Math.round(r.height), v.style.getPropertyValue('--aspect')] }))
      await browser.pause(2000)
      await shot(`dupctl-${name}`)
    }
  })
})
