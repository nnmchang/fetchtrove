import { expect, test } from '@playwright/test'

// auth.setup.ts でログインする admin は bootstrap 管理者(is_admin: true)。

test('管理者は一覧のDB更新ページで更新を実行でき、完了まで進捗が表示される', async ({ page }) => {
  await page.goto('/admin/library-rescan')

  await expect(page.getByRole('heading', { name: '一覧のDB更新' })).toBeVisible()

  const startButton = page.getByRole('button', { name: /更新を開始|更新中/ })
  await expect(startButton).toBeEnabled()
  await startButton.click()

  await expect(page.getByText(/完了しました/)).toBeVisible({ timeout: 20_000 })
  await expect(page.getByRole('progressbar', { name: '一覧のDB更新の進捗' })).toBeVisible()
})

test('管理者のナビゲーションに「一覧の更新」が表示される', async ({ page }) => {
  // このプロジェクトのstorageStateは管理者のもの。非管理者に表示されない
  // ことの確認(Sidebar.tsxの分岐)と、非管理者APIアクセスの403は
  // バックエンドのrouter.rsユニットテストでカバー済み。
  // 管理系ページはサイドバーの「管理」にまとめてあり、各ページへは
  // 本文上部のタブで切り替える。
  await page.goto('/tasks')
  await page.getByRole('navigation').getByRole('link', { name: '管理' }).click()
  await expect(page.getByRole('link', { name: '一覧の更新' })).toBeVisible()
})

test('更新中に画面を開くと、サーバー側の進捗が復元されて表示される', async ({ page }) => {
  // 実フィクスチャは一瞬で終わるため、進捗APIをモックして「実行中」を再現する。
  // テストが合図するまで実行中を返し続け、その後は完了を返して、追跡が
  // 再開されて終わりまで追従することまで確認する。
  let finished = false
  await page.route('**/api/admin/library/rescan/progress*', async (route) => {
    await route.fulfill({
      json: finished
        ? { status: '完了しました(100件)', current: 100, total: 100, done: true, error: null }
        : { status: 'ファイルの変更を確認中です(40 / 100 件)', current: 40, total: 100, done: false, error: null },
    })
  })

  await page.goto('/admin/library-rescan')

  await expect(page.getByText('ファイルの変更を確認中です(40 / 100 件)')).toBeVisible()
  await expect(page.getByRole('progressbar', { name: '一覧のDB更新の進捗' })).toBeVisible()
  await expect(page.getByRole('button', { name: '更新中...' })).toBeDisabled()

  finished = true
  await expect(page.getByText('完了しました(100件)')).toBeVisible({ timeout: 10_000 })
  await expect(page.getByRole('button', { name: '更新を開始' })).toBeEnabled()
})

test('更新中でなければ、画面を開いても前回の結果は復元されない', async ({ page }) => {
  await page.route('**/api/admin/library/rescan/progress*', (route) =>
    route.fulfill({ json: { status: '完了しました(3件)', current: 3, total: 3, done: true, error: null } }),
  )

  await page.goto('/admin/library-rescan')

  await expect(page.getByRole('button', { name: '更新を開始' })).toBeEnabled()
  await expect(page.getByText('完了しました(3件)')).toHaveCount(0)
})
