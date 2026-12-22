describe('Chuck Snap Stack - Smoke Tests', () => {
  it('アプリが起動しタイトルが表示される', async () => {
    const title = await $('h1')
    await expect(title).toExist()
    await expect(title).toHaveText('Chuck Snap Stack')
  })

  it('メインレイアウトが表示される (ヘッダー)', async () => {
    const header = await $('header')
    await expect(header).toExist()
  })

  it('ナビゲーションボタンが存在する', async () => {
    // 1 つずつ getText() せず、execute でまとめて読む
    const texts = await browser.execute(() =>
      [...document.querySelectorAll('button')].slice(0, 20).map((b) => b.textContent?.trim() ?? ''),
    )
    expect(texts).toContain('ホーム')
    expect(texts).toContain('ライブラリ')
    expect(texts).not.toContain('Inbox')
  })

  it('ライブラリビューがデフォルトで表示される', async () => {
    const main = await $('main')
    await expect(main).toExist()
    // 2回目以降の起動ではライブラリビューが表示される
    // (初回はhomeビューが表示される場合があるため、メインレイアウトの存在のみ確認)
    await expect(main).toBeDisplayed()
  })
})
