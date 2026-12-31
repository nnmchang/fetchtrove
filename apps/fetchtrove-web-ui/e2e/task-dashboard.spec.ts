import { expect, test, type Page } from '@playwright/test'

// auth.setup.ts でログインする admin は bootstrap 管理者(is_admin: true)。
// 起動直後のライブラリ読み込みの途中/完了を再現するため、稼働状況を送ってくる
// WebSocket(`/api/tasks/events`)はモックする。

const dashboard = (libraries: unknown[], proxies: unknown[] = []) => ({
  workerCount: 8,
  workersBusy: 0,
  queuedTotal: 0,
  now: 1_000_000,
  speedHistory: Array.from({ length: 600 }, () => 0),
  running: [],
  libraries,
  proxies,
})

const library = (outputDir: string, state: string, extra: Record<string, unknown> = {}) => ({
  outputDir,
  state,
  step: null,
  startedAt: null,
  durationSecs: null,
  error: null,
  ...extra,
})

const proxy = (label: string | null, extra: Record<string, unknown> = {}) => ({
  label,
  requestsTotal: 0,
  requestsLastMinute: 0,
  bytesTotal: 0,
  bytesLastMinute: 0,
  rateLimited: 0,
  errors: 0,
  lastUsed: null,
  benchedSecs: null,
  ...extra,
})

const task = (id: string, extra: Record<string, unknown> = {}) => ({
  id,
  name: id,
  url: `https://example.com/${id}`,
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
  createdAt: 1,
  running: false,
  ...extra,
})

async function mockApis(page: Page, libraries: unknown[], proxies: unknown[] = [], tasks: unknown[] = []) {
  await page.route('**/api/tasks', (route) => (route.request().method() === 'GET' ? route.fulfill({ json: tasks }) : route.fallback()))
  // 稼働状況の購読にはモックの値を返し、追跡を始めたタスクはすぐに終わったことにする。
  await page.routeWebSocket('**/api/tasks/events', (ws) => {
    ws.onMessage((message) => {
      const msg = JSON.parse(String(message)) as { type: string; enabled?: boolean; ids?: string[] }
      if (msg.type === 'dashboard' && msg.enabled) ws.send(JSON.stringify({ type: 'dashboard', dashboard: dashboard(libraries, proxies) }))
      if (msg.type === 'watch') ws.send(JSON.stringify({ type: 'updates', progress: [], finished: msg.ids ?? [] }))
    })
  })
}

test('ライブラリの読み込み中は、フォルダごとの段階と、終わるまでダウンロードを始められない旨を出す', async ({ page }) => {
  await mockApis(page, [
    library('output', 'loading', { step: 'ファイル一覧を走査中', startedAt: 1_000_000 - 75 }),
    library('/data/archive', 'waiting'),
  ])
  await page.goto('/tasks/dashboard')

  const card = page.getByRole('region', { name: 'ライブラリの読み込み' })
  await expect(card.getByRole('status')).toContainText('終わるまで、そのフォルダへのタスクはダウンロードを始められません')
  await expect(card).toContainText('読み込み中 0 / 2')
  await expect(card).toContainText('ファイル一覧を走査中・経過 1分15秒')
  await expect(card).toContainText('順番待ち')
})

test('読み込みが終わると、すぐにスクレイピングを始められる旨を出す', async ({ page }) => {
  await mockApis(page, [library('output', 'ready', { startedAt: 1_000_000 - 100, durationSecs: 83.4 })])
  await page.goto('/tasks/dashboard')

  const card = page.getByRole('region', { name: 'ライブラリの読み込み' })
  await expect(card.getByRole('status')).toContainText('すぐにスクレイピングを始められます')
  await expect(card).toContainText('1分23秒で読み込み')
})

test('プロキシごとに直近の転送量・429・休止中かを出し、実際に使われているか分かる', async ({ page }) => {
  await mockApis(
    page,
    [],
    [
      proxy('http://203.0.113.10:8080', {
        requestsTotal: 120,
        requestsLastMinute: 14,
        bytesTotal: 300 * 1024 * 1024,
        bytesLastMinute: 20 * 1024 * 1024,
        lastUsed: 1_000_000 - 2,
      }),
      proxy('http://203.0.113.11:8080', {
        requestsTotal: 95,
        requestsLastMinute: 9,
        bytesTotal: 100 * 1024 * 1024,
        bytesLastMinute: 4 * 1024 * 1024,
        rateLimited: 3,
        lastUsed: 1_000_000 - 5,
      }),
      // 大きなファイルを受信し続けていて、直近1分にリクエストを送っていない。
      proxy('http://203.0.113.13:8080', {
        requestsTotal: 1,
        bytesTotal: 500 * 1024 * 1024,
        bytesLastMinute: 1024 * 1024,
        lastUsed: 1_000_000 - 1,
      }),
      proxy('http://203.0.113.12:8080', { requestsTotal: 4, errors: 3, benchedSecs: 25, lastUsed: 1_000_000 - 40 }),
      proxy(null, { requestsTotal: 2, requestsLastMinute: 1, lastUsed: 1_000_000 - 10 }),
    ],
  )
  await page.goto('/tasks/dashboard')

  const card = page.getByRole('region', { name: 'プロキシの使用状況' })
  await expect(card.getByTestId('proxy-usage-summary')).toContainText(
    '直近1分で4件中3件のプロキシを使い、25 MBを受信しました(リクエスト23件)',
  )
  await expect(card.getByTestId('proxy-usage-summary')).toContainText('1件は失敗が続いたため休止中です')
  // グラフ(直接の通信は除く)と状態ごとの件数。
  await expect(card.getByRole('img', { name: 'プロキシごとの直近1分の転送量(4件)' })).toBeVisible()
  const legend = card.getByRole('list', { name: 'プロキシの状態の内訳' })
  await expect(legend).toContainText('使用中3件')
  await expect(legend).toContainText('休止中1件')
  // 1件ずつの数値は一覧を開いて見る。
  await expect(card.getByRole('list', { name: 'プロキシごとの使用状況' })).toHaveCount(0)
  await card.getByRole('button', { name: '一覧で表示' }).click()
  const rows = card.getByRole('list', { name: 'プロキシごとの使用状況' }).getByRole('listitem')
  await expect(rows).toHaveCount(5)
  // 直近の転送量が多い順に並ぶ。
  await expect(rows.nth(0)).toContainText('http://203.0.113.10:8080')
  await expect(rows.nth(0)).toContainText('使用中')
  await expect(rows.nth(0)).toContainText('直近1分 20 MB・14件')
  await expect(rows.nth(1)).toContainText('429 3件')
  await expect(rows.nth(2)).toContainText('http://203.0.113.13:8080')
  await expect(rows.nth(2)).toContainText('使用中')
  await expect(card).toContainText('直接(プロキシを通さない通信)')
  await expect(card).toContainText('休止中 残り25秒')
})

test('プロキシを設定していなければ、直接通信している旨だけを出す', async ({ page }) => {
  await mockApis(page, [], [proxy(null, { requestsTotal: 30, requestsLastMinute: 5, lastUsed: 1_000_000 })])
  await page.goto('/tasks/dashboard')

  const card = page.getByRole('region', { name: 'プロキシの使用状況' })
  await expect(card.getByTestId('proxy-usage-summary')).toContainText('プロキシは使っていません。すべて直接通信しています。')
  await expect(card.getByRole('list')).toHaveCount(0)
})

test('すべて実行で実行中でないタスクを全部始め、すべて停止で実行中のタスクを全部止める', async ({ page }) => {
  await mockApis(page, [], [], [task('a'), task('b'), task('c', { running: true })])
  const started: string[] = []
  const cancelled: string[] = []
  await page.route('**/api/tasks/*/start', (route) => {
    started.push(route.request().url().split('/').at(-2) ?? '')
    return route.fulfill({ status: 202 })
  })
  await page.route('**/api/tasks/*/cancel', (route) => {
    cancelled.push(route.request().url().split('/').at(-2) ?? '')
    return route.fulfill({ status: 204 })
  })
  page.on('dialog', (dialog) => dialog.accept())
  await page.goto('/tasks/dashboard')

  await page.getByRole('button', { name: 'すべて停止(1件)' }).click()
  await expect.poll(() => cancelled).toEqual(['c'])

  await page.getByRole('button', { name: 'すべて実行(2件)' }).click()
  await expect.poll(() => started.sort()).toEqual(['a', 'b'])
})
