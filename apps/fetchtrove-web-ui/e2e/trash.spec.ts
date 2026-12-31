import { expect, test, type Page } from '@playwright/test'
import type { BatchResult, BlockedUrl, TrashItem } from '../src/types'

// ゴミ箱の画面(一覧・復元・完全な削除・再収集のブロックの解除)。ライブラリは他のテストと
// 共有のため、APIは`page.route`で差し替え、実際のファイルは動かさない。

const DELETED_AT = 1_790_000_000

const work = (id: string, title: string, patch: Partial<TrashItem> = {}): TrashItem => ({
  id,
  kind: 'work',
  title,
  originalPath: `/lib/${title}.cbz`,
  position: null,
  bytes: 1_572_864,
  deletedAt: DELETED_AT,
  deletedBy: 'alice',
  waitsForWork: false,
  ...patch,
})
const pageOf = (id: string, title: string, position: number, patch: Partial<TrashItem> = {}): TrashItem =>
  work(id, title, { kind: 'page', position, bytes: 2048, deletedAt: DELETED_AT - 60, ...patch })

/** 作品A・作品B・作品Aから外したページ(作品を待つ)・ゴミ箱に無い作品Cのページ。 */
const sampleItems = () => [
  work('a', '作品A'),
  work('b', '作品B', { deletedBy: null }),
  pageOf('a3', '作品A', 2, { waitsForWork: true }),
  pageOf('c1', '作品C', 0),
]

interface MockTrash {
  items: TrashItem[]
  /** 一覧を読み込んだ回数。 */
  loads: number
  restored: string[][]
  purged: { ids: string[] }[]
  /** 失敗させる項目と理由。 */
  errors: Record<string, string>
  /** `null`以外なら、復元・完全な削除の要求自体を失敗させる。 */
  failure: { status: number; body: string } | null
  loadFailure: { status: number; body: string } | null
  /** 復元・完全な削除の応答を、これが終わるまで返さない。 */
  hold: Promise<void> | null
}

/** サーバーと同じく、作品を復元するとページは待たなくなり、作品を消すとページも消える。 */
async function mockTrash(page: Page, items: TrashItem[]): Promise<MockTrash> {
  const mock: MockTrash = {
    items,
    loads: 0,
    restored: [],
    purged: [],
    errors: {},
    failure: null,
    loadFailure: null,
    hold: null,
  }
  const apply = (ids: string[], restoring: boolean): BatchResult[] =>
    ids.map((key) => {
      const error = mock.errors[key] ?? null
      const target = mock.items.find((i) => i.id === key)
      if (error || !target) return { key, error: error ?? 'ゴミ箱にありません' }
      const isChild = (i: TrashItem) =>
        target.kind === 'work' && i.waitsForWork && i.originalPath === target.originalPath
      mock.items = mock.items
        .filter((i) => i !== target && (restoring || !isChild(i)))
        .map((i) => (isChild(i) ? { ...i, waitsForWork: false } : i))
      return { key, error: null }
    })
  await page.route('**/api/library/trash/thumbnail?*', (route) => route.fulfill({ status: 404 }))
  await page.route('**/api/library/trash/restore', async (route) => {
    const { ids } = route.request().postDataJSON() as { ids: string[] }
    mock.restored.push(ids)
    await mock.hold
    if (mock.failure) return route.fulfill(mock.failure)
    return route.fulfill({ json: { results: apply(ids, true).reverse() } })
  })
  await page.route('**/api/library/trash', async (route) => {
    if (route.request().method() === 'GET') {
      mock.loads += 1
      return route.fulfill(mock.loadFailure ?? { json: mock.items })
    }
    const target = route.request().postDataJSON() as { ids: string[] }
    mock.purged.push(target)
    await mock.hold
    if (mock.failure) return route.fulfill(mock.failure)
    // ページを先に消す。
    const { ids } = target
    const isWork = (id: string) => mock.items.find((i) => i.id === id)?.kind === 'work'
    const ordered = [...ids.filter((id) => !isWork(id)), ...ids.filter(isWork)]
    return route.fulfill({ json: { results: apply(ordered, false) } })
  })
  return mock
}

const row = (page: Page, text: string | RegExp) => page.getByTestId('trash-row').filter({ hasText: text })
const select = (page: Page, name: string) => page.getByRole('checkbox', { name: `${name}を選択`, exact: true })
const restoreButton = (page: Page) => page.getByRole('button', { name: '復元', exact: true })
const purgeButton = (page: Page) => page.getByRole('button', { name: '完全に削除', exact: true })
const emptyButton = (page: Page) => page.getByRole('button', { name: 'ゴミ箱を空にする' })
const status = (page: Page) => page.getByTestId('trash-status')
const selectedCount = (page: Page) => page.getByTestId('trash-selection-count')

function holdResponses(mock: MockTrash) {
  let release = () => {}
  mock.hold = new Promise((resolve) => (release = resolve))
  return () => release()
}

/** 次の確認に答え、その文言を記録する。 */
function answerDialog(page: Page, accept: boolean) {
  const messages: string[] = []
  page.once('dialog', (dialog) => {
    messages.push(dialog.message())
    return accept ? dialog.accept() : dialog.dismiss()
  })
  return messages
}

test('作品とページを新しい順に出す', async ({ page }) => {
  await mockTrash(page, sampleItems())
  await page.route('**/api/library/trash/thumbnail?id=a', (route) =>
    route.fulfill({
      contentType: 'image/svg+xml',
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="10" height="10"/>',
    }),
  )
  await page.goto('/external-links')
  await page.getByRole('link', { name: 'ゴミ箱', exact: true }).click()
  await expect(page).toHaveURL(/\/library\/trash$/)

  const rows = page.getByTestId('trash-row')
  await expect(rows).toHaveCount(4)
  const deletedAt = await page.evaluate((at) => new Date(at * 1000).toLocaleString(), DELETED_AT)
  await expect(rows.nth(0)).toContainText('作品A')
  await expect(rows.nth(0)).toContainText('/lib/作品A.cbz')
  await expect(rows.nth(0)).toContainText(deletedAt)
  await expect(rows.nth(0)).toContainText('1.5 MB')
  await expect(rows.nth(0)).toContainText('alice')
  await expect(rows.nth(0)).not.toContainText('ページ目')
  await expect(rows.nth(1)).toContainText('作品B')
  await expect(rows.nth(1)).not.toContainText('null')
  await expect(rows.nth(2)).toContainText('3ページ目')
  await expect(rows.nth(2)).toContainText('2.0 KB')
  await expect(rows.nth(3)).toContainText('1ページ目')

  // サムネイルが無ければ、種類のアイコンを出す。
  await expect(rows.nth(0).locator('img')).toBeVisible()
  await expect(rows.nth(1).locator('img')).toHaveCount(0)
  await expect(rows.nth(1).getByTestId('trash-icon-work')).toBeVisible()
  await expect(rows.nth(3).getByTestId('trash-icon-page')).toBeVisible()
})

test('選んで復元すると一覧から消える', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  await page.goto('/library/trash')
  await expect(restoreButton(page)).toBeDisabled()

  // 作品もゴミ箱にあるページは、作品を選ばないと復元できない。
  await expect(row(page, '3ページ目')).toContainText('先に作品を復元してください')
  await select(page, '作品A 3ページ目').check()
  await expect(restoreButton(page)).toBeDisabled()
  await expect(restoreButton(page)).toHaveAccessibleDescription(/先に作品を復元してください/)
  await expect(purgeButton(page)).toBeEnabled()

  await select(page, '作品A').check()
  await expect(restoreButton(page)).toBeEnabled()
  const release = holdResponses(mock)
  await restoreButton(page).dblclick()
  // 処理中は、二重に送ったり選び直したりできない。
  await expect(restoreButton(page)).toBeDisabled()
  await expect(purgeButton(page)).toBeDisabled()
  await expect(emptyButton(page)).toBeDisabled()
  await expect(select(page, '作品B')).toBeDisabled()
  release()

  await expect(status(page)).toHaveText('2件を復元しました。')
  await expect(page.getByTestId('trash-row')).toHaveCount(2)
  expect(mock.restored.map((ids) => [...ids].sort())).toEqual([['a', 'a3']])
  await expect(selectedCount(page)).toHaveText('0件選択中')
})

test('作品を復元すると、その作品のページも復元できるようになる', async ({ page }) => {
  await mockTrash(page, sampleItems())
  await page.goto('/library/trash')
  await select(page, '作品A').check()
  await restoreButton(page).click()
  await expect(status(page)).toHaveText('1件を復元しました。')
  await expect(row(page, '3ページ目')).not.toContainText('先に作品を復元してください')
  await select(page, '作品A 3ページ目').check()
  await expect(restoreButton(page)).toBeEnabled()
})

test('完全な削除は、取り消せないことを確認する', async ({ page }) => {
  const mock = await mockTrash(page, [...sampleItems(), work('d', '作品D')])
  await page.goto('/library/trash')
  await select(page, '作品B').check()
  await select(page, '作品A').check()
  // 選んでいないページも消えることを、押す前に知らせる。
  await expect(page.getByText(/ページ1件も、完全に削除すると一緒に消えます/)).toBeVisible()

  const refused = answerDialog(page, false)
  await purgeButton(page).click()
  expect(refused).toEqual(['2件を完全に削除しますか? この操作は取り消せません。'])
  await expect(selectedCount(page)).toHaveText('2件選択中')
  expect(mock.purged).toHaveLength(0)

  answerDialog(page, true)
  await purgeButton(page).click()
  await expect(status(page)).toHaveText('2件を完全に削除しました。')
  expect(mock.purged).toEqual([{ ids: ['a', 'b'] }])
  // 作品Aから外したページも一緒に消えている。
  await expect(page.getByTestId('trash-row')).toHaveCount(2)
  await expect(row(page, '3ページ目')).toHaveCount(0)

  // 開いた後に他の人が増やした分も、件数に入れて確認する。
  mock.items = [work('e', '作品E'), ...mock.items]
  const all = answerDialog(page, false)
  await emptyButton(page).click()
  await expect(row(page, '作品E')).toBeVisible()
  await expect(emptyButton(page)).toBeEnabled()
  expect(all).toEqual(['3件を完全に削除しますか? この操作は取り消せません。'])
  expect(mock.purged).toHaveLength(1)

  answerDialog(page, true)
  await emptyButton(page).click()
  await expect(page.getByText('ゴミ箱は空です')).toBeVisible()
  await expect(status(page)).toHaveText('3件を完全に削除しました。')
  await expect(emptyButton(page)).toBeDisabled()
  // 確認した項目だけを送る(確認の間に他の人が増やした分は消さない)。
  expect(mock.purged).toEqual([{ ids: ['a', 'b'] }, { ids: ['e', 'c1', 'd'] }])
})

test('一部が失敗したら理由を出して残す', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  mock.errors = { b: '保存先に接続できません' }
  await page.goto('/library/trash')
  await select(page, '作品A').check()
  await select(page, '作品B').check()
  await restoreButton(page).click()

  await expect(status(page)).toContainText('1件を復元しました。')
  await expect(status(page)).toContainText('1件は復元できませんでした。')
  await expect(status(page)).toContainText('作品B: 保存先に接続できません')
  await expect(row(page, '作品B')).toContainText('保存先に接続できません')
  await expect(select(page, '作品B')).toBeChecked()
  await expect(select(page, '作品A')).toHaveCount(0)
  await expect(select(page, '作品C 1ページ目')).not.toBeChecked()

  // やり直して成功すれば、理由も消える。
  mock.errors = {}
  await restoreButton(page).click()
  await expect(status(page)).toHaveText('1件を復元しました。')
  await expect(row(page, '作品B')).toHaveCount(0)
})

test('要求ごと失敗したら、理由を出して選択を残し、一覧を取り直す', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  await page.goto('/library/trash')
  await select(page, '作品B').check()
  await select(page, '作品C 1ページ目').check()
  mock.failure = { status: 500, body: 'DBを読めません' }
  // 途中まで終わっていた。
  mock.items = mock.items.filter((i) => i.id !== 'b')
  answerDialog(page, true)
  await purgeButton(page).click()

  await expect(status(page)).toHaveText('完全に削除できませんでした: DBを読めません')
  await expect(row(page, '作品B')).toHaveCount(0)
  await expect(select(page, '作品C 1ページ目')).toBeChecked()
  await expect(selectedCount(page)).toHaveText('1件選択中')
  await expect(purgeButton(page)).toBeEnabled()
})

test('一覧を読み込めなければ、理由を出してやり直せる', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  mock.loadFailure = { status: 500, body: 'DBを読めません' }
  await page.goto('/library/trash')
  await expect(page.getByRole('alert')).toContainText('DBを読めません')
  await expect(page.getByText('ゴミ箱は空です')).toHaveCount(0)
  await expect(emptyButton(page)).toBeDisabled()
  mock.loadFailure = null
  await page.getByRole('button', { name: 'もう一度読み込む' }).click()
  await expect(page.getByTestId('trash-row')).toHaveCount(4)
  await expect(page.getByRole('alert')).toHaveCount(0)

  // 空にする前の取り直しに失敗したら、消さない。
  mock.loadFailure = { status: 500, body: 'DBを読めません' }
  await emptyButton(page).click()
  await expect(page.getByRole('alert')).toContainText('DBを読めません')
  await expect(page.getByTestId('trash-row')).toHaveCount(4)
  expect(mock.purged).toHaveLength(0)
})

test('復元すると、作品一覧を条件を残したまま取り直す', async ({ page }) => {
  await mockTrash(page, sampleItems())
  const queries: (string | null)[] = []
  page.on('request', (request) => {
    const url = new URL(request.url())
    if (url.pathname === '/api/library') queries.push(url.searchParams.get('q'))
  })
  await page.goto('/library?q=Alpha')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await page.getByRole('link', { name: 'ゴミ箱', exact: true }).click()
  await select(page, '作品B').check()
  await restoreButton(page).click()
  await expect(status(page)).toHaveText('1件を復元しました。')

  const before = queries.length
  await page.getByRole('link', { name: '作品一覧' }).click()
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page).toHaveURL(/\/library\?q=Alpha$/)
  expect(queries.slice(before)).toEqual(['Alpha'])
})

test('処理中に画面を離れても、終わったら一覧に反映し、戻れば結果が分かる', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  mock.errors = { b: '保存先に接続できません' }
  const release = holdResponses(mock)
  await page.goto('/library/trash')
  await select(page, '作品A').check()
  await select(page, '作品B').check()
  await restoreButton(page).click()
  await expect(restoreButton(page)).toBeDisabled()

  await page.getByRole('link', { name: '作品一覧' }).click()
  await expect(page.getByText('3 / 3件')).toBeVisible()
  // 開いたままの作品一覧も取り直す。
  const reloaded = page.waitForResponse((res) => new URL(res.url()).pathname === '/api/library')
  release()
  await reloaded
  await expect(page.getByText('3 / 3件')).toBeVisible()

  await page.getByRole('link', { name: 'ゴミ箱', exact: true }).click()
  await expect(status(page)).toContainText('作品B: 保存先に接続できません')
  await expect(select(page, '作品B')).toBeChecked()
  await expect(select(page, '作品A')).toHaveCount(0)

  // 見終わって離れれば、選択も結果も残さない。
  await page.getByRole('link', { name: '作品一覧' }).click()
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await page.getByRole('link', { name: 'ゴミ箱', exact: true }).click()
  await expect(select(page, '作品B')).not.toBeChecked()
  await expect(status(page)).toHaveText('')
})

test('空にする前の確認を待つ間に画面を離れたら、何も消さない', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  await page.goto('/library/trash')
  await expect(page.getByTestId('trash-row')).toHaveCount(4)
  let release = () => {}
  const released = new Promise<void>((resolve) => (release = resolve))
  await page.route('**/api/library/trash', async (route) => {
    await released
    await route.fallback()
  })
  const dialogs: string[] = []
  page.on('dialog', (dialog) => {
    dialogs.push(dialog.message())
    return dialog.accept()
  })
  await emptyButton(page).click()
  await expect(emptyButton(page)).toBeDisabled()
  await page.getByRole('link', { name: '作品一覧' }).click()
  await expect(page.getByText('3 / 3件')).toBeVisible()
  const loaded = page.waitForResponse('**/api/library/trash')
  release()
  await loaded

  await page.getByRole('link', { name: 'ゴミ箱', exact: true }).click()
  await expect(emptyButton(page)).toBeEnabled()
  await expect(page.getByTestId('trash-row')).toHaveCount(4)
  expect(dialogs).toEqual([])
  expect(mock.purged).toEqual([])
})

test('ブロックしているURLを解除する', async ({ page }) => {
  await mockTrash(page, sampleItems())
  const blocked: BlockedUrl[] = [
    { url: 'https://example.com/works/1?a=1&b=2', title: '作品A', createdAt: DELETED_AT },
    { url: 'https://example.com/works/2', title: '作品B', createdAt: DELETED_AT },
    { url: 'https://example.com/works/3', title: '作品C', createdAt: DELETED_AT },
  ]
  const responses = [{ status: 204 }, { status: 404 }, { status: 500, body: 'DBに書き込めません' }]
  const unblocked: (string | null)[] = []
  await page.route('**/api/library/blocked-urls*', (route) => {
    if (route.request().method() === 'GET') return route.fulfill({ json: blocked })
    unblocked.push(new URL(route.request().url()).searchParams.get('url'))
    return route.fulfill(responses[unblocked.length - 1])
  })
  await page.goto('/library/trash')
  await page.getByRole('tab', { name: 'ゴミ箱' }).focus()
  await page.keyboard.press('ArrowRight')
  await expect(page.getByRole('tab', { name: '再収集のブロック' })).toHaveAttribute('aria-selected', 'true')
  await expect(page.getByTestId('trash-row')).toHaveCount(0)
  await expect(page.getByText(/解除すると、再び収集できるようになります/)).toBeVisible()

  const rows = page.getByTestId('blocked-url-row')
  await expect(rows).toHaveCount(3)
  await expect(rows.first()).toContainText('作品A')
  const unblock = (title: string) => page.getByRole('button', { name: `${title}のブロックを解除` })
  await unblock('作品A').focus()
  // 押し続けても、次の行まで続けて解除しない。
  await page.keyboard.down('Enter')
  await expect(rows).toHaveCount(2)
  await expect(unblock('作品B')).toBeFocused()
  await page.keyboard.down('Enter')
  await page.keyboard.up('Enter')
  // 続けてキーボードで操作できるよう、次の行に移る。
  await expect(unblock('作品B')).toBeFocused()

  // 他の人が先に解除していても(404)、行を消す。
  await page.keyboard.press('Enter')
  await expect(rows).toHaveCount(1)

  await unblock('作品C').click()
  await expect(page.getByRole('alert')).toContainText('DBに書き込めません')
  await expect(rows).toHaveCount(1)
  expect(unblocked).toEqual(blocked.map((b) => b.url))
})

for (const gap of [120, 400]) {
  for (const [part, ratio] of [
    ['中央', 0.5],
    ['下の方', 0.9],
  ] as const) {
    test(`解除のボタンの${part}を${gap}ミリ秒空けて2回押しても、別のURLを解除しない`, async ({ page }) => {
      await mockTrash(page, [])
      const blocked: BlockedUrl[] = ['A', 'B', 'C', 'D'].map((name) => ({
        url: `https://example.com/${name}`,
        title: `作品${name}`,
        createdAt: DELETED_AT,
      }))
      const unblocked: (string | null)[] = []
      // 作品Bの1回目だけ失敗させる。
      await page.route('**/api/library/blocked-urls*', async (route) => {
        if (route.request().method() === 'GET') return route.fulfill({ json: blocked })
        unblocked.push(new URL(route.request().url()).searchParams.get('url'))
        const failed = unblocked.length === 2
        await new Promise((resolve) => setTimeout(resolve, 10))
        return route.fulfill(failed ? { status: 500, body: 'DBに書き込めません' } : { status: 204 })
      })
      await page.goto('/library/trash')
      await page.getByRole('tab', { name: '再収集のブロック' }).click()
      const unblock = (title: string) => page.getByRole('button', { name: `${title}のブロックを解除` })
      const clickTwice = async (title: string) => {
        const box = (await unblock(title).boundingBox())!
        const [x, y] = [box.x + box.width / 2, box.y + box.height * ratio]
        await page.mouse.click(x, y)
        await page.waitForTimeout(gap)
        await page.mouse.click(x, y)
      }

      await clickTwice('作品A')
      await expect(unblock('作品A')).toHaveCount(0)
      expect(unblocked).toEqual(['https://example.com/A'])
      // 失敗の理由が出ても行がずれず、2回目は同じURLのやり直しになる。
      await clickTwice('作品B')
      await expect(unblock('作品B')).toHaveCount(0)
      await unblock('作品D').click()
      await expect(unblock('作品D')).toHaveCount(0)
      expect(unblocked).toEqual(['A', 'B', 'B', 'D'].map((name) => `https://example.com/${name}`))
      await expect(unblock('作品C')).toBeVisible()
    })
  }
}

test('復元や完全な削除の後も、キーボードのフォーカスを失わない', async ({ page }) => {
  const mock = await mockTrash(page, sampleItems())
  await page.goto('/library/trash')
  await select(page, '作品B').check()
  const release = holdResponses(mock)
  await restoreButton(page).focus()
  await page.keyboard.press('Enter')
  await expect(restoreButton(page)).toBeDisabled()
  // 処理中にもう一度押しても送らない。
  await page.keyboard.press('Enter')
  release()
  await expect(status(page)).toHaveText('1件を復元しました。')
  await expect(restoreButton(page)).toBeFocused()
  // 何も選んでいなければ、押しても何もしない。
  await page.keyboard.press('Enter')
  expect(mock.restored).toEqual([['b']])

  // 作品を待つページだけでは復元できない。
  await select(page, '作品A 3ページ目').check()
  await restoreButton(page).focus()
  await page.keyboard.press('Enter')
  await expect(status(page)).toHaveText('1件を復元しました。')
  expect(mock.restored).toHaveLength(1)

  // すべて無くなって操作欄が消えたら、空の案内に移る。
  await page.getByLabel('すべて選択').check()
  answerDialog(page, true)
  await purgeButton(page).focus()
  await page.keyboard.press('Enter')
  await expect(page.getByText('ゴミ箱は空です')).toBeFocused()

  // 空のときに押しても、読み込み直しも確認もしない。
  const { loads } = mock
  await emptyButton(page).focus()
  await page.keyboard.press('Enter')
  await expect(emptyButton(page)).toBeFocused()
  expect(mock.loads).toBe(loads)
})

test('空のときと、権限が無いとき', async ({ page }) => {
  await mockTrash(page, [])
  await page.route('**/api/library/blocked-urls', (route) => route.fulfill({ json: [] }))
  await page.goto('/library/trash')
  await expect(page.getByText('ゴミ箱は空です')).toBeVisible()
  await expect(emptyButton(page)).toBeDisabled()
  await expect(restoreButton(page)).toHaveCount(0)
  await page.getByRole('tab', { name: '再収集のブロック' }).click()
  await expect(page.getByText('ブロックしているURLはありません')).toBeVisible()

  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch()
    const user = (await response.json()) as { permissions: string[] }
    await route.fulfill({
      response,
      json: { ...user, isAdmin: false, permissions: user.permissions.filter((p) => p !== 'tasks') },
    })
  })
  const requested: string[] = []
  page.on('request', (request) => {
    if (/\/api\/library\/(trash|blocked-urls)/.test(request.url())) requested.push(request.url())
  })
  await page.goto('/library/trash')
  await expect(page).toHaveURL(/\/library$/)
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await expect(page.getByRole('link', { name: '外部リンク' })).toBeVisible()
  await expect(page.getByRole('link', { name: 'ゴミ箱', exact: true })).toHaveCount(0)
  expect(requested).toEqual([])
})

test('狭い画面でも、長い題名と場所がはみ出さず、下まで送っても操作できる', async ({ page }) => {
  const long = 'LongTitleWithoutSpaces'.repeat(8)
  await mockTrash(page, [
    pageOf('long', long, 2, { waitsForWork: true, originalPath: `/lib/${'very-long-folder/'.repeat(10)}${long}.cbz` }),
    ...Array.from({ length: 300 }, (_, i) => work(`w${i}`, `作品${i}番`)),
  ])
  await page.setViewportSize({ width: 320, height: 640 })
  await page.goto('/library/trash')
  await select(page, `${long} 3ページ目`).check()
  const scroller = page.getByTestId('trash-page')
  expect(await scroller.evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0)

  await select(page, '作品299番').check()
  await expect(selectedCount(page)).toHaveText('2件選択中')
  await expect(purgeButton(page)).toBeInViewport({ ratio: 1 })
  await expect(restoreButton(page)).toBeInViewport({ ratio: 1 })
  await page.getByLabel('すべて選択').check()
  await expect(selectedCount(page)).toHaveText('301件選択中')
})
