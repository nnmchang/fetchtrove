import { expect, test } from '@playwright/test'

// タスクの有効/無効のスイッチと、無効なタスクを一括実行から外す動作。タスクAPIはモックする。

const task = (id: string, enabled: boolean) => ({
  id,
  name: `タスク${id}`,
  url: `https://example.com/${id}`,
  outputDir: 'output',
  force: false,
  enabled,
  autoRun: false,
  skipKnownListing: false,
  usePageCache: false,
  downloadExternalLinks: false,
  intervalMinutes: 30,
  lastRunAt: null,
  lastResult: null,
  lastSucceeded: null,
  lastFailed: null,
  lastSkipped: null,
  lastFailedItems: [],
  lastUnavailable: null,
  lastUnavailableItems: [],
  createdAt: 1,
  running: false,
})

test('スイッチで切り替えられ、スイッチの操作では詳細が開かない', async ({ page }) => {
  const patches: unknown[] = []
  await page.route('**/api/tasks', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: [task('a', true)] }) : route.fallback()))
  await page.route('**/api/tasks/a', async (route) => {
    const patch = route.request().postDataJSON() as { enabled: boolean }
    patches.push(patch)
    await route.fulfill({ json: task('a', patch.enabled) })
  })
  await page.goto('/tasks')

  const row = page.locator('tbody tr')
  const rowSwitch = row.getByRole('switch', { name: 'タスクaを有効にする' })
  await expect(rowSwitch).toHaveAttribute('aria-checked', 'true')

  await rowSwitch.click()
  await expect(rowSwitch).toHaveAttribute('aria-checked', 'false')
  await expect(row).toContainText('無効')

  // キーボードで操作しても、行のEnter/Spaceで開く詳細は開かない。
  await rowSwitch.focus()
  await page.keyboard.press('Space')
  await expect(rowSwitch).toHaveAttribute('aria-checked', 'true')
  await expect(page.getByRole('button', { name: '閉じる' })).toHaveCount(0)
  expect(patches).toEqual([{ enabled: false }, { enabled: true }])

  await row.getByText('タスクa').click()
  const detailSwitch = page.getByRole('switch', { name: 'タスクaを有効にする' }).last()
  await expect(page.getByRole('button', { name: '閉じる' })).toBeVisible()
  await detailSwitch.click()
  await expect(detailSwitch).toHaveAttribute('aria-checked', 'false')
})

test('選択した項目の実行では無効なタスクを除く', async ({ page }) => {
  const started: string[] = []
  await page.route('**/api/tasks', (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: [task('a', true), task('b', false)] }) : route.fallback(),
  )
  await page.route('**/api/tasks/*/start', (route) => {
    started.push(route.request().url().split('/').at(-2) ?? '')
    return route.fulfill({ status: 202 })
  })
  await page.goto('/tasks')

  await page.getByRole('checkbox', { name: 'タスクbを選択' }).check()
  const runButton = page.getByRole('button', { name: '選択した項目を実行' })
  await expect(runButton).toBeDisabled()

  await page.getByRole('checkbox', { name: 'タスクaを選択' }).check()
  await runButton.click()
  await expect.poll(() => started).toEqual(['a'])
})

test('すべて実行では無効なタスクを除く', async ({ page }) => {
  const started: string[] = []
  await page.route('**/api/tasks', (route) =>
    route.request().method() === 'GET' ? route.fulfill({ json: [task('a', true), task('b', false)] }) : route.fallback(),
  )
  await page.route('**/api/tasks/*/start', (route) => {
    started.push(route.request().url().split('/').at(-2) ?? '')
    return route.fulfill({ status: 202 })
  })
  page.on('dialog', (dialog) => dialog.accept())
  await page.goto('/tasks/dashboard')

  await page.getByRole('button', { name: 'すべて実行(1件)' }).click()
  await expect.poll(() => started).toEqual(['a'])
})
