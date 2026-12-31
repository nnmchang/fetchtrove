import { expect, test } from '@playwright/test'

// 動画を含む作品(作品フォルダ `e2e/fixtures/output/Test Video Gamma/`)の表示。
// 中身はサムネイル(000.jpg)と3秒のwebm動画(001.webm)。

test('動画作品は一覧で「動画」と表示され、is: で種別を絞り込める', async ({ page }) => {
  await page.goto('/library')
  const card = page.getByRole('button', { name: /Test Video Gamma/ })
  await expect(card).toBeVisible()
  await expect(card.getByLabel('動画')).toBeVisible()
  await expect(card.getByText('動画', { exact: true })).toBeVisible()

  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('is:video')
  await page.keyboard.press('Enter')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).not.toBeVisible()
})

test('動画作品は単ページ・左→右で動画のページから開き、部分取得で再生・シークできる', async ({ page }) => {
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Video Gamma/ }).click()

  // ブラウザは動画を`Range`付きで要求し、サーバーは206(部分応答)で返す。
  const partial = page.waitForResponse(
    (res) => res.url().includes('/api/work/page') && res.status() === 206,
  )
  await page.getByText('ビューアを開く', { exact: true }).click()
  await expect(page).toHaveURL(/\/viewer\?path=/)

  const video = page.locator('video')
  await expect(video).toBeVisible()
  await expect(page.getByText('2 / 2', { exact: true })).toBeVisible()
  // デスクトップ表示のボタンは文字ラベルを持つ(`title`はスマホ幅のアイコンだけの表示で付く)。
  await expect(page.getByRole('button', { name: '単ページ' })).toHaveCSS('background-image', /linear-gradient/)
  await expect(page.locator('select').first()).toHaveValue('ltr')
  const response = await partial
  expect(response.headers()['content-range']).toMatch(/^bytes \d+-\d+\/\d+$/)

  const result = await video.evaluate(async (v: HTMLVideoElement) => {
    v.muted = true
    await v.play()
    v.currentTime = 2
    await new Promise((resolve) => v.addEventListener('seeked', resolve, { once: true }))
    return { currentTime: v.currentTime, error: v.error?.code ?? null }
  })
  expect(result.error).toBeNull()
  expect(result.currentTime).toBeGreaterThanOrEqual(1.9)
})
