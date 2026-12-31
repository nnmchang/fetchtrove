import { expect, test as setup } from '@playwright/test'
import { BOOTSTRAP_ADMIN_PASSWORD, storageStatePath } from './paths'

// ログインを必須にしたので、library.spec.ts等の他のテストが動く前に
// 一度だけログインしてstorageStateを保存しておく(Playwrightの
// dependencies機能で、他プロジェクトはこのプロジェクトの完了を待ってから
// このstorageStateを使って開始する)。webServerのbootstrap admin
// パスワードは`FETCHTROVE_BOOTSTRAP_ADMIN_PASSWORD`で固定しているため、
// 何度実行しても同じ認証情報でログインできる。
setup('管理者としてログインする', async ({ page }) => {
  await page.goto('/login')
  await page.getByLabel('ユーザー名').fill('admin')
  await page.getByLabel('パスワード').fill(BOOTSTRAP_ADMIN_PASSWORD)
  await page.getByRole('button', { name: 'ログイン' }).click()

  // ログイン成功でSidebarが表示される(未ログイン時はSidebarごと
  // ログイン画面に差し替えられているため、これが確実な成功判定になる)。
  await expect(page.getByRole('navigation')).toBeVisible()

  await page.context().storageState({ path: storageStatePath })
})
