import { expect, test } from '@playwright/test'

// タスク一覧の検索(タスク名・URL・出力先の部分一致)。一覧APIはモックする。

const task = (id: string, name: string, url: string, outputDir = 'output') => ({
  id,
  name,
  url,
  outputDir,
  force: false,
  enabled: true,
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

test('タスク名・URL・出力先で検索して一覧を絞り込み、クリアで元に戻す', async ({ page }) => {
  await page.route('**/api/tasks', (route) =>
    route.request().method() === 'GET'
      ? route.fulfill({
          json: [
            task('a', 'ふしぎな作品集', 'https://example.com/gallery/1'),
            task('b', '冒険の記録', 'https://board.example/posts?tags=adventure'),
            task('c', '日常まとめ', 'https://example.com/gallery/2', '/data/archive'),
          ],
        })
      : route.fallback(),
  )
  await page.goto('/tasks')

  const rows = page.locator('tbody tr')
  await expect(rows).toHaveCount(3)
  const search = page.getByRole('textbox', { name: 'タスクを検索' })

  await search.fill('board')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText('冒険の記録')
  await expect(page.getByText('3件中1件')).toBeVisible()

  // 空白区切りはAND。出力先にも一致する。
  await search.fill('gallery archive')
  await expect(rows).toHaveCount(1)
  await expect(rows.first()).toContainText('日常まとめ')

  await search.fill('該当なし')
  await expect(page.getByText('条件に一致するタスクはありません。')).toBeVisible()

  await page.getByRole('button', { name: '検索をクリア' }).click()
  await expect(rows).toHaveCount(3)
})
