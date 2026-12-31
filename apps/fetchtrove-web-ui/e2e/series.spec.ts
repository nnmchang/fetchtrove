import { expect, test, type Page } from '@playwright/test'

// シリーズの設定と画面。ライブラリは他のテストと共有のため、APIは差し替えて実際のファイルは
// 書き換えない。フィクスチャの3件(library.spec.ts参照)を使う。

const selectionBar = (page: Page) => page.getByTestId('library-selection-bar')
const dialog = (page: Page) => page.getByRole('dialog', { name: 'シリーズを設定' })
const nameInput = (page: Page) => dialog(page).getByLabel('シリーズ名')
const number = (page: Page, title: string) => dialog(page).getByLabel(`${title}の巻`)
const save = (page: Page) => dialog(page).getByRole('button', { name: '保存', exact: true })

type Current = { series?: string; number?: string; error?: string }
type Saved = { series: string; works: { path: string; number: string }[] }

/** 今の設定(題名の一部→値)と、保存の応答を差し替える。送られた内容を返す。 */
async function mockSeries(
  page: Page,
  current: Record<string, Current>,
  respond: (path: string) => string | null = () => null,
) {
  const saved: Saved[] = []
  await page.route('**/api/library/series/lookup', (route) => {
    const { paths } = route.request().postDataJSON() as { paths: string[] }
    return route.fulfill({
      json: paths.map((path) => {
        const found = Object.entries(current).find(([title]) => path.includes(title))?.[1]
        return { path, title: '', series: found?.series ?? null, number: found?.number ?? null, error: found?.error ?? null }
      }),
    })
  })
  await page.route(/\/api\/library\/series(\?|$)/, (route) => {
    if (route.request().method() === 'GET') {
      return route.fulfill({ json: [{ name: '既存の連載', count: 2, thumbnailUrl: null }] })
    }
    const body = route.request().postDataJSON() as Saved
    saved.push(body)
    return route.fulfill({ json: { results: body.works.map((w) => ({ key: w.path, error: respond(w.path) })) } })
  })
  return saved
}

async function openDialog(page: Page, titles: string[]) {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await page.getByRole('button', { name: '編集', exact: true }).click()
  for (const title of titles) await page.getByRole('checkbox', { name: title }).click()
  await selectionBar(page).getByRole('button', { name: 'シリーズを設定' }).click()
  await expect(dialog(page)).toBeVisible()
}

test('選んだ作品にシリーズと連番の巻を設定し、詳細からシリーズを開ける', async ({ page }) => {
  const saved = await mockSeries(page, {})
  // 選んだ順ではなく、題名の順に並ぶ。
  await openDialog(page, ['Test Comic Beta', 'Test Comic Alpha'])
  await expect(save(page)).toBeDisabled()
  await expect(dialog(page).locator('datalist option')).toHaveAttribute('value', '既存の連載')
  await nameInput(page).fill(' 連載A ')
  // 番号は、ボタンを押すまで入らない。
  await expect(number(page, 'Test Comic Alpha')).toHaveValue('')
  await dialog(page).getByRole('button', { name: '上から連番を入れる' }).click()
  await expect(number(page, 'Test Comic Alpha')).toHaveValue('1')
  await number(page, 'Test Comic Beta').fill('下')
  await save(page).click()

  await expect(dialog(page)).toHaveCount(0)
  await expect(selectionBar(page).getByRole('status')).toHaveText('2件をシリーズ「連載A」に設定しました。')
  await expect(page.getByTestId('library-selection-count')).toHaveText('0件選択中')
  expect(saved).toHaveLength(1)
  expect(saved[0].series).toBe('連載A')
  expect(saved[0].works.map((w) => w.number)).toEqual(['1', '下'])

  await selectionBar(page).getByRole('button', { name: '編集を終了' }).click()
  await page.getByRole('button', { name: /Test Comic Beta/ }).click()
  const detail = page.getByRole('region', { name: 'Test Comic Betaの詳細' })
  await expect(detail).toContainText('シリーズ: 連載A(巻: 下)')
  await page.route('**/api/library/series/works?*', (route) => route.fulfill({ json: [] }))
  await detail.getByRole('link', { name: '連載A' }).click()
  await expect(page.getByRole('heading', { name: '連載A' })).toBeVisible()
})

test('設定済みの値が入っていて、シリーズ名を空にすると設定を消せる', async ({ page }) => {
  const saved = await mockSeries(page, { Alpha: { series: '連載A', number: '3.5' } })
  await openDialog(page, ['Test Comic Alpha', 'Test Comic Beta'])
  await expect(nameInput(page)).toHaveValue('連載A')
  await expect(number(page, 'Test Comic Alpha')).toHaveValue('3.5')
  await expect(number(page, 'Test Comic Beta')).toHaveValue('')

  await nameInput(page).fill('')
  await expect(save(page)).toHaveCount(0)
  await dialog(page).getByRole('button', { name: 'シリーズの設定を消す' }).click()
  await expect(selectionBar(page).getByRole('status')).toHaveText('2件のシリーズの設定を消しました。')
  expect(saved[0].series).toBe('')
  expect(saved[0].works.every((w) => w.number === '')).toBe(true)
})

test('違うシリーズが混ざっていれば知らせ、名前は入れておかない', async ({ page }) => {
  await mockSeries(page, { Alpha: { series: '連載A' }, Beta: { series: '連載B' } })
  await openDialog(page, ['Test Comic Alpha', 'Test Comic Beta'])
  await expect(dialog(page)).toContainText('違うシリーズの作品が混ざっています(連載A、連載B)')
  await expect(nameInput(page)).toHaveValue('')
})

test('設定できなかった作品だけ、理由を出して選択に残す', async ({ page }) => {
  const saved = await mockSeries(page, { Gamma: { error: '壊れています' } }, (path) =>
    path.includes('Beta') ? '暗号化されたcbzは編集できません' : null,
  )
  await openDialog(page, ['Test Comic Alpha', 'Test Comic Beta', 'Test Video Gamma'])
  await expect(dialog(page)).toContainText('設定できません: 壊れています')
  await nameInput(page).fill('連載A')
  await save(page).click()

  const status = selectionBar(page).getByRole('status')
  await expect(status).toContainText('1件をシリーズ「連載A」に設定しました。')
  await expect(status).toContainText('2件は設定できませんでした。')
  await expect(status).toContainText('Test Comic Beta: 暗号化されたcbzは編集できません')
  await expect(status).toContainText('Test Video Gamma: 作品を読めません')
  await expect(page.getByTestId('library-selection-count')).toHaveText('2件選択中')
  expect(saved[0].works).toHaveLength(2)
})

test('通信に失敗したら、入力を残したまま保存し直せる', async ({ page }) => {
  await mockSeries(page, {})
  let failing = true
  await page.route(/\/api\/library\/series$/, (route) =>
    failing ? route.fulfill({ status: 500, body: '書き込めません' }) : route.fallback(),
  )
  await openDialog(page, ['Test Comic Alpha'])
  await nameInput(page).fill('連載A')
  await number(page, 'Test Comic Alpha').fill('7')
  await save(page).click()
  await expect(dialog(page).getByRole('alert')).toContainText('書き込めません')
  await expect(nameInput(page)).toHaveValue('連載A')
  await expect(number(page, 'Test Comic Alpha')).toHaveValue('7')

  failing = false
  await save(page).click()
  await expect(dialog(page)).toHaveCount(0)
  await expect(selectionBar(page).getByRole('status')).toHaveText('1件をシリーズ「連載A」に設定しました。')
})

const seriesWork = (title: string, seriesNumber: string | null, rest = {}) => ({
  path: `/lib/${title}.cbz`,
  title,
  author: null,
  tags: [],
  pageCount: 10,
  thumbnailUrl: null,
  rating: 0,
  addedAt: 0,
  sourceGroup: null,
  kind: 'manga',
  description: null,
  publishedAt: null,
  lastReadPage: null,
  completedAt: null,
  creatorUrl: null,
  series: 'A&B',
  seriesNumber,
  ...rest,
})

test('シリーズの一覧から開くと巻の順に並び、作品と一覧へ移れる', async ({ page }) => {
  await page.route(/\/api\/library\/series\?/, (route) =>
    route.fulfill({
      json: [
        { name: 'A&B', count: 2, thumbnailUrl: null },
        { name: '連載', count: 12, thumbnailUrl: null },
      ],
    }),
  )
  const requested: (string | null)[] = []
  await page.route('**/api/library/series/works?*', (route) => {
    requested.push(new URL(route.request().url()).searchParams.get('name'))
    return route.fulfill({
      json: [seriesWork('一', '1', { completedAt: 1, lastReadPage: 10 }), seriesWork('外伝', null, { lastReadPage: 4 })],
    })
  })
  await page.goto('/library')
  await page.getByRole('link', { name: 'シリーズ', exact: true }).click()
  await expect(page.getByRole('list', { name: 'シリーズの一覧' }).getByRole('link')).toHaveText([/A&B2作品/, /連載12作品/])

  await page.getByRole('link', { name: /A&B/ }).click()
  await expect(page.getByRole('heading', { name: 'A&B' })).toBeVisible()
  const works = page.getByRole('list', { name: 'A&Bの作品' }).getByRole('link')
  await expect(works).toHaveText([/一10ページ · 読了/, /外伝10ページ · 4ページまで/])
  expect(requested[0]).toBe('A&B')
  await expect(works.first()).toHaveAttribute('href', `/viewer?path=${encodeURIComponent('/lib/一.cbz')}`)

  await page.getByRole('main').getByRole('link', { name: 'シリーズ', exact: true }).last().click()
  await expect(page.getByRole('list', { name: 'シリーズの一覧' })).toBeVisible()
})

test('シリーズが無ければ作り方を案内し、読めなければ理由を出す', async ({ page }) => {
  await page.route(/\/api\/library\/series\?/, (route) => route.fulfill({ json: [] }))
  await page.goto('/library/series')
  await expect(page.getByText('まだありません。')).toBeVisible()
  await page.unroute(/\/api\/library\/series\?/)
  await page.route(/\/api\/library\/series\?/, (route) => route.fulfill({ status: 400, body: '走査に失敗しました' }))
  await page.reload()
  await expect(page.getByRole('alert')).toHaveText('走査に失敗しました')
})
