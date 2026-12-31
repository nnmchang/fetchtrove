import { expect, test } from '@playwright/test'

// E2Eのサーバーはプラグイン無しで起動する(playwright.config.ts参照)。GitHubへは接続せず、
// 導入の成功はサーバー側の結合テスト(crates/fetchtrove/tests/wasm_plugins.rs)で確かめる。

test('プラグインが無くても、プラグイン画面を開いて追加できる', async ({ page }) => {
  await page.goto('/admin/plugins')
  await expect(page.getByText('プラグインはまだありません。')).toBeVisible()
  const card = page.getByTestId('plugin-install')

  await card.getByLabel('プラグインのファイルを選択').setInputFiles({
    name: 'broken.wasm',
    mimeType: 'application/wasm',
    buffer: Buffer.from('not wasm'),
  })
  await expect(card.getByText(/プラグインをコンパイルできません/)).toBeVisible()
})

test('リポジトリからの導入は、確認してから始める', async ({ page }) => {
  await page.goto('/admin/plugins')
  const card = page.getByTestId('plugin-install')
  await card.getByLabel('GitHubリポジトリから導入').fill('not a repo')

  const messages: string[] = []
  page.once('dialog', (dialog) => {
    messages.push(dialog.message())
    void dialog.dismiss()
  })
  const submit = card.locator('form').getByRole('button', { name: '導入する' })
  await submit.click()
  expect(messages[0]).toContain('信頼できる作者')

  page.once('dialog', (dialog) => void dialog.accept())
  await submit.click()
  await expect(card.getByText('GitHubのリポジトリを「所有者/名前」かURLで指定してください')).toBeVisible()
})

test('複数のプラグインが入ったリポジトリからは、選んだものだけを導入する', async ({ page }) => {
  await page.route('**/api/admin/plugin-releases?*', (route) =>
    route.fulfill({ json: { version: 'v2', assets: ['scraper_a.wasm', 'scraper_b.wasm', 'scraper_c.wasm'] } }),
  )
  const requests: unknown[] = []
  await page.route('**/api/admin/plugin-installs', (route) => {
    const body = route.request().postDataJSON()
    requests.push(body)
    return route.fulfill({ json: { name: body.asset.replace(/scraper_|\.wasm/g, ''), version: 'v2' } })
  })
  page.on('dialog', (dialog) => void dialog.accept())

  await page.goto('/admin/plugins')
  const card = page.getByTestId('plugin-install')
  await card.getByLabel('GitHubリポジトリから導入').fill('alice/plugins')
  await card.getByRole('button', { name: '導入する', exact: true }).click()
  const choice = page.getByTestId('plugin-choice')
  await expect(choice.getByRole('checkbox', { checked: true })).toHaveCount(3)
  await choice.getByLabel('scraper_b.wasm').uncheck()
  await choice.getByRole('button', { name: '選んだ2件を導入する' }).click()

  await expect(card.getByText('a v2、c v2 を導入しました。すぐに使えます。')).toBeVisible()
  await expect(choice).toHaveCount(0)
  expect(requests).toEqual([
    { repo: 'alice/plugins', asset: 'scraper_a.wasm', replace: false },
    { repo: 'alice/plugins', asset: 'scraper_c.wasm', replace: false },
  ])
})

test('GitHubのアクセストークンを登録・削除でき、内容は表示されない', async ({ page }) => {
  await page.goto('/admin/plugins')
  const card = page.getByTestId('github-token')
  await card.getByLabel('GitHubのアクセストークン').fill('ghp_test')
  await card.getByRole('button', { name: '登録する' }).click()
  await expect(card.getByText('登録済み')).toBeVisible()
  await page.reload()
  await expect(card.getByText('登録済み')).toBeVisible()
  await expect(card.getByLabel('GitHubのアクセストークン')).toHaveValue('')
  await card.getByRole('button', { name: '削除' }).click()
  await expect(card.getByText('未登録')).toBeVisible()
})

test('プラグインが無くても、保存済みの作品の取得元がサイドバーに出る', async ({ page }) => {
  await page.route('**/api/sites', (route) => route.fulfill({ json: [] }))
  await page.route('**/api/library/facets*', (route) =>
    route.fulfill({ json: { tags: [], authors: [], sourceGroups: [{ host: 'saved.example', label: 'Saved' }] } }),
  )
  await page.goto('/library')
  await expect(page.getByRole('link', { name: 'Saved', exact: true })).toHaveAttribute('href', /saved\.example/)
})
