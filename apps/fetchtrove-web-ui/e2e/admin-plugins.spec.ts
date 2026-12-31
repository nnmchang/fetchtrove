import { expect, test, type Page } from '@playwright/test'

// E2Eのサーバーはプラグイン無しで起動する(playwright.config.ts参照)。GitHubへは接続せず、
// 導入の成功はサーバー側の結合テスト(crates/fetchtrove/tests/wasm_plugins.rs)で確かめる。

test('プラグインが無くても、プラグイン画面を開いて追加できる', async ({ page }) => {
  await page.goto('/admin/plugins')
  await expect(page.getByText('プラグインはまだありません。')).toBeVisible()
  await page.getByRole('button', { name: '追加', exact: true }).click()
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
  await page.getByRole('button', { name: '追加', exact: true }).click()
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
  await page.getByRole('button', { name: '追加', exact: true }).click()
  const card = page.getByTestId('plugin-install')
  await card.getByLabel('GitHubリポジトリから導入').fill('alice/plugins')
  await card.getByRole('button', { name: '導入する', exact: true }).click()
  const choice = page.getByTestId('plugin-choice')
  await expect(choice.getByRole('checkbox', { checked: true })).toHaveCount(3)
  await choice.getByLabel('scraper_b.wasm').uncheck()
  await choice.getByRole('button', { name: '選んだ2件を導入する' }).click()

  await expect(card).toHaveCount(0)
  await expect(page.getByText('a v2、c v2 を導入しました。すぐに使えます。')).toBeVisible()
  expect(requests).toEqual([
    { repo: 'alice/plugins', asset: 'scraper_a.wasm', replace: false },
    { repo: 'alice/plugins', asset: 'scraper_c.wasm', replace: false },
  ])
})

test('GitHubのアクセストークンを登録・削除でき、内容は表示されない', async ({ page }) => {
  await page.goto('/admin/plugins')
  const card = page.getByTestId('github-token')
  await card.getByRole('button', { name: '変更' }).click()
  await card.getByLabel('GitHubのアクセストークン').fill('ghp_test')
  await card.getByRole('button', { name: '登録する' }).click()
  await expect(card.getByText('登録済み')).toBeVisible()
  await page.reload()
  await expect(card.getByText('登録済み')).toBeVisible()
  await card.getByRole('button', { name: '変更' }).click()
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

const plugin = (name: string, patch: object = {}) => ({
  name,
  domains: [`${name}.example`],
  folderTemplate: null,
  creatorPage: null,
  libraryGrouping: null,
  installed: true,
  repo: 'alice/plugins',
  version: 'v1',
  asset: `${name}.wasm`,
  ...patch,
})

/** 導入済みのプラグインがある状態にする。返した配列を変えると、次の読み込みから反映される。 */
async function mockPlugins(page: Page) {
  const plugins = [
    plugin('alpha', { creatorPage: '/user/*' }),
    plugin('beta', { version: 'v2', folderTemplate: '{kind}/{author}', libraryGrouping: 'author' }),
    plugin('gamma', { repo: 'bob/gamma', domains: ['a-very-long-subdomain-name.gamma-comics-archive.example', 'gamma.example'] }),
    plugin('generic', { domains: ['*'], installed: false, repo: null, version: null, asset: null }),
  ]
  await page.route('**/api/admin/plugins', (route) =>
    route.fulfill({
      json: {
        plugins,
        defaultFolderTemplate: '<domain>/{author}',
        builtinFolderTemplate: '<domain>/{author}',
        folderTemplateVariables: [{ name: 'author', description: '作者名' }],
        loadErrors: [
          { path: '/data/installed-plugins/broken.wasm', message: '対応していない版です', installedName: 'broken', repo: 'alice/plugins', asset: 'broken.wasm' },
          { path: '/app/plugins/stray.wasm', message: '壊れています', installedName: null, repo: null, asset: null },
        ],
        hasGithubToken: false,
      },
    }),
  )
  return plugins
}

test('プラグインを表で見比べ、行を開いて設定を変えられる', async ({ page }) => {
  const plugins = await mockPlugins(page)
  const saved: unknown[] = []
  await page.route('**/api/admin/plugins/alpha', (route) => {
    const body = route.request().postDataJSON()
    saved.push(body)
    plugins[0].folderTemplate = body.folderTemplate
    return route.fulfill({ status: 204 })
  })
  await page.goto('/admin/plugins')

  const alpha = page.getByTestId('plugin-alpha')
  await expect(alpha).toContainText('alpha.example')
  await expect(alpha).toContainText('既定(クリエイター別)')
  await expect(page.getByTestId('plugin-beta')).toContainText('{kind}/{author}')
  await expect(page.getByTestId('plugin-beta')).toContainText('作者名でまとめる')
  await expect(page.getByTestId('plugin-generic')).toContainText('その他すべてのサイト')

  await page.getByRole('button', { name: 'betaの設定' }).click()
  await expect(page.getByLabel('betaの保存先')).toHaveValue('{kind}/{author}')
  await page.getByRole('button', { name: 'alphaの設定' }).click()
  await expect(page.getByLabel('betaの保存先')).toHaveCount(0)

  await page.getByLabel('alphaの保存先').fill('comics/{author}')
  await page.getByTestId('plugin-detail-alpha').getByRole('button', { name: '保存', exact: true }).click()
  await expect(alpha).toContainText('comics/{author}')
  expect(saved).toEqual([{ folderTemplate: 'comics/{author}' }])

  await page.getByRole('button', { name: 'genericの設定' }).click()
  const generic = page.getByTestId('plugin-detail-generic')
  await expect(generic.getByLabel('genericの保存先')).toBeVisible()
  await expect(generic.getByRole('button', { name: '削除' })).toHaveCount(0)
})

test('更新を確認し、新しい版があるプラグインを行から更新できる', async ({ page }) => {
  const plugins = await mockPlugins(page)
  const checked: (string | null)[] = []
  await page.route('**/api/admin/plugin-releases?*', (route) => {
    const repo = new URL(route.request().url()).searchParams.get('repo')
    checked.push(repo)
    return repo === 'bob/gamma'
      ? route.fulfill({ status: 502, body: 'GitHubの利用制限に達しました' })
      : route.fulfill({ json: { version: 'v2', assets: ['alpha.wasm', 'beta.wasm'] } })
  })
  await page.route('**/api/admin/plugin-installs', (route) => {
    expect(route.request().postDataJSON()).toEqual({ repo: 'alice/plugins', asset: 'alpha.wasm', replace: false })
    plugins[0].version = 'v2'
    return route.fulfill({ json: { name: 'alpha', version: 'v2' } })
  })
  await page.goto('/admin/plugins')
  const alpha = page.getByTestId('plugin-alpha')
  await expect(alpha.getByRole('button', { name: '更新', exact: true })).toHaveCount(0)

  await page.getByRole('button', { name: '更新を確認' }).click()
  await expect(alpha).toContainText('v2 あり')
  await expect(page.getByTestId('plugin-beta')).toContainText('最新')
  await expect(page.getByTestId('plugin-gamma')).toContainText('GitHubの利用制限に達しました')
  await expect(page.getByText('更新あり 1件')).toBeVisible()
  expect(checked).toHaveLength(2)
  expect(new Set(checked)).toEqual(new Set(['alice/plugins', 'bob/gamma']))

  await alpha.getByRole('button', { name: '更新', exact: true }).click()
  await expect(page.getByText('alpha v2 を導入しました。すぐに使えます。')).toBeVisible()
  await expect(alpha).toContainText('最新')
  await expect(alpha.getByRole('button', { name: '更新', exact: true })).toHaveCount(0)
})

test('読み込めないプラグインは表の先頭に出て、導入したものは削除できる', async ({ page }) => {
  await mockPlugins(page)
  let deleted = false
  await page.route('**/api/admin/plugins/broken', (route) => {
    deleted = route.request().method() === 'DELETE'
    return route.fulfill({ status: 204 })
  })
  page.on('dialog', (dialog) => void dialog.accept())
  await page.goto('/admin/plugins')
  const errors = page.getByTestId('plugin-load-error')
  await expect(errors).toHaveCount(2)
  await expect(page.getByTestId('plugin-table').locator('tbody tr').first()).toContainText('対応していない版です')
  await expect(errors.nth(1)).toContainText('/app/plugins/stray.wasm')
  await expect(errors.nth(1).getByRole('button')).toHaveCount(0)

  await page.getByRole('button', { name: 'brokenの設定' }).click()
  await page.getByTestId('plugin-detail-broken').getByRole('button', { name: '削除' }).click()
  await expect(page.getByText('broken を削除しました。')).toBeVisible()
  expect(deleted).toBe(true)
})

test('スマホ幅では列を絞り、横にはみ出さない', async ({ page }) => {
  await page.setViewportSize({ width: 375, height: 800 })
  await mockPlugins(page)
  await page.goto('/admin/plugins')
  const table = page.getByTestId('plugin-table')
  await expect(table.getByRole('columnheader', { name: '保存先' })).toHaveCount(0)
  await page.getByRole('button', { name: 'gammaの設定' }).click()
  await expect(page.getByTestId('plugin-detail-gamma')).toContainText('gamma-comics-archive.example')
  expect(await table.evaluate((el) => el.scrollWidth - el.clientWidth)).toBe(0)
})
