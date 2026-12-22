import { join, dirname } from 'path'
import { fileURLToPath } from 'url'

const __dirname = dirname(fileURLToPath(import.meta.url))
const binaryPath = join(__dirname, '../src-tauri/target/debug/chuck-snap-stack')

export const config: WebdriverIO.Config = {
  runner: 'local',
  specs: [join(__dirname, 'specs/**/*.spec.ts')],
  maxInstances: 1,
  capabilities: [{}],
  logLevel: 'warn',
  bail: 0,
  waitforTimeout: 10000,
  connectionRetryTimeout: 120000,
  connectionRetryCount: 3,
  services: [['tauri', { appBinaryPath: binaryPath, driverProvider: 'embedded' }]],
  // tauri-service は要素を探すたびに前面のウィンドウをアプリに問い合わせる。このアプリでは応えられず
  // (withGlobalTauri off) 毎回 5 秒待つ。ウィンドウを明示的に選ぶと問い合わせをやめるので、始めに一度選んでおく
  beforeSuite: async () => {
    await browser.switchToWindow(await browser.getWindowHandle())
  },
  framework: 'mocha',
  reporters: ['spec'],
  mochaOpts: {
    ui: 'bdd',
    timeout: 60000,
  },
}
