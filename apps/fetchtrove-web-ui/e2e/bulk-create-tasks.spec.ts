import { expect, test, type Page } from '@playwright/test'

// プラグイン無し・ネットワーク無しでも動くよう、タスク一覧・タイトル取得・
// 一括作成のAPIはモックする(一括作成そのもののサーバー側の振る舞いは
// fetchtrove-webの`router::tests`で検証している)。

const task = (id: string, name: string, url: string) => ({
  id,
  name,
  url,
  outputDir: 'output',
  force: false,
  enabled: true,
  autoRun: true,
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

async function mockApis(page: Page) {
  const bulkRequests: unknown[] = []
  await page.route('**/api/tasks', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: [] }) : route.fallback()))
  await page.route('**/api/tasks/fetch-title*', (route) => {
    const url = new URL(route.request().url()).searchParams.get('url') ?? ''
    return route.fulfill({ json: { title: url.endsWith('/1') ? '作品1のページ' : null } })
  })
  await page.route('**/api/tasks/bulk', (route) => {
    const body = route.request().postDataJSON()
    bulkRequests.push(body)
    return route.fulfill({
      json: {
        results: [
          { status: 'created', url: 'https://example.com/works/1', task: task('t1', '作品1のページ', 'https://example.com/works/1') },
          { status: 'created', url: 'https://example.com/works/2', task: task('t2', 'https://example.com/works/2', 'https://example.com/works/2') },
          { status: 'skipped', url: 'https://example.com/works/3', reason: '同じURLのタスクが既にあります' },
          { status: 'failed', url: 'http://127.0.0.1/internal', error: 'ローカルアドレスは指定できません' },
        ],
      },
    })
  })
  return bulkRequests
}

test('貼り付けたURLをまとめて登録し、URLごとの結果から失敗分だけやり直せる', async ({ page }) => {
  const bulkRequests = await mockApis(page)
  await page.goto('/tasks')

  await page.getByRole('button', { name: 'URLから一括登録' }).click()
  const textarea = page.getByRole('textbox', { name: /URL\(1行に1つ/ })
  await textarea.fill(
    [
      'https://example.com/works/1',
      'https://example.com/works/2  https://example.com/works/3',
      'https://example.com/works/1',
      'not-a-url',
      'http://127.0.0.1/internal',
    ].join('\n'),
  )
  await expect(page.getByText(/4件のURL \/ 重複 1件は除外/)).toBeVisible()
  await expect(page.getByText(/URLとして読めない 1件は除外/)).toBeVisible()

  await page.getByRole('checkbox', { name: '自動実行を有効にする' }).check()
  await page.getByRole('spinbutton').fill('30')
  await page.getByRole('button', { name: '4件を登録' }).click()

  await expect(page.getByText('登録 2件 / スキップ 1件 / 失敗 1件')).toBeVisible()
  await expect(page.getByText('失敗: ローカルアドレスは指定できません')).toBeVisible()
  await expect(page.getByText('スキップ: 同じURLのタスクが既にあります')).toBeVisible()

  expect(bulkRequests).toHaveLength(1)
  expect(bulkRequests[0]).toMatchObject({
    items: [
      { url: 'https://example.com/works/1', name: '作品1のページ' },
      { url: 'https://example.com/works/2' },
      { url: 'https://example.com/works/3' },
      { url: 'http://127.0.0.1/internal' },
    ],
    outputDir: 'output',
    autoRun: true,
    intervalMinutes: 30,
  })

  // 失敗したURLだけを入力欄に戻してやり直せる。
  await page.getByRole('button', { name: '失敗したURLを入力し直す' }).click()
  await expect(textarea).toHaveValue('http://127.0.0.1/internal')
  await page.getByRole('button', { name: 'キャンセル' }).click()

  // 登録したタスクは一覧に反映される。
  await expect(page.getByText('作品1のページ')).toBeVisible()
  await expect(page.getByRole('cell', { name: /https:\/\/example\.com\/works\/2/ }).first()).toBeVisible()
})

test('タイトルの取得を外すと、タイトルを取得せずにURLだけを送る', async ({ page }) => {
  const bulkRequests = await mockApis(page)
  let titleFetches = 0
  await page.route('**/api/tasks/fetch-title*', (route) => {
    titleFetches++
    return route.fulfill({ json: { title: 'x' } })
  })
  await page.goto('/tasks')

  await page.getByRole('button', { name: 'URLから一括登録' }).click()
  await page.getByRole('textbox', { name: /URL\(1行に1つ/ }).fill('https://example.com/works/1')
  await page.getByRole('checkbox', { name: 'ページタイトルからタスク名を取得する' }).uncheck()
  await page.getByRole('button', { name: '1件を登録' }).click()

  await expect(page.getByText(/^登録 2件/)).toBeVisible()
  expect(titleFetches).toBe(0)
  expect(bulkRequests[0]).toMatchObject({ items: [{ url: 'https://example.com/works/1' }] })
})
