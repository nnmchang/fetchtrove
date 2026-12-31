import { expect, test } from '@playwright/test'

// タスクに登録されたURLの一覧表示(選択中 → 絞り込み中 → すべての順で対象を決める)。
// 一覧APIはモックする。

const task = (id: string, name: string, url: string, createdAt: number) => ({
  id,
  name,
  url,
  outputDir: 'output',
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
  createdAt,
  running: false,
})

test('タスクのURLを1行1URLで一覧表示し、検索・選択で対象を絞り込める', async ({ page }) => {
  await page.route('**/api/tasks', (route) =>
    route.request().method() === 'GET'
      ? route.fulfill({
          json: [
            task('a', 'ふしぎな作品集', 'https://example.com/gallery/1', 3),
            task('b', '冒険の記録', 'https://board.example/posts?tags=adventure', 2),
            task('c', '日常まとめ', 'https://example.com/gallery/2', 1),
            // 同じURLのタスクは一覧では1行にまとめる
            task('d', 'ふしぎな作品集(別出力先)', 'https://example.com/gallery/1', 0),
          ],
        })
      : route.fallback(),
  )
  await page.goto('/tasks')
  await expect(page.locator('tbody tr')).toHaveCount(4)

  const openList = async () => {
    await page.getByRole('button', { name: 'URL一覧' }).click()
    return page.getByRole('textbox', { name: /のURL\(/ })
  }
  const closeList = () => page.getByRole('button', { name: '閉じる' }).click()

  let list = await openList()
  await expect(page.getByText('すべてのタスクのURL(3件)')).toBeVisible()
  await expect(list).toHaveValue(
    ['https://example.com/gallery/1', 'https://board.example/posts?tags=adventure', 'https://example.com/gallery/2'].join('\n'),
  )
  await closeList()

  await page.getByRole('textbox', { name: 'タスクを検索' }).fill('example.com')
  list = await openList()
  await expect(page.getByText('絞り込み中のタスクのURL(2件)')).toBeVisible()
  await expect(list).toHaveValue(['https://example.com/gallery/1', 'https://example.com/gallery/2'].join('\n'))
  await closeList()

  await page.getByRole('checkbox', { name: '日常まとめを選択' }).check()
  list = await openList()
  await expect(page.getByText('選択したタスクのURL(1件)')).toBeVisible()
  await expect(list).toHaveValue('https://example.com/gallery/2')

  const downloadPromise = page.waitForEvent('download')
  await page.getByRole('button', { name: 'テキストファイルで保存' }).click()
  expect((await downloadPromise).suggestedFilename()).toBe('task-urls.txt')
})
