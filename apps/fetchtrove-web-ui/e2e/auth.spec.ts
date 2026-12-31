import { expect, test } from '@playwright/test'
import { BOOTSTRAP_ADMIN_PASSWORD } from './paths'

// このファイルのテストはログイン前後の挙動そのものを検証するので、
// "chromium" プロジェクトの既定storageState(auth.setup.tsでログイン
// 済みの状態)を使わず、常に未ログインの空の状態から始める。
test.use({ storageState: { cookies: [], origins: [] } })

test('未ログインでアクセスするとログイン画面が表示される', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByRole('button', { name: 'ログイン' })).toBeVisible()
  // Sidebarごとログイン画面に差し替わるので、通常のナビゲーションは無い。
  await expect(page.getByRole('navigation')).not.toBeVisible()
})

test('間違ったパスワードだとエラーメッセージが表示され、ログインできない', async ({ page }) => {
  await page.goto('/')
  await page.getByLabel('ユーザー名').fill('admin')
  await page.getByLabel('パスワード').fill('wrong-password')
  await page.getByRole('button', { name: 'ログイン' }).click()

  await expect(page.getByText('ユーザー名またはパスワードが違います')).toBeVisible()
  await expect(page.getByRole('button', { name: 'ログイン' })).toBeVisible()
})

test('正しい認証情報でログインでき、ログアウトすると再びログイン画面に戻る', async ({ page }) => {
  await page.goto('/')
  await page.getByLabel('ユーザー名').fill('admin')
  await page.getByLabel('パスワード').fill(BOOTSTRAP_ADMIN_PASSWORD)
  await page.getByRole('button', { name: 'ログイン' }).click()

  await expect(page.getByRole('navigation')).toBeVisible()

  // ログアウトは誤操作防止のため「設定」タブの中にある。
  await page.getByRole('link', { name: '設定' }).click()
  page.once('dialog', (dialog) => dialog.accept())
  await page.getByRole('button', { name: 'ログアウト' }).click()
  await expect(page.getByRole('button', { name: 'ログイン' })).toBeVisible()
})
