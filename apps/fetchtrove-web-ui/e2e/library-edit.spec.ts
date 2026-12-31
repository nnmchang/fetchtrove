import { expect, test, type Page } from '@playwright/test'

// 作品一覧の編集モード(選択してゴミ箱へ移す)。ライブラリは他のテストと共有のため、
// ゴミ箱への移動は`page.route`で差し替え、実際のファイルは動かさない。
// フィクスチャの3件(library.spec.ts参照)を使う。

const editToggle = (page: Page) => page.getByRole('button', { name: '編集', exact: true })
const selectionBar = (page: Page) => page.getByTestId('library-selection-bar')
const trashButton = (page: Page) => selectionBar(page).getByRole('button', { name: 'ゴミ箱へ移動' })
const work = (page: Page, title: string) => page.getByRole('checkbox', { name: title })

type Result = { key: string; error: string | null }

/** ゴミ箱への移動を差し替え、送られたパスを記録する。 */
async function mockTrash(page: Page, respond: (paths: string[]) => Result[] | Promise<Result[]>) {
  const requested: string[][] = []
  await page.route('**/api/library/trash', async (route) => {
    const { paths } = route.request().postDataJSON() as { paths: string[] }
    requested.push(paths)
    await route.fulfill({ json: { results: await respond(paths) } })
  })
  return requested
}

const allMoved = (paths: string[]) => paths.map((key) => ({ key, error: null }))

/** 編集をONにして、AlphaとBetaを選ぶ。 */
async function selectAlphaAndBeta(page: Page) {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await editToggle(page).click()
  await work(page, 'Test Comic Alpha').click()
  await work(page, 'Test Comic Beta').click()
  await expect(page.getByTestId('library-selection-count')).toHaveText('2件選択中')
}

test('最初は編集できず、編集をONにすると選択できる', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByRole('checkbox')).toHaveCount(0)

  await editToggle(page).click()
  await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'true')
  await expect(trashButton(page)).toBeDisabled()
  const alpha = work(page, 'Test Comic Alpha')
  await alpha.focus()
  await page.keyboard.press('Space')
  await expect(alpha).toHaveAttribute('aria-checked', 'true')
  await expect(trashButton(page)).toBeEnabled()

  // OFFにすると選択も消える。
  await editToggle(page).click()
  await expect(page.getByRole('checkbox')).toHaveCount(0)
  await editToggle(page).click()
  await expect(alpha).toHaveAttribute('aria-checked', 'false')

  // 別の画面から戻るとOFFに戻る。
  await page.getByRole('link', { name: 'タスク' }).first().click()
  await expect(page).toHaveURL(/\/tasks/)
  // URLは画面より先に変わる。切り替わる前に戻ると、一覧を離れたことにならない。
  await expect(selectionBar(page)).toHaveCount(0)
  await page.goBack()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByRole('checkbox')).toHaveCount(0)
})

test('選んだ作品をゴミ箱へ移すと一覧から消える', async ({ page }) => {
  let release!: () => void
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  const requested = await mockTrash(page, async (paths) => {
    await released
    // 結果の順はリクエストと同じとは限らない。
    return allMoved(paths).reverse()
  })
  await selectAlphaAndBeta(page)

  const messages: string[] = []
  page.once('dialog', (dialog) => {
    messages.push(dialog.message())
    return dialog.dismiss()
  })
  await trashButton(page).click()
  expect(messages).toEqual(['2件をゴミ箱へ移動しますか? ゴミ箱から復元できます。'])
  await expect(page.getByTestId('library-selection-count')).toHaveText('2件選択中')
  expect(requested).toHaveLength(0)

  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()
  // 処理中は、二重に送ったり編集を終えたりできない。
  await expect(trashButton(page)).toBeDisabled()
  await expect(editToggle(page)).toBeDisabled()
  await expect(selectionBar(page).getByRole('button', { name: '編集を終了' })).toBeDisabled()
  release()

  await expect(work(page, 'Test Comic Alpha')).toHaveCount(0)
  await expect(work(page, 'Test Comic Beta')).toHaveCount(0)
  await expect(work(page, 'Test Video Gamma')).toBeVisible()
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByTestId('library-selection-count')).toHaveText('0件選択中')
  await expect(selectionBar(page).getByRole('status')).toHaveText('2件をゴミ箱へ移動しました。')
  expect(requested).toHaveLength(1)
  expect(requested[0]).toHaveLength(2)
  expect(requested[0].some((p) => p.includes('Test Comic Alpha'))).toBe(true)
  expect(requested[0].some((p) => p.includes('Test Comic Beta'))).toBe(true)
})

test('一部が失敗したら、その作品だけ選択に残る', async ({ page }) => {
  await mockTrash(page, (paths) =>
    paths.map((key) => ({ key, error: key.includes('Beta') ? '外部リンクをダウンロード中です' : null })),
  )
  await selectAlphaAndBeta(page)
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()

  await expect(selectionBar(page).getByRole('status')).toContainText('Test Comic Beta: 外部リンクをダウンロード中です')
  // 危険色にするのは失敗だけ。
  const colorOf = (text: string) =>
    selectionBar(page).getByText(text).evaluate((el) => getComputedStyle(el).color)
  const danger = await trashButton(page).evaluate((el) => getComputedStyle(el).color)
  expect(await colorOf('1件は移動できませんでした。')).toBe(danger)
  expect(await colorOf('1件をゴミ箱へ移動しました。')).not.toBe(danger)
  await expect(work(page, 'Test Comic Alpha')).toHaveCount(0)
  await expect(work(page, 'Test Comic Beta')).toHaveAttribute('aria-checked', 'true')
  await expect(work(page, 'Test Video Gamma')).toHaveAttribute('aria-checked', 'false')
  await expect(page.getByTestId('library-selection-count')).toHaveText('1件選択中')
  await expect(page.getByText('2 / 2件')).toBeVisible()
})

test('ゴミ箱への移動がすべて失敗したら、理由を出して選択を残す', async ({ page }) => {
  await page.route('**/api/library/trash', (route) => route.fulfill({ status: 500, body: 'DBを開けません' }))
  await selectAlphaAndBeta(page)
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()

  await expect(selectionBar(page).getByRole('status')).toContainText('DBを開けません')
  await expect(page.getByTestId('library-selection-count')).toHaveText('2件選択中')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await expect(trashButton(page)).toBeEnabled()
})

test('移動の途中で通信が切れたら、一覧を取り直し、残っている作品だけ選択に残す', async ({ page }) => {
  const removed = new Set<string>()
  const offsets = await mockLibrary(page, 3, removed)
  await page.route('**/api/library/trash', (route) => {
    // 1件目は移し終えていた。
    removed.add('/lib/0.cbz')
    return route.abort('connectionreset')
  })
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await editToggle(page).click()
  await work(page, '作品0番').click()
  await work(page, '作品1番').click()
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()

  await expect(page.getByText('2 / 2件')).toBeVisible()
  await expect(work(page, '作品0番')).toHaveCount(0)
  await expect(work(page, '作品1番')).toHaveAttribute('aria-checked', 'true')
  await expect(work(page, '作品2番')).toHaveAttribute('aria-checked', 'false')
  await expect(page.getByTestId('library-selection-count')).toHaveText('1件選択中')
  const status = selectionBar(page).getByRole('status')
  await expect(status).toContainText('ゴミ箱へ移動できませんでした')
  await expect(status).toContainText('一部の作品は、もう移動したか、今も移動中かもしれません')
  await expect(trashButton(page)).toBeEnabled()
  expect(offsets).toEqual([0, 0])
})

test('絞り込みで隠れた作品はゴミ箱へ移さず、すべて移すと空の案内を出す', async ({ page }) => {
  const requested = await mockTrash(page, allMoved)
  await selectAlphaAndBeta(page)
  await page.getByLabel('検索', { exact: true }).fill('Beta')
  await expect(page.getByText('1 / 1件')).toBeVisible()

  page.once('dialog', (dialog) => {
    expect(dialog.message()).toContain('1件をゴミ箱へ移動しますか?')
    return dialog.accept()
  })
  await trashButton(page).click()
  await expect(page.getByText('0 / 0件')).toBeVisible()
  await expect(page.getByText('条件に一致する作品が見つかりませんでした。')).toBeVisible()
  expect(requested).toEqual([[expect.stringContaining('Test Comic Beta')]])

  // 作品が無くなっても、編集を終えられる。
  await editToggle(page).click()
  await expect(selectionBar(page)).toHaveCount(0)
})

/** 一覧の応答を、`total`件のライブラリに差し替える。ゴミ箱へ移した作品は`removed`に入れると
 * 除かれる。`fail`に何回目の要求かを渡し、真なら失敗させる。要求された続きの位置を記録して返す。 */
async function mockLibrary(page: Page, total: number, removed: Set<string>, fail = (_count: number) => false) {
  const offsets: number[] = []
  const res = await page.request.get('/api/library?dir=output&limit=1')
  const { items } = (await res.json()) as { items: object[] }
  const all = Array.from({ length: total }, (_, i) => ({ ...items[0], path: `/lib/${i}.cbz`, title: `作品${i}番` }))
  await page.route(/\/api\/library\?/, (route) => {
    const params = new URL(route.request().url()).searchParams
    const offset = Number(params.get('offset') ?? 0)
    offsets.push(offset)
    if (fail(offsets.length)) return route.fulfill({ status: 500, body: '索引を読めません' })
    const rest = all.filter((e) => !removed.has(e.path))
    return route.fulfill({ json: { items: rest.slice(offset, offset + 150), total: rest.length } })
  })
  return offsets
}

test('ゴミ箱への移動中は続きを読み込まず、終わってから正しい位置で読み込む', async ({ page }) => {
  let release!: () => void
  const released = new Promise<void>((resolve) => {
    release = resolve
  })
  const removed = new Set<string>()
  const offsets = await mockLibrary(page, 200, removed)
  await mockTrash(page, async (paths) => {
    await released
    for (const path of paths) removed.add(path)
    return allMoved(paths)
  })
  await page.goto('/library')
  await expect(page.getByText('150 / 200件')).toBeVisible()
  await editToggle(page).click()
  await work(page, '作品0番').click()
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()
  await expect(trashButton(page)).toBeDisabled()

  await page.getByRole('list').last().evaluate((el) => el.scrollTo(0, el.scrollHeight))
  await expect(work(page, '作品149番')).toBeVisible()
  expect(offsets).toEqual([0])

  release()
  await expect(page.getByText('199 / 199件')).toBeVisible()
  expect(offsets).toEqual([0, 149])
})

test('読み込み済みの作品をすべて移した後、続きを読み込めなくてもやり直せる', async ({ page }) => {
  const removed = new Set<string>()
  // 2回目(移した後の続き)だけ失敗させる。
  await mockLibrary(page, 160, removed, (count) => count === 2)
  await mockTrash(page, (paths) => {
    for (const path of paths) removed.add(path)
    return allMoved(paths)
  })
  await page.goto('/library')
  await expect(page.getByText('150 / 160件')).toBeVisible()
  await editToggle(page).click()
  await page.getByLabel('表示中をすべて選択').check()
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()

  await expect(page.getByText('索引を読めません')).toBeVisible()
  await expect(page.getByText('0 / 10件')).toBeVisible()
  await page.getByRole('button', { name: '続きを読み込む' }).click()
  await expect(page.getByText('10 / 10件')).toBeVisible()
  await expect(work(page, '作品150番')).toBeVisible()
  await expect(page.getByText('索引を読めません')).toHaveCount(0)
})

test('タスクの権限が無いと編集を出さない', async ({ page }) => {
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch()
    const user = (await response.json()) as { isAdmin: boolean; permissions: string[] }
    await route.fulfill({
      response,
      json: { ...user, isAdmin: false, permissions: user.permissions.filter((p) => p !== 'tasks') },
    })
  })
  await page.goto('/library')
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(editToggle(page)).toHaveCount(0)
})

test('結果の欄は文が入る前からあり、長くなってもキーボードで送れる', async ({ page }) => {
  await mockLibrary(page, 30, new Set())
  await mockTrash(page, (paths) => paths.map((key) => ({ key, error: '外部リンクをダウンロード中です' })))
  await page.goto('/library')
  await expect(page.getByText('30 / 30件')).toBeVisible()
  await editToggle(page).click()
  const status = selectionBar(page).getByRole('status')
  // 後から欄ごと足すと、読み上げられないことがある。
  await expect(status).toBeAttached()
  await expect(status).toHaveText('')
  await status.evaluate((el) => el.setAttribute('data-same', ''))
  await page.getByLabel('表示中をすべて選択').check()
  page.once('dialog', (dialog) => dialog.accept())
  await trashButton(page).click()

  await expect(status).toContainText('30件は移動できませんでした。')
  await expect(status).toHaveAttribute('data-same', '')
  await expect(status).toHaveAttribute('tabindex', '0')
  await selectionBar(page).getByRole('button', { name: '編集を終了' }).focus()
  await page.keyboard.press('Tab')
  await expect(status).toBeFocused()
  await page.keyboard.press('End')
  await expect.poll(() => status.evaluate((el) => el.scrollTop)).toBeGreaterThan(0)
})

test('件数とボタンは検索条件の保存と同じ行の右端に並び、編集を切り替えても動かない', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  const save = await page.getByRole('button', { name: 'この条件を保存' }).boundingBox()
  const edit = await editToggle(page).boundingBox()
  const add = await page.getByRole('button', { name: '作品を追加' }).boundingBox()
  const size = await page.getByLabel('サイズ').boundingBox()
  const middle = (box: { y: number; height: number } | null) => box!.y + box!.height / 2
  expect(Math.abs(middle(save) - middle(edit))).toBeLessThan(4)
  expect(Math.abs(add!.x + add!.width - (size!.x + size!.width))).toBeLessThan(2)

  await editToggle(page).click()
  await expect(selectionBar(page)).toBeVisible()
  await expect(page.getByRole('button', { name: '作品を追加' })).toBeHidden()
  expect(await editToggle(page).boundingBox()).toEqual(edit)
})
