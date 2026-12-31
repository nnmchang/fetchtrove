import { expect, test } from '@playwright/test'

// フィクスチャ(e2e/fixtures/output)には以下の3件を用意している:
//   - Test Comic Alpha.cbz (2ページ, タグ: e2e, alpha)
//   - Test Comic Beta.cbz  (1ページ, タグ: e2e, beta)
//   - Test Video Gamma/    (作品フォルダ。サムネイル+webm動画, タグ: e2e, video。video.spec.ts参照)

test.beforeEach(async ({ page }) => {
  await page.goto('/library')
})

test('ライブラリ一覧にフィクスチャの3件が表示される', async ({ page }) => {
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Video Gamma/ })).toBeVisible()
  await expect(page.getByText('3 / 3件')).toBeVisible()
})

test('タイトル検索で1件に絞り込める', async ({ page }) => {
  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('Alpha')

  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).not.toBeVisible()
  await expect(page.getByText('1 / 1件')).toBeVisible()
})

test('tag: でタグを指定して1件に絞り込める(候補から補完できる)', async ({ page }) => {
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('tag:be')
  await expect(page.getByRole('option', { name: 'beta' })).toBeVisible()
  await page.keyboard.press('Enter')

  await expect(search).toHaveValue('tag:beta ')
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).not.toBeVisible()
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByTestId('search-term-chip')).toHaveText(/タグ:\s*beta/)
})

test('検索語の各語がチップで表示され、×でその語だけ外せる', async ({ page }) => {
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('title:Comic -tag:beta')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()

  const chips = page.getByTestId('search-term-chip')
  await expect(chips).toHaveCount(2)
  await expect(chips.nth(0)).toHaveText(/タイトル:\s*Comic/)
  await expect(chips.nth(1)).toHaveText(/除外 タグ:\s*beta/)

  await page.getByRole('button', { name: '除外 タグ「beta」の条件を削除' }).click()
  await expect(search).toHaveValue('title:Comic')
  await expect(page.getByText('2 / 2件')).toBeVisible()
})

test('has: で動画を含む作品に絞り込める(値を候補から補完できる)', async ({ page }) => {
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('has:vi')
  await page.getByRole('option', { name: 'video(動画を含む)' }).click()

  await expect(search).toHaveValue('has:video ')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Video Gamma/ })).toBeVisible()
  await expect(page.getByTestId('search-term-chip')).toHaveText(/状態:\s*動画を含む/)

  await search.fill('-has:video')
  await expect(page.getByText('2 / 2件')).toBeVisible()
  await expect(page.getByTestId('search-term-chip')).toHaveText(/除外 状態:\s*動画を含む/)
})

test('source: で取得元に絞り込める(取得元を候補から補完できる)', async ({ page }) => {
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('source:invalid')
  await expect(page.getByText('2 / 2件')).toBeVisible()
  await expect(page.getByTestId('search-term-chip')).toHaveText(/取得元:\s*invalid/)

  await search.fill('source:=example.c')
  await page.getByRole('option', { name: 'example.com' }).click()
  await expect(search).toHaveValue('source:=example.com ')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Video Gamma/ })).toBeVisible()
})

test('項目名の無い語では項目名・タグを候補に出し、Enterは入力どおりに検索する', async ({ page }) => {
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('so')
  await expect(page.getByRole('option', { name: /^source:/ })).toBeVisible()
  await page.keyboard.press('Tab')
  await expect(search).toHaveValue('source:')
  // 項目名を書き込んだ後は、そのまま取得元の値の候補になる。
  await expect(page.getByRole('option', { name: 'example.com' })).toBeVisible()

  // 候補を選ばずにEnterなら、書いた語のまま検索する。
  await search.fill('be')
  await expect(page.getByRole('option', { name: /^beta/ })).toBeVisible()
  await page.keyboard.press('Enter')
  await expect(search).toHaveValue('be')

  // タグには作品数を添え、作品の多い順に出す(e2eタグはフィクスチャ3件すべてにある)。
  await search.fill('tag:')
  await expect(page.getByRole('option').first()).toHaveText(/^e2e.*3$/)

  // ↓で選んでEnterなら、tag:の語として書き込む。
  await search.fill('bet')
  await page.keyboard.press('ArrowDown')
  await page.keyboard.press('Enter')
  await expect(search).toHaveValue('tag:beta ')
  await expect(page.getByText('1 / 1件')).toBeVisible()
})

test('サムネイル画像が読み込める', async ({ page }) => {
  // <img alt=""> は装飾扱いでアクセシビリティツリー上のroleを持たないため、
  // role="img" ではなくCSSロケーターでカード内の<img>を探す。
  const thumbnail = page.getByRole('button', { name: /Test Comic Alpha/ }).locator('img')
  await expect(thumbnail).toBeVisible()
  await expect(thumbnail).toHaveJSProperty('complete', true)
  const naturalWidth = await thumbnail.evaluate((img: HTMLImageElement) => img.naturalWidth)
  expect(naturalWidth).toBeGreaterThan(0)
})
