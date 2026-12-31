import { expect, test } from '@playwright/test'

// 一覧の条件を変えてから結果が届くまで、取り直し中であることが分かること。
// フィクスチャの3件(library.spec.ts参照)を使う。

test('条件を変えてから結果が届くまで、進捗バーを出して前の一覧を薄くする', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()

  // タイトルで絞り込んだ一覧の応答を、テスト側で止めておく。
  let release!: () => void
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  await page.route(/\/api\/library\?.*q=Alpha/, async (route) => {
    await released
    await route.fallback()
  })
  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('Alpha')

  const progress = page.getByRole('progressbar', { name: '一覧を読み込み中' })
  const list = page.locator('div[aria-busy]').filter({ has: page.getByRole('button', { name: /Test Comic Beta/ }) })
  await expect(progress).toBeVisible()
  await expect(list).toHaveAttribute('aria-busy', 'true')
  await expect(list).toHaveCSS('opacity', '0.5')

  release()
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(progress).toHaveCount(0)
  await expect(page.locator('div[aria-busy="false"]')).toHaveCSS('opacity', '1')
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).toHaveCount(0)
})
