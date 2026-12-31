import { expect, test, type Page } from '@playwright/test'
import { dropFiles } from './drop'
import { editor, editToggle, hold, mockWork, openFromList, openViewer, pageNames, tile, type MockWork } from './pageEditMock'

// ビューアでのページの編集(選択・削除・並び替え)。ライブラリのフォルダは他のテストと
// 共有しているため、作品の内容と保存は差し替え、実際のファイルは変えない。

const button = (page: Page, name: string) => editor(page).getByRole('button', { name, exact: true })

/** 確認のメッセージを記録し、`accept`に従って答える。 */
function answerDialogs(page: Page) {
  const dialogs = { messages: [] as string[], accept: false }
  page.on('dialog', (dialog) => {
    dialogs.messages.push(dialog.message())
    return dialogs.accept ? dialog.accept() : dialog.dismiss()
  })
  return dialogs
}

async function startEditing(page: Page, options: Partial<MockWork> = {}) {
  const work = await mockWork(page, options)
  await openViewer(page)
  await editToggle(page).click()
  await expect(editor(page)).toBeVisible()
  return work
}

for (const [label, kind] of [
  ['コミック', 'manga'],
  ['ギャラリー', 'illustration'],
] as const) {
  test(`${label}も、最初は編集できない`, async ({ page }) => {
    await mockWork(page, { kind })
    await openViewer(page)
    await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'false')
    await expect(editor(page)).toHaveCount(0)

    await editToggle(page).click()
    await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'true')
    await expect(editToggle(page)).toBeFocused()
    await expect.poll(() => pageNames(page)).toEqual(['1.png', '2.png', '3.png', '4.png'])

    // 編集のON/OFFは覚えない。
    await page.reload()
    await expect(editToggle(page)).toHaveAttribute('aria-pressed', 'false')
    await expect(editor(page)).toHaveCount(0)
  })
}

test('ページを選んで削除し、保存するまで送らない', async ({ page }) => {
  const work = await startEditing(page)
  await expect(button(page, '選択を削除')).toBeDisabled()
  await expect(button(page, '保存')).toBeDisabled()
  await tile(page, 2).click()
  await expect(tile(page, 2)).toHaveAttribute('aria-checked', 'true')
  await expect(editor(page).getByText('4ページ / 1件を選択中')).toBeVisible()
  await button(page, '選択を削除').click()
  await expect.poll(() => pageNames(page)).toEqual(['1.png', '3.png', '4.png'])
  // 消えたページの位置から、キーボードの操作を続けられる。
  await expect(tile(page, 2)).toBeFocused()
  await page.keyboard.press('Space')
  await button(page, '前へ').click()
  await expect.poll(() => pageNames(page)).toEqual(['3.png', '1.png', '4.png'])
  await expect(tile(page, 1)).toHaveAttribute('aria-checked', 'true')
  expect(work.edits).toEqual([])

  await button(page, '保存').dblclick()
  await expect(editor(page)).toHaveCount(0)
  await expect(page.getByTestId('page-viewer').getByTitle(/^Page \d+$/)).toHaveCount(3)
  expect(work.edits).toHaveLength(1)
  expect(work.edits[0]).toMatchObject({
    version: 'v1',
    expected: ['1.png', '2.png', '3.png', '4.png'],
    order: ['3.png', '1.png', '4.png'],
  })
  // 保存前の画像は使わず、新しい版のURLだけを表示する。
  const sources = await page.getByTestId('page-viewer').locator('img').evaluateAll((images) => images.map((i) => i.getAttribute('src')))
  expect(sources.every((src) => src?.includes('v=v2'))).toBe(true)

  // 続けて編集するときは、新しい版と名前を使う。
  await expect(editToggle(page)).toBeFocused()
  await editToggle(page).click()
  await tile(page, 3).click()
  await button(page, '選択を削除').click()
  await button(page, '保存').click()
  await expect(editor(page)).toHaveCount(0)
  expect(work.edits[1]).toMatchObject({ version: 'v2', expected: ['000.png', '001.png', '002.png'], order: ['000.png', '001.png'] })

  // 一覧のページ数にも反映され、離れるときに確認しない。
  const dialogs = answerDialogs(page)
  await page.getByRole('button', { name: '戻る' }).click()
  await expect(page.getByRole('region', { name: 'Test Comic Alphaの詳細' }).getByText('2ページ')).toBeVisible()
  expect(dialogs.messages).toEqual([])
})

test('Shift+クリックは、並び替えた後の順番で範囲を選ぶ', async ({ page }) => {
  await startEditing(page)
  await tile(page, 4).click()
  await button(page, '先頭へ').click()
  await expect.poll(() => pageNames(page)).toEqual(['4.png', '1.png', '2.png', '3.png'])
  await tile(page, 3).click({ modifiers: ['Shift'] })
  for (const [n, checked] of [[1, true], [2, true], [3, true], [4, false]] as const) {
    await expect(tile(page, n)).toHaveAttribute('aria-checked', String(checked))
  }
  await button(page, '後へ').click()
  await expect.poll(() => pageNames(page)).toEqual(['3.png', '4.png', '1.png', '2.png'])
  await button(page, '先頭へ').click()
  await button(page, '末尾へ').click()
  await expect.poll(() => pageNames(page)).toEqual(['3.png', '4.png', '1.png', '2.png'])
})

test('ドラッグで並び替える', async ({ page }) => {
  const work = await startEditing(page)
  // 選んでいないページをつかんだら、選択中のページは動かさない。
  await tile(page, 4).click()
  await tile(page, 2).hover()
  await page.mouse.down()
  const first = (await tile(page, 1).boundingBox())!
  await page.mouse.move(first.x + 20, first.y + 40, { steps: 4 })
  // 離す前から、離したときの並びを見せる。
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '1.png', '3.png', '4.png'])
  await expect(tile(page, 1)).toHaveCSS('opacity', '0.4')
  await expect(page.getByText('ドロップしてこの作品に追加')).toHaveCount(0)
  await page.mouse.up()
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '1.png', '3.png', '4.png'])
  await expect(tile(page, 1)).toHaveCSS('opacity', '1')

  // よけたタイルが止まってから離しても落とせる。
  await tile(page, 1).hover()
  await page.mouse.down()
  const third = (await tile(page, 3).boundingBox())!
  await page.mouse.move(third.x + 20, third.y + 40, { steps: 4 })
  await page.waitForTimeout(400)
  await page.mouse.up()
  await expect.poll(() => pageNames(page)).toEqual(['1.png', '3.png', '2.png', '4.png'])
  await tile(page, 3).dragTo(tile(page, 1))
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '1.png', '3.png', '4.png'])

  // 選んだページは、どれをつかんでもまとめて動く。
  await tile(page, 1).click()
  await tile(page, 4).dragTo(tile(page, 3), { targetPosition: { x: 10, y: 40 } })
  await expect.poll(() => pageNames(page)).toEqual(['1.png', '2.png', '4.png', '3.png'])

  // パソコンからのファイルは受けない。
  await dropFiles(tile(page, 1), [{ name: 'x.png' }])
  await expect(page.getByText('ドロップしてこの作品に追加')).toHaveCount(0)
  await expect(page.getByRole('region', { name: '追加するページ' })).toHaveCount(0)
  await expect.poll(() => pageNames(page)).toEqual(['1.png', '2.png', '4.png', '3.png'])
  expect(work.edits).toEqual([])
})

/** タイルが動き始めた回数を数える。 */
async function countAnimations(page: Page) {
  await page.evaluate(() => {
    const counter = window as unknown as { moved: number }
    counter.moved = 0
    const { value: animate } = Object.getOwnPropertyDescriptor(Element.prototype, 'animate')!
    Element.prototype.animate = function (...args) {
      if (this.matches('[data-page]')) counter.moved += 1
      return animate.apply(this, args)
    }
  })
  return () => page.evaluate(() => (window as unknown as { moved: number }).moved)
}

test('ドラッグを一覧の外で離すか、Escで中止すると元に戻る', async ({ page }) => {
  await startEditing(page)
  const moved = await countAnimations(page)
  const original = ['1.png', '2.png', '3.png', '4.png']
  const dragToFirst = async () => {
    await tile(page, 3).hover()
    await page.mouse.down()
    const first = (await tile(page, 1).boundingBox())!
    await page.mouse.move(first.x + 20, first.y + 40, { steps: 4 })
    await expect.poll(() => pageNames(page)).toEqual(['3.png', '1.png', '2.png', '4.png'])
  }
  await dragToFirst()
  // よけている途中のタイルが下を通っても、並びは揺れない(動くのは3枚で1回ずつ)。
  expect(await moved()).toBeLessThanOrEqual(5)
  const outside = (await button(page, '保存').boundingBox())!
  await page.mouse.move(outside.x + 5, outside.y + 5, { steps: 4 })
  await expect.poll(() => pageNames(page)).toEqual(original)
  await page.mouse.up()
  await expect.poll(() => pageNames(page)).toEqual(original)

  await dragToFirst()
  await page.keyboard.press('Escape')
  await expect.poll(() => pageNames(page)).toEqual(original)
  await page.mouse.up()
  await expect(tile(page, 3)).toHaveCSS('opacity', '1')
  await expect(editor(page)).toBeVisible()
  await expect(button(page, '保存')).toBeDisabled()
})

test('ボタンでの移動と削除でも、ページが滑って動く', async ({ page }) => {
  await startEditing(page)
  const moved = await countAnimations(page)
  await tile(page, 1).click()
  await button(page, '後へ').click()
  await expect.poll(moved).toBe(2)
  // 動き終えてから次の操作をする(途中のタイルも数えないように)。
  await expect.poll(() => page.evaluate(() => document.getAnimations().length)).toBe(0)
  await button(page, '選択を削除').click()
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '3.png', '4.png'])
  await expect.poll(moved).toBe(4)
})

test('動きを減らす設定なら、アニメーションしない', async ({ page }) => {
  await page.emulateMedia({ reducedMotion: 'reduce' })
  await startEditing(page)
  const moved = await countAnimations(page)
  await tile(page, 1).click()
  await button(page, '末尾へ').click()
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '3.png', '4.png', '1.png'])
  await tile(page, 1).dragTo(tile(page, 3))
  await expect.poll(() => pageNames(page)).toEqual(['3.png', '4.png', '2.png', '1.png'])
  expect(await moved()).toBe(0)
})

test('取消で元に戻る', async ({ page }) => {
  const work = await startEditing(page)
  const dialogs = answerDialogs(page)
  await tile(page, 1).click()
  await button(page, '末尾へ').click()
  await button(page, '取消').click()
  await expect(editor(page)).toHaveCount(0)
  await editToggle(page).click()
  await expect.poll(() => pageNames(page)).toEqual(['1.png', '2.png', '3.png', '4.png'])
  await expect(tile(page, 1)).toHaveAttribute('aria-checked', 'false')
  await editToggle(page).click()
  await page.getByRole('button', { name: '戻る' }).click()
  await expect(page).toHaveURL(/\/library/)
  expect(dialogs.messages).toEqual([])
  expect(work.edits).toEqual([])
})

test('全ページは削除できない', async ({ page }) => {
  await startEditing(page)
  const note = editor(page).getByText('作品ごと削除するには、作品一覧から削除してください')
  await tile(page, 1).click()
  await expect(note).toHaveCount(0)
  await tile(page, 4).click({ modifiers: ['Shift'] })
  await expect(button(page, '選択を削除')).toBeDisabled()
  await expect(note).toBeVisible()
})

test('保存に失敗したら、理由を出して編集を残す', async ({ page }) => {
  const work = await startEditing(page)
  const alert = editor(page).getByRole('alert')
  await tile(page, 1).click()
  await button(page, '末尾へ').click()
  const edited = ['2.png', '3.png', '4.png', '1.png']

  work.failure = { status: 500, body: '作品のページを変更できませんでした: 空き容量がありません' }
  await button(page, '保存').click()
  await expect(alert).toHaveText('作品のページを変更できませんでした: 空き容量がありません')
  await expect(button(page, '読み直す')).toHaveCount(0)
  await expect.poll(() => pageNames(page)).toEqual(edited)

  work.failure = { status: 409, body: '作品のページが変更されています。読み込み直してください' }
  await button(page, '保存').click()
  await expect(alert).toContainText('作品の内容が変わっています。')
  await expect.poll(() => pageNames(page)).toEqual(edited)

  // 読み直せなければ、編集を残して理由を出す。
  work.loadFailure = { status: 404, body: '作品がありません' }
  await button(page, '読み直す').click()
  await expect(alert).toContainText('作品がありません')
  await expect.poll(() => pageNames(page)).toEqual(edited)

  // 読み直すと、編集を捨てて新しい内容から始める。
  work.loadFailure = null
  work.failure = null
  work.version = 'v9'
  work.names = ['x.png', 'y.png']
  await button(page, '読み直す').click()
  await expect.poll(() => pageNames(page)).toEqual(['x.png', 'y.png'])
  await expect(alert).toHaveCount(0)
  await expect(button(page, '保存')).toBeDisabled()
  await tile(page, 1).click()
  await button(page, '後へ').click()
  await button(page, '保存').click()
  await expect(editor(page)).toHaveCount(0)
  expect(work.edits.at(-1)).toMatchObject({ version: 'v9', expected: ['x.png', 'y.png'], order: ['y.png', 'x.png'] })
})

test('変更があるまま戻ると確認する', async ({ page }) => {
  await startEditing(page)
  const dialogs = answerDialogs(page)
  await tile(page, 1).click()
  await button(page, '後へ').click()
  await page.getByRole('button', { name: '戻る' }).click()
  await page.keyboard.press('Escape')
  await page.getByRole('link', { name: 'タスク' }).first().click()
  await editToggle(page).click()
  await expect.poll(() => dialogs.messages).toEqual(Array(4).fill('保存していないページの変更があります。破棄しますか?'))
  await expect(page).toHaveURL(/\/viewer/)
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '1.png', '3.png', '4.png'])
  await expect(tile(page, 2)).toHaveAttribute('aria-checked', 'true')

  dialogs.accept = true
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).toBeVisible()
  await page.getByRole('button', { name: /Test Comic Beta/ }).click()
  await page.getByRole('link', { name: 'タスク' }).first().click()
  await expect(page).toHaveURL(/\/tasks/)
  expect(dialogs.messages).toHaveLength(5)
})

test('ブラウザの戻るで離れた後は、確認が残らない', async ({ page }) => {
  await startEditing(page)
  const dialogs = answerDialogs(page)
  await tile(page, 1).click()
  await button(page, '後へ').click()
  await page.goBack()
  await expect(page.getByRole('button', { name: /Test Comic Beta/ })).toBeVisible()
  await page.getByRole('link', { name: 'タスク' }).first().click()
  await expect(page).toHaveURL(/\/tasks/)
  expect(dialogs.messages).toEqual([])
})

test('保存中は操作できず、離れるときは保存が続くことを示して確認する', async ({ page }) => {
  const work = await startEditing(page)
  const dialogs = answerDialogs(page)
  let release!: () => void
  work.hold = new Promise((resolve) => {
    release = resolve
  })
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  await button(page, '保存').click()
  for (const name of ['取消', '保存中...']) await expect(button(page, name)).toBeDisabled()
  await expect(editToggle(page)).toBeDisabled()
  await tile(page, 1).click({ force: true })
  await expect(tile(page, 1)).toHaveAttribute('aria-checked', 'false')

  await page.keyboard.press('Escape')
  expect(dialogs.messages).toEqual(['ページの変更を保存しています。結果を待たずに移動しますか?'])
  await expect(editor(page)).toBeVisible()
  dialogs.accept = true
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)
  // 離れた後に保存が終わっても、一覧に反映する。
  release()
  await expect(page.getByRole('region', { name: 'Test Comic Alphaの詳細' }).getByText('3ページ')).toBeVisible()
})

test('追加するファイルが未保存なら編集を始められない', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await dropFiles(page.getByTestId('page-viewer'), [{ name: 'b.png' }])
  await expect(editToggle(page)).toBeDisabled()
  await expect(editToggle(page)).toHaveAttribute('title', '追加するファイルを保存するか取り消すと、編集できます')
  await page.getByRole('region', { name: '追加するページ' }).getByRole('button', { name: '取消' }).click()
  await expect(editToggle(page)).toBeEnabled()
})

test('別の作品に追加するファイルが未保存なら、その作品名を示す', async ({ page }) => {
  await mockWork(page)
  // 「戻る」では確認できないため、ファイルを残したまま別の作品を開ける。
  await page.goto('/library')
  await openFromList(page, 'Test Comic Beta')
  await expect(page.getByText('1 / 1', { exact: true })).toBeVisible()
  await page.getByRole('link', { name: 'ライブラリ' }).first().click()
  await openFromList(page, 'Test Comic Alpha')
  await dropFiles(page.getByTestId('page-viewer'), [{ name: 'b.png' }])
  await expect(editToggle(page)).toBeDisabled()
  await page.goBack()
  await page.goBack()
  await expect(page.getByText('1 / 1', { exact: true })).toBeVisible()
  await expect(editToggle(page)).toBeDisabled()
  await expect(editToggle(page)).toHaveAttribute(
    'title',
    '「Test Comic Alpha」に追加するファイルを保存するか取り消すと、編集できます',
  )
})

test('代理ログインを終えるときも、保存していない変更があれば確認する', async ({ page }) => {
  let stopped = 0
  let me: Record<string, unknown> = {}
  await page.route('**/api/auth/me', async (route) => {
    me = await (await route.fetch()).json()
    await route.fulfill({ json: { ...me, impersonatedBy: { id: 'admin', username: '管理者' } } })
  })
  await page.route('**/api/auth/stop-impersonate', (route) => {
    stopped += 1
    return route.fulfill({ json: { ...me, impersonatedBy: null } })
  })
  await startEditing(page)
  const dialogs = answerDialogs(page)
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  const stop = page.getByRole('button', { name: '代理ログインを終了' })
  await stop.click()
  expect(dialogs.messages).toEqual(['保存していないページの変更があります。破棄しますか?'])
  expect(stopped).toBe(0)
  await expect(editor(page)).toBeVisible()

  dialogs.accept = true
  await stop.click()
  await expect(page).toHaveURL(/\/admin\/users/)
  await expect(stop).toHaveCount(0)
  expect(stopped).toBe(1)
  expect(dialogs.messages).toHaveLength(2)
})

test('編集中の矢印キーでページが変わらず、読書位置も保存しない', async ({ page }) => {
  const work = await mockWork(page, { settings: { spreadMode: 'single', rtl: false, lastReadPage: 2 } })
  await openViewer(page)
  await expect(page.getByText('2 / 4', { exact: true })).toBeVisible()
  await editToggle(page).click()
  for (const key of ['ArrowRight', 'ArrowRight', 'End']) await page.keyboard.press(key)
  await page.waitForTimeout(600)
  await editToggle(page).click()
  await expect(page.getByText('2 / 4', { exact: true })).toBeVisible()
  await page.waitForTimeout(600)
  expect(work.savedSettings).toEqual([])
})

test('編集を始める直前にめくったページも、読書位置として残る', async ({ page }) => {
  const work = await mockWork(page, { settings: { spreadMode: 'single', rtl: false, lastReadPage: 1 } })
  await openViewer(page)
  await expect(page.getByText('1 / 4', { exact: true })).toBeVisible()
  await page.keyboard.press('ArrowRight')
  await editToggle(page).click()
  await expect.poll(() => work.savedSettings).toMatchObject([{ lastReadPage: 2 }])
})

test('保存した後は、サーバーが直した読書位置を使い、元の位置を書き戻さない', async ({ page }) => {
  const work = await mockWork(page, { settings: { spreadMode: 'single', rtl: false, lastReadPage: 4 } })
  await openViewer(page)
  await expect(page.getByText('4 / 4', { exact: true })).toBeVisible()
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  work.positionAfterEdit = 3
  await button(page, '保存').click()
  await expect(page.getByText('3 / 3', { exact: true })).toBeVisible()
  await page.waitForTimeout(600)
  expect(work.savedSettings).toEqual([])
  await page.keyboard.press('ArrowLeft')
  await expect.poll(() => work.savedSettings).toMatchObject([{ lastReadPage: 2 }])
})

test('見開きでは、直した読書位置を対の先頭に揃えて開く', async ({ page }) => {
  const work = await mockWork(page, { settings: { spreadMode: 'spread', rtl: false, lastReadPage: 3 } })
  await openViewer(page)
  await expect(page.getByText('3-4 / 4', { exact: true })).toBeVisible()
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  work.positionAfterEdit = 2
  await button(page, '保存').click()
  await expect(page.getByText('1-2 / 3', { exact: true })).toBeVisible()
})

test('編集中に作品が読み直されても、編集を始めたときの版と並びを送る', async ({ page }) => {
  const work = await mockWork(page)
  await openViewer(page)
  await expect(page.getByTestId('page-viewer').getByTitle(/^Page \d+$/)).toHaveCount(4)
  let release!: () => void
  work.loadHold = new Promise((resolve) => {
    release = resolve
  })
  await dropFiles(page.getByTestId('page-viewer'), [{ name: 'b.png' }])
  const refresh = page.waitForResponse('**/api/work?*')
  await page.getByRole('region', { name: '追加するページ' }).getByRole('button', { name: '保存' }).click()
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  work.version = 'v5'
  work.names = [...work.names, '5.png']
  release()
  await refresh
  await expect.poll(() => pageNames(page)).toEqual(['2.png', '3.png', '4.png'])
  await button(page, '保存').click()
  await expect(editor(page)).toHaveCount(0)
  expect(work.edits).toEqual([
    { version: 'v1', expected: ['1.png', '2.png', '3.png', '4.png'], order: ['2.png', '3.png', '4.png'] },
  ])
})

test('保存した後に読み直せなくても、古い内容を出さずにやり直せる', async ({ page }) => {
  const work = await startEditing(page)
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  work.loadFailure = { status: 500, body: '読み込めません' }
  await button(page, '保存').click()
  await expect(page.getByText('読み込みに失敗しました: 読み込めません')).toBeVisible()
  await expect(editor(page)).toHaveCount(0)
  // 読み直せない間に、元の読書位置を書き戻さない。
  await page.waitForTimeout(600)
  expect(work.savedSettings).toEqual([])
  work.loadFailure = null
  await page.getByRole('button', { name: '読み直す' }).click()
  await expect(page.getByTestId('page-viewer').getByTitle(/^Page \d+$/)).toHaveCount(3)
})

test('動画は再生せずに並べ、1ページだけの作品は削除できない', async ({ page }) => {
  await startEditing(page, { names: ['1.webm'], kind: 'video' })
  await expect(page.getByRole('checkbox', { name: '1ページ目(動画)' })).toHaveCount(1)
  const video = editor(page).locator('video')
  await expect(video).toHaveAttribute('preload', 'metadata')
  await expect(video).not.toHaveAttribute('controls')
  await page.getByRole('checkbox').click()
  await expect(button(page, '選択を削除')).toBeDisabled()
})

test('タスクの権限が無いと編集を出さない', async ({ page }) => {
  await page.route('**/api/auth/me', async (route) => {
    const me = await (await route.fetch()).json()
    await route.fulfill({ json: { ...me, permissions: me.permissions.filter((p: string) => p !== 'tasks') } })
  })
  await mockWork(page)
  await openViewer(page)
  await expect(page.getByTestId('page-viewer')).toBeVisible()
  await expect(editToggle(page)).toHaveCount(0)
})

const notice = (page: Page) => page.getByRole('alert').filter({ hasText: 'ページの変更を保存できませんでした' })

/** 1ページ目を消して保存を押し、応答を待たせたままにする。戻り値を呼ぶと応答が返る。 */
async function holdSave(page: Page, work: MockWork) {
  const { until, release } = hold()
  work.hold = until
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  await button(page, '保存').click()
  await expect.poll(() => work.edits.length).toBe(1)
  return release
}

for (const [label, leave] of [
  ['画面の戻る', (page: Page) => page.getByRole('button', { name: '戻る' }).click()],
  ['ブラウザの戻る', (page: Page) => page.goBack()],
] as const) {
  test(`${label}で離れた後に保存が失敗したら、どの画面でも作品名と理由を出す`, async ({ page }) => {
    const work = await startEditing(page)
    answerDialogs(page).accept = true
    const release = await holdSave(page, work)
    await leave(page)
    await expect(page).toHaveURL(/\/library/)
    await expect(editor(page)).toHaveCount(0)
    work.failure = { status: 500, body: '空き容量がありません' }
    release()
    await expect(notice(page)).toContainText('Test Comic Alpha')
    await expect(notice(page)).toContainText('空き容量がありません')

    // 閉じるまで、別の画面へ移っても残る。
    await page.getByRole('link', { name: 'タスク' }).first().click()
    await expect(page).toHaveURL(/\/tasks/)
    await expect(notice(page)).toBeVisible()
    await notice(page).getByRole('button', { name: '閉じる' }).click()
    await expect(notice(page)).toHaveCount(0)
  })
}

test('編集画面が開いている間の失敗は、編集画面にだけ出す', async ({ page }) => {
  const work = await startEditing(page)
  work.failure = { status: 409, body: '読み込み直してください' }
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  await button(page, '保存').click()
  await expect(editor(page).getByRole('alert')).toBeVisible()
  await expect(notice(page)).toHaveCount(0)
})

test('保存中の作品を開き直すと、保存が終わってから新しい並びを読み込む', async ({ page }) => {
  const work = await startEditing(page, { settings: { spreadMode: 'single', rtl: false, lastReadPage: 4 } })
  answerDialogs(page).accept = true
  const release = await holdSave(page, work)
  work.positionAfterEdit = 3
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)

  // 別の作品は、待たずに開ける。
  await openFromList(page, 'Test Comic Beta')
  await expect(page.getByText('1 / 1', { exact: true })).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)

  const loads = work.loads
  await openFromList(page, 'Test Comic Alpha')
  await expect(page.getByText('ページの変更を保存しています')).toBeVisible()
  await page.waitForTimeout(600)
  expect(work.loads).toBe(loads)

  release()
  await expect(page.getByText('3 / 3', { exact: true })).toBeVisible()
  await page.waitForTimeout(600)
  expect(work.savedSettings).toEqual([])
  await expect(notice(page)).toHaveCount(0)
})

test('読書位置の保存が終わってから、ページの変更を送る', async ({ page }) => {
  const { until, release } = hold()
  const work = await mockWork(page, {
    settings: { spreadMode: 'single', rtl: false, lastReadPage: 1 },
    settingsHold: until,
  })
  await openViewer(page)
  await expect(page.getByText('1 / 4', { exact: true })).toBeVisible()
  await page.keyboard.press('ArrowRight')
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  await button(page, '保存').click()
  await expect(button(page, '保存中...')).toBeVisible()
  await expect.poll(() => work.savedSettings).toHaveLength(1)
  await page.waitForTimeout(400)
  expect(work.edits).toEqual([])
  release()
  await expect(editor(page)).toHaveCount(0)
  expect(work.edits).toHaveLength(1)
})

for (const [label, close] of [
  ['取消', (page: Page) => button(page, '取消').click()],
  ['「編集」', (page: Page) => editToggle(page).click()],
] as const) {
  test(`競合した後に${label}で閉じると、作品を読み直す`, async ({ page }) => {
    const work = await startEditing(page)
    answerDialogs(page).accept = true
    work.failure = { status: 409, body: '読み込み直してください' }
    await tile(page, 1).click()
    await button(page, '選択を削除').click()
    await button(page, '保存').click()
    await expect(button(page, '読み直す')).toBeVisible()
    work.version = 'v7'
    work.names = ['x.png', 'y.png', 'z.png']
    await close(page)
    await expect(editor(page)).toHaveCount(0)
    await expect(page.getByTestId('page-viewer').getByTitle(/^Page \d+$/)).toHaveCount(3)

    work.failure = null
    await editToggle(page).click()
    await tile(page, 1).click()
    await button(page, '選択を削除').click()
    await button(page, '保存').click()
    await expect(editor(page)).toHaveCount(0)
    expect(work.edits.at(-1)).toMatchObject({ version: 'v7', expected: ['x.png', 'y.png', 'z.png'] })
  })
}

test('編集を取り消しても、表示中のページのサムネイルが見えたままになる', async ({ page }) => {
  await page.route('**/api/work/page?*', (route) =>
    route.fulfill({
      contentType: 'image/svg+xml',
      headers: { 'cache-control': 'max-age=600' },
      body: '<svg xmlns="http://www.w3.org/2000/svg" width="420" height="600"><rect width="420" height="600" fill="teal"/></svg>',
    }),
  )
  await mockWork(page, {
    names: Array.from({ length: 40 }, (_, i) => `${i + 1}.png`),
    settings: { spreadMode: 'single', rtl: false, lastReadPage: 1 },
  })
  await openViewer(page)
  await expect(page.getByText('1 / 40', { exact: true })).toBeVisible()
  const current = page.getByTitle('Page 30', { exact: true })
  await current.click()
  await expect(page.getByText('30 / 40', { exact: true })).toBeVisible()
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '取消').click()
  await expect(page.getByText('30 / 40', { exact: true })).toBeVisible()
  await page.waitForTimeout(500)
  await expect(current).toBeInViewport({ ratio: 1 })
})

test('競合の後に読み直したら、前に始めた読み込みが届いても古い内容に戻さない', async ({ page }) => {
  const work = await mockWork(page)
  await openViewer(page)
  const rail = page.getByTestId('page-viewer').getByTitle(/^Page \d+$/)
  await expect(rail).toHaveCount(4)
  const old = await page.evaluate(async () => {
    const path = new URLSearchParams(location.search).get('path')!
    return (await fetch(`/api/work?path=${encodeURIComponent(path)}`)).json()
  })
  const { until, release } = hold()
  await page.route(
    '**/api/work?*',
    async (route) => {
      await until
      await route.fulfill({ json: old })
    },
    { times: 1 },
  )
  // ファイルを足した後の読み直しが、遅れている。
  const late = page.waitForResponse('**/api/work?*')
  await dropFiles(page.getByTestId('page-viewer'), [{ name: 'b.png' }])
  await page.getByRole('region', { name: '追加するページ' }).getByRole('button', { name: '保存' }).click()
  await editToggle(page).click()
  await tile(page, 1).click()
  await button(page, '選択を削除').click()
  work.failure = { status: 409, body: '読み込み直してください' }
  await button(page, '保存').click()
  work.version = 'v7'
  work.names = ['x.png', 'y.png']
  await button(page, '読み直す').click()
  await expect.poll(() => pageNames(page)).toEqual(['x.png', 'y.png'])
  release()
  await late
  await button(page, '取消').click()
  await page.waitForTimeout(300)
  await expect(rail).toHaveCount(2)
})
