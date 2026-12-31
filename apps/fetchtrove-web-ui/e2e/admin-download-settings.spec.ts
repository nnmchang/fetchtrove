import path from 'node:path'
import { expect, test } from '@playwright/test'

// auth.setup.ts でログインする admin は bootstrap 管理者(is_admin: true)。
// どちらもサーバー全体の設定なので、テストの前後で必ず初期状態に戻し、
// (fullyParallelでも互いに干渉しないよう)このファイルのテストは直列に実行する。

test.describe.configure({ mode: 'serial' })

const reset = async (page: import('@playwright/test').Page) => {
  await page.request.put('/api/admin/domain-settings', { data: { rules: [] } })
  await page.request.put('/api/admin/folder-template', { data: { folderTemplate: null } })
  await page.request.put('/api/admin/settings', { data: { listingPrefetch: 8, maxRequests: 16 } })
}

test.beforeEach(async ({ page }) => {
  await reset(page)
})

test.afterEach(async ({ page }) => {
  await reset(page)
})

// 確認用のスクリーンショットの保存先(指定が無ければ撮らない)。
const screenshotDir = process.env.E2E_SCREENSHOT_DIR
const screenshot = async (locator: import('@playwright/test').Locator, name: string) => {
  if (screenshotDir) await locator.screenshot({ path: path.join(screenshotDir, name) })
}

test('管理者は設定画面でドメイン別のリクエスト間隔と同時実行数を設定・削除できる', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('domain-settings-card')
  await expect(card.getByText('ドメイン別の設定はありません。')).toBeVisible()

  await card.getByRole('button', { name: 'ドメインを追加' }).click()
  const first = card.getByTestId('domain-rule').nth(0)
  await first.getByLabel('ドメイン').fill('*.Example.com')
  await first.getByLabel('リクエスト間隔(ミリ秒)').fill('2000')
  await card.getByRole('button', { name: 'ドメインを追加' }).click()
  const second = card.getByTestId('domain-rule').nth(1)
  await second.getByLabel('ドメイン').fill('cdn.example.net')
  await second.getByLabel('同時実行数').fill('2')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText('保存しました。')).toBeVisible()
  await screenshot(card, 'domain-settings.png')

  // 再読み込みしても保存されている(パターンは小文字にそろえられ、パターン順に並ぶ)。
  await page.reload()
  await expect(card.getByTestId('domain-rule')).toHaveCount(2)
  await expect(first.getByLabel('ドメイン')).toHaveValue('*.example.com')
  await expect(first.getByLabel('リクエスト間隔(ミリ秒)')).toHaveValue('2000')
  await expect(first.getByLabel('同時実行数')).toHaveValue('')
  await expect(second.getByLabel('ドメイン')).toHaveValue('cdn.example.net')
  await expect(second.getByLabel('同時実行数')).toHaveValue('2')

  // 不正な値は保存されず、エラーが表示される。
  await second.getByLabel('同時実行数').fill('0')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText(/同時実行数は1以上にしてください/)).toBeVisible()

  await card.getByRole('button', { name: 'cdn.example.netを削除' }).click()
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText('保存しました。')).toBeVisible()
  await page.reload()
  await expect(card.getByTestId('domain-rule')).toHaveCount(1)
  await expect(first.getByLabel('ドメイン')).toHaveValue('*.example.com')
})

test('管理者は設定画面で一覧の先読み数の上限を変更でき、範囲外の値はサーバーが拒否する', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('download-settings-card')
  const input = card.getByLabel('一覧の先読み数の上限')
  await expect(input).toHaveValue('8')

  await input.fill('3')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText('保存しました。')).toBeVisible()
  await screenshot(card, 'download-settings.png')
  await page.reload()
  await expect(input).toHaveValue('3')

  // 画面は範囲内に丸めるが、APIを直接呼んでも範囲外は保存されない。
  const tooMany = await page.request.put('/api/admin/settings', { data: { listingPrefetch: 0 } })
  expect(tooMany.status()).toBe(400)
  expect(await tooMany.text()).toContain('一覧の先読み数の上限は1〜64')
  await page.reload()
  await expect(input).toHaveValue('3')
})

test('管理者は設定画面で全体の同時リクエスト数の上限を変更でき、範囲外の値はサーバーが拒否する', async ({
  page,
}) => {
  await page.goto('/settings')
  const card = page.getByTestId('download-settings-card')
  const input = card.getByLabel('全体の同時リクエスト数の上限')
  await expect(input).toHaveValue('16')

  await input.fill('4')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText('保存しました。')).toBeVisible()
  await screenshot(card, 'download-settings-max-requests.png')
  await page.reload()
  await expect(input).toHaveValue('4')

  // 画面は範囲内に丸めるが、APIを直接呼んでも範囲外は保存されない。
  const zero = await page.request.put('/api/admin/settings', { data: { maxRequests: 0 } })
  expect(zero.status()).toBe(400)
  expect(await zero.text()).toContain('全体の同時リクエスト数の上限は1〜1024')
  await page.reload()
  await expect(input).toHaveValue('4')
})

test('管理者はプラグイン画面で既定の保存先を変更でき、初期値に戻せる', async ({ page }) => {
  await page.goto('/admin/plugins')
  const card = page.getByTestId('default-folder-template')
  const input = card.getByLabel('既定の保存先')
  const open = () => card.getByRole('button', { name: '変更' }).click()
  await open()
  await expect(input).toHaveValue('<domain>/{author}')
  await expect(card.getByRole('button', { name: '初期値に戻す' })).toBeDisabled()

  await input.fill('<domain>/{title}')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByText(/使えない変数です/)).toBeVisible()

  await input.fill('{kind}/<domain>/{author}')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(page.getByTestId('default-folder-template').getByText('保存しました')).toBeVisible()
  await screenshot(page.locator('main'), 'default-folder-template.png')
  await page.reload()
  await open()
  await expect(input).toHaveValue('{kind}/<domain>/{author}')

  await card.getByRole('button', { name: '初期値に戻す' }).click()
  await expect(input).toHaveValue('<domain>/{author}')
  await page.reload()
  await open()
  await expect(input).toHaveValue('<domain>/{author}')
})
