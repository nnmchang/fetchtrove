import { expect, test } from '@playwright/test'

// auth.setup.ts でログインする admin は bootstrap 管理者(is_admin: true)。
// プロキシ設定はサーバー全体の設定なので、テストの前後で必ず「未設定」に戻し、
// (fullyParallelでも互いに干渉しないよう)このファイルのテストは直列に実行する。

test.describe.configure({ mode: 'serial' })

const clearProxy = (page: import('@playwright/test').Page) =>
  page.request.put('/api/admin/settings', {
    data: {
      proxy: { urls: [], username: null, noProxy: null, perProxyConcurrency: false },
      webshare: { enabled: false },
    },
  })

test.beforeEach(async ({ page }) => {
  await clearProxy(page)
})

test.afterEach(async ({ page }) => {
  await clearProxy(page)
})

const proxyField = (card: import('@playwright/test').Locator) => card.getByLabel(/プロキシ\(1行に1つ/)

test('管理者は設定画面でプロキシを設定でき、パスワードは画面に戻らず、解除もできる', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('proxy-card')
  await expect(card.getByTestId('proxy-status')).toContainText('プロキシは使っていません')

  // URLに認証情報を含めて保存する。URLからは認証情報が分離される。
  await proxyField(card).fill('http://user:s3cret@proxy.example:8080')
  await card.getByLabel('プロキシを使わないホスト').fill('localhost')
  await card.getByRole('button', { name: '保存', exact: true }).click()

  await expect(card.getByText('保存しました。')).toBeVisible()
  await expect(card.getByTestId('proxy-status')).toContainText('画面で設定したプロキシ経由')
  await expect(card.getByTestId('proxy-status')).toContainText('http://proxy.example:8080')
  await expect(proxyField(card)).toHaveValue('http://proxy.example:8080')
  await expect(card.getByLabel('ユーザー名')).toHaveValue('user')
  // パスワードはサーバーから返らないので、入力欄は空で「保存済み」と分かる表示だけが出る。
  await expect(card.getByLabel('パスワード(任意)')).toHaveValue('')
  await expect(card.getByLabel('パスワード(任意)')).toHaveAttribute('placeholder', /保存済み/)
  await expect(page.locator('body')).not.toContainText('s3cret')

  // 再読み込みしても保存されている(サーバー側に永続化されている)。
  await page.reload()
  await expect(proxyField(card)).toHaveValue('http://proxy.example:8080')
  await expect(card.getByLabel('プロキシを使わないホスト')).toHaveValue('localhost')
  await expect(card.getByTestId('proxy-status')).toContainText('http://proxy.example:8080')

  // 解除すると、プロキシなしに戻り、保存済みのパスワードも消える。
  await card.getByRole('button', { name: 'プロキシを使わない' }).click()
  await expect(card.getByTestId('proxy-status')).toContainText('プロキシは使っていません')
  await expect(proxyField(card)).toHaveValue('')
  await expect(card.getByLabel('パスワード(任意)')).toHaveAttribute('placeholder', '')
})

test('WebShareのプロキシリストを貼り付けると、複数のプロキシを使い分ける設定になる', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('proxy-card')

  // WebShareの「Download」形式(host:port:user:pass)をそのまま貼り付ける。
  await proxyField(card).fill('203.0.113.10:8080:wsuser:wspass\n203.0.113.11:8080:wsuser:wspass')
  await card.getByLabel(/同時実行数の上限をプロキシごとに数える/).check()
  await card.getByRole('button', { name: '保存', exact: true }).click()

  await expect(card.getByTestId('proxy-status')).toContainText('2件のプロキシを使い分けて通信しています')
  // 共通のユーザー名・パスワードに分離され、URLには残らない。
  await expect(proxyField(card)).toHaveValue('http://203.0.113.10:8080\nhttp://203.0.113.11:8080')
  await expect(card.getByLabel('ユーザー名')).toHaveValue('wsuser')
  await expect(card.getByLabel('パスワード(任意)')).toHaveAttribute('placeholder', /保存済み/)
  await expect(page.locator('body')).not.toContainText('wspass')

  await page.reload()
  await expect(card.getByLabel(/同時実行数の上限をプロキシごとに数える/)).toBeChecked()
})

test('WebShareはAPIキーが無いと取得できず、未設定のまま', async ({ page }) => {
  await page.goto('/settings')
  const section = page.getByTestId('webshare-section')
  await expect(section.getByTestId('webshare-status')).toContainText('WebShare は使っていません')
  // APIキーを入れるまでは取得できない。
  await expect(section.getByRole('button', { name: '保存して取得' })).toBeDisabled()
})

test('不正なプロキシのURLは保存できず、エラーが表示され、今の設定は変わらない', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('proxy-card')

  await proxyField(card).fill('http://good.example:1')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByTestId('proxy-status')).toContainText('http://good.example:1')

  await proxyField(card).fill('ftp://bad.example:21')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText(/プロキシのURLが不正です/)).toBeVisible()

  await page.reload()
  await expect(proxyField(card)).toHaveValue('http://good.example:1')
})
