import { expect, test, type Page } from '@playwright/test'
import { dropFiles } from './drop'

// ライブラリのフォルダは他のテストと共有しているため、送信は差し替える(実際の保存は
// サーバー側のテスト(`append.rs`・`router.rs`)で確かめる)。

const SAVED = { pageCount: 3, addedPages: 1, addedAttachments: 0, thumbnailChanged: false }

async function selectWork(page: Page, title: string) {
  await page.goto('/library')
  await page.getByRole('button', { name: new RegExp(title) }).click()
  return page.getByRole('region', { name: `${title}の詳細` })
}

const staged = (page: Page) => page.getByRole('region', { name: '追加するページ' })

test('詳細にドロップしたページは、保存を押すまで送らない', async ({ page }) => {
  const bodies: string[] = []
  await page.route('**/api/work/pages', async (route) => {
    bodies.push(route.request().postData() ?? '')
    await route.fulfill({ json: { ...SAVED, thumbnailChanged: true } })
  })
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: 'b.png' }, { name: 'a.png' }])
  await expect(staged(page).getByRole('listitem')).toHaveText([/3.*a\.png/, /4.*b\.png/])
  await expect(page.getByRole('dialog')).toHaveCount(0)
  await staged(page).getByRole('button', { name: 'a.pngを外す' }).click()
  await expect(staged(page).getByRole('listitem')).toHaveText([/3.*b\.png/])
  expect(bodies).toHaveLength(0)

  await staged(page).getByRole('button', { name: '保存' }).click()
  await expect(staged(page)).toHaveCount(0)
  await expect(detail.getByText('3ページ')).toBeVisible()
  await expect(detail.locator('img').first()).toHaveAttribute('src', /&v=\d+/)
  expect(bodies).toHaveLength(1)
  expect(bodies[0]).toMatch(/name="path"[^]*Test Comic Alpha\.cbz[^]*filename="b\.png"/)
  expect(bodies[0]).not.toContain('a.png')
})

test('コミックにzipを落とすと、新しい作品としての追加を案内する', async ({ page }) => {
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: 'x.mp3' }])
  await expect(staged(page).getByRole('alert')).toHaveText('コミックに追加できるのは画像だけです: x.mp3')
  await expect(staged(page).getByRole('button', { name: '新しい作品として追加' })).toHaveCount(0)

  await dropFiles(detail, [{ name: 'x.zip' }, { name: '1.png' }])
  await expect(staged(page).getByRole('alert')).toContainText('x.zip')
  await expect(staged(page).getByRole('listitem')).toHaveText([/1\.png/])
  await staged(page).getByRole('button', { name: '新しい作品として追加' }).click()
  await expect(page.getByRole('dialog', { name: '作品を追加' }).getByRole('listitem')).toHaveText([/x\.zip/])
})

test('ギャラリーではzipを添付ファイルとして仮登録する', async ({ page }) => {
  const detail = await selectWork(page, 'Test Video Gamma')
  await dropFiles(detail, [{ name: 'x.zip' }, { name: '3.png' }])
  await expect(staged(page).getByRole('listitem')).toHaveText([/3.*3\.png/, /添付.*x\.zip/])
})

test('保存に失敗したら理由を出し、仮登録を残す', async ({ page }) => {
  await page.route('**/api/work/pages', (route) => route.fulfill({ status: 404, body: '作品が見つかりません' }))
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: '1.png' }])
  await staged(page).getByRole('button', { name: '保存' }).click()
  await expect(staged(page).getByRole('alert')).toHaveText('作品が見つかりません')
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
})

test('未保存のまま別の作品・別の画面へ移るときは確認する', async ({ page }) => {
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: '1.png' }])
  const messages: string[] = []
  let accept = false
  page.on('dialog', (dialog) => {
    messages.push(dialog.message())
    return accept ? dialog.accept() : dialog.dismiss()
  })
  const leave = [
    page.getByRole('button', { name: /Test Comic Beta/ }),
    detail.getByRole('button', { name: '閉じる' }),
    detail.getByText('ビューアを開く', { exact: true }),
    page.getByRole('link', { name: 'タスク' }).first(),
  ]
  for (const [index, target] of leave.entries()) {
    await target.click()
    expect(messages).toHaveLength(index + 1)
    await expect(staged(page).getByRole('listitem')).toHaveCount(1)
    await expect(page).toHaveURL(/\/library/)
  }
  accept = true
  await leave[0].click()
  await expect(page.getByRole('region', { name: 'Test Comic Betaの詳細' })).toBeVisible()
  await expect(staged(page)).toHaveCount(0)
  expect(new Set(messages)).toEqual(new Set(['保存していないファイルがあります。破棄しますか?']))
})

test('絞り込みで詳細が消えても仮登録は残り、選び直すと表示する', async ({ page }) => {
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: '1.png' }])
  const search = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await search.fill('Beta')
  await search.press('Enter')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await search.fill('')
  await search.press('Enter')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()
  await expect(staged(page).getByRole('listitem')).toHaveText([/1\.png/])
})

test('低い画面でも、ドロップしたら仮登録の欄が見える', async ({ page }) => {
  await page.setViewportSize({ width: 1280, height: 560 })
  const detail = await selectWork(page, 'Test Comic Alpha')
  await dropFiles(detail, [{ name: '1.png' }])
  await expect(staged(page).getByRole('button', { name: '保存' })).toBeInViewport()
})

test('一覧を通って詳細にドロップしても、一覧側の案内は残らない', async ({ page }) => {
  const detail = await selectWork(page, 'Test Comic Alpha')
  const list = page.getByTestId('library-drop-area')
  await dropFiles(detail, [{ name: '1.png' }], [list])
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
  await expect(page.getByText('ドロップして新しい作品として追加')).toHaveCount(0)
  await expect(page.getByText('ドロップしてこの作品に追加')).toHaveCount(0)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

/** `Test Video Gamma`を、ギャラリーの作品としてビューアで開く。 */
async function openGallery(page: Page) {
  let saves = 0
  await page.route('**/api/work?*', async (route) => {
    const work = await (await route.fetch()).json()
    // 保存した後は、足したページが返る。
    const added = Array.from({ length: saves }, (_, i) => ({ ...work.pages[1], index: work.pages.length + i }))
    await route.fulfill({ json: { ...work, kind: 'illustration', pages: [...work.pages, ...added] } })
  })
  await page.route('**/api/work/pages', async (route) => {
    saves += 1
    await route.fulfill({ json: SAVED })
  })
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Video Gamma/ }).click()
  await page.getByText('ビューアを開く', { exact: true }).click()
  await expect(page).toHaveURL(/\/viewer/)
  await expect(page.locator('video')).toHaveCount(1)
  return page.getByTestId('gallery-viewer')
}

test('ギャラリーにドロップして保存すると、開いたままページが増える', async ({ page }) => {
  const gallery = await openGallery(page)
  await dropFiles(gallery, [{ name: 'b.webm' }, { name: 'x.zip' }])
  await expect(staged(page).getByRole('listitem')).toHaveText([/3.*b\.webm/, /添付.*x\.zip/])
  await expect(staged(page).getByRole('button', { name: '保存' })).toBeInViewport()
  const attachments = page.waitForRequest('**/api/work/attachments?*')
  await staged(page).getByRole('button', { name: '保存' }).click()
  await expect(page.locator('video')).toHaveCount(2)
  await expect(staged(page)).toHaveCount(0)
  await attachments
})

test('ギャラリーで未保存のまま離れるときは確認する', async ({ page }) => {
  const gallery = await openGallery(page)
  await dropFiles(gallery, [{ name: 'b.webm' }])
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
  let asked = 0
  page.on('dialog', (dialog) => {
    asked += 1
    return dialog.dismiss()
  })
  await page.getByRole('button', { name: '戻る' }).click()
  await page.keyboard.press('Escape')
  await page.getByRole('link', { name: 'タスク' }).first().click()
  await expect.poll(() => asked).toBe(3)
  await expect(page).toHaveURL(/\/viewer/)
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
})

test('ギャラリーの拡大表示をEscで閉じても、一覧へは戻らない', async ({ page }) => {
  await openGallery(page)
  await page.getByRole('button', { name: '1枚目を拡大表示' }).click()
  await page.keyboard.press('Escape')
  await page.waitForTimeout(300)
  await expect(page).toHaveURL(/\/viewer/)
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)
})

/** `Test Comic Alpha`(2ページ)を、ページ送りのビューアで開く。 */
async function openComic(page: Page) {
  let saves = 0
  // 表示設定と読書位置は、他のテストと共有しているサーバーに残さない。
  await page.route('**/api/work/viewer-settings', (route) => route.fulfill({ status: 204 }))
  await page.route('**/api/work?*', async (route) => {
    const work = await (await route.fetch()).json()
    const added = Array.from({ length: saves }, (_, i) => ({ ...work.pages[0], index: work.pages.length + i }))
    await route.fulfill({ json: { ...work, pages: [...work.pages, ...added] } })
  })
  await page.route('**/api/work/pages', async (route) => {
    saves += 1
    await route.fulfill({ json: SAVED })
  })
  await selectWork(page, 'Test Comic Alpha')
  await page.getByText('ビューアを開く', { exact: true }).click()
  await expect(page).toHaveURL(/\/viewer/)
  const viewer = page.getByTestId('page-viewer')
  await expect(viewer.getByTitle(/^Page \d+$/)).toHaveCount(2)
  return viewer
}

test('コミックを開いた画面にドロップして保存すると、開いたままページが増える', async ({ page }) => {
  const viewer = await openComic(page)
  await dropFiles(viewer, [{ name: 'b.png' }, { name: 'x.zip' }])
  await expect(staged(page).getByRole('listitem')).toHaveText([/3.*b\.png/])
  await expect(staged(page).getByRole('alert')).toHaveText('コミックに追加できるのは画像だけです: x.zip')
  await expect(staged(page).getByRole('button', { name: '保存' })).toBeInViewport()
  await staged(page).getByRole('button', { name: '保存' }).click()
  await expect(viewer.getByTitle(/^Page \d+$/)).toHaveCount(3)
  await expect(staged(page)).toHaveCount(0)
  await expect(page).toHaveURL(/\/viewer/)
})

test('コミックを開いた画面から未保存のまま離れるときは確認する', async ({ page }) => {
  const viewer = await openComic(page)
  await dropFiles(viewer, [{ name: 'b.png' }])
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
  let asked = 0
  page.on('dialog', (dialog) => {
    asked += 1
    return dialog.dismiss()
  })
  await page.getByRole('button', { name: '戻る' }).click()
  await page.keyboard.press('Escape')
  await expect.poll(() => asked).toBe(2)
  await expect(page).toHaveURL(/\/viewer/)
  await expect(staged(page).getByRole('listitem')).toHaveCount(1)
})
