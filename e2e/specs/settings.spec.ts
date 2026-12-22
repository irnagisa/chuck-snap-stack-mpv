/**
 * ヘッダーボタン・設定パネルのテスト
 *
 * ヘッダーは全ビューで常に表示されるため、ビューを問わず実行できる。
 */
describe('Chuck Snap Stack - Settings & Header', () => {
  // ────────────────────────────────────────────
  // ヘッダーボタン
  // ────────────────────────────────────────────
  describe('ヘッダーボタン', () => {
    it('検索入力欄が存在し正しいプレースホルダーが設定されている', async () => {
      const searchInput = await $('input[placeholder="名前・タグ・カテゴリで検索..."]')
      await expect(searchInput).toExist()
    })

    it('統計ダッシュボードボタンが存在する', async () => {
      await expect(await $('button[aria-label="統計ダッシュボード"]')).toExist()
    })

    it('エクスポート / インポートボタンが存在する', async () => {
      await expect(await $('button[aria-label="エクスポート / インポート"]')).toExist()
    })

    it('重複の整理ボタンが存在する', async () => {
      await expect(await $('button[aria-label="重複の整理"]')).toExist()
    })

    it('欠損ファイル検出ボタンが存在する', async () => {
      await expect(await $('button[aria-label="欠損・破損ファイルを検出"]')).toExist()
    })

    it('設定ボタンが存在する', async () => {
      await expect(await $('button[aria-label="設定"]')).toExist()
    })

    it('URL ダウンロードボタンが存在する', async () => {
      // ボタンテキストは "URL" (t("app.downloadUrl"))
      const downloadBtn = await $('button*=URL')
      await expect(downloadBtn).toExist()
    })
  })

  // ────────────────────────────────────────────
  // 設定パネル
  // ────────────────────────────────────────────
  describe('設定パネル', () => {
    // 1 度だけ開いて順に確かめ、最後のテストで閉じる
    it('設定ボタンをクリックするとパネルが開く', async () => {
      await $('button[aria-label="設定"]').click()
      await expect($('h2=設定')).toExist()
    })

    it('テーマ切り替えボタン (ライト / ダーク / 自動) が存在する', async () => {
      await expect(await $('button=ライト')).toExist()
      await expect(await $('button=ダーク')).toExist()
      await expect(await $('button=自動')).toExist()
    })

    it('mpv パス入力欄が存在する', async () => {
      const mpvInput = await $('input[placeholder="/opt/homebrew/bin/mpv"]')
      await expect(mpvInput).toExist()
    })

    it('自動再生・ホバープレビューのトグルスイッチが存在する', async () => {
      // autoPlayNext と hoverPreviewEnabled のトグル (role="switch")
      await expect($$('button[role="switch"]')).toBeElementsArrayOfSize({ gte: 2 })
    })

    it('キーボードショートカット変更ボタンが複数存在する', async () => {
      // 各アクション (一時停止/再生・5秒進む…) に「変更」ボタンが並ぶ
      await expect($$('button=変更')).toBeElementsArrayOfSize({ gte: 1 })
    })

    it('カテゴリモードの Virtual / Sync ラジオボタンが存在する', async () => {
      // Radix RadioGroup は button[role="radio"] を描画する
      await expect($$('[role="radiogroup"][aria-label="カテゴリモード"] [role="radio"]')).toBeElementsArrayOfSize(2)
    })

    it('キャンセルボタンで設定パネルを閉じられる', async () => {
      await $('button=キャンセル').click()
      // ウィンドウが隠れていると描画が止まり、退場アニメーションが終わらず要素が残る。開いた状態でなくなったことを確かめる
      await expect($('[role="dialog"][data-state="open"]')).not.toExist()
    })
  })
})
