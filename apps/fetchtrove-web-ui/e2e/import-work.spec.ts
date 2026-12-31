import { fileURLToPath } from 'node:url'
import { expect, test, type Page } from '@playwright/test'
import { dropFiles } from './drop'

// ライブラリのフォルダは他のテストと共有していて、作品を増やすと件数の確認が失敗する。
// そのため送信は差し替える(実際の保存はサーバー側のテスト(`router.rs`)で確かめる)。

const clip = fileURLToPath(new URL('./fixtures/output/Test Video Gamma/001.webm', import.meta.url))
const png = { mimeType: 'image/png', buffer: Buffer.from('png') }

async function openDialog(page: Page) {
  await page.goto('/library')
  await page.getByRole('button', { name: '作品を追加' }).click()
  return page.getByRole('dialog', { name: '作品を追加' })
}

test('画像をまとめて1つの作品として、番号順に送る', async ({ page }) => {
  let body = ''
  await page.route('**/api/library/imports', async (route) => {
    body = route.request().postData() ?? ''
    await route.fulfill({ json: { path: '/lib/作品.cbz' } })
  })
  const dialog = await openDialog(page)
  await expect(dialog.getByRole('button', { name: '保存' })).toBeDisabled()
  await dialog.locator('input[type=file]').first().setInputFiles([
    { name: '10.png', ...png },
    { name: '2.png', ...png },
  ])
  await expect(dialog.getByRole('listitem')).toHaveText([/2\.png/, /10\.png/])

  // ファイル選択をやめても、ダイアログは閉じない。
  await dialog.locator('input[type=file]').first().dispatchEvent('cancel', { bubbles: true })
  await dialog.getByLabel('タイトル').fill('テスト作品')
  await dialog.getByLabel('タグ').fill('a、b')
  await dialog.getByRole('button', { name: '保存' }).click()

  await expect(page.getByRole('status').getByText('1件の作品を保存しました。')).toBeVisible()
  await expect(dialog).not.toBeVisible()
  expect(body).toContain('"title":"テスト作品"')
  expect(body).toContain('"tags":["a","b"]')
  // 画像だけでもコミックにはせず、ギャラリーにする。
  expect(body).toContain('"kind":"illustration"')
  expect(body.indexOf('name="work"')).toBeLessThan(body.indexOf('filename="2.png"'))
  expect(body.indexOf('filename="2.png"')).toBeLessThan(body.indexOf('filename="10.png"'))
})

test('cbzは1ファイルずつ登録し、失敗したら残りをやり直せる', async ({ page }) => {
  let count = 0
  await page.route('**/api/library/imports', async (route) => {
    count += 1
    if (count === 2) await route.fulfill({ status: 400, body: '開けません' })
    else await route.fulfill({ json: { path: `/lib/${count}.cbz` } })
  })
  const dialog = await openDialog(page)
  const cbz = { mimeType: 'application/octet-stream', buffer: Buffer.from('zip') }
  await dialog.locator('input[type=file]').first().setInputFiles([
    { name: 'a.cbz', ...cbz },
    { name: 'b.cbz', ...cbz },
  ])
  await dialog.getByRole('button', { name: '2件を保存' }).click()
  await expect(dialog.getByRole('alert')).toHaveText('b.cbz: 開けません')
  await expect(dialog.getByRole('listitem')).toHaveText([/b\.cbz/])
})

test('動画だけの作品には、動画から切り出したサムネイルを付けて送る', async ({ page }) => {
  let body = ''
  await page.route('**/api/library/imports', async (route) => {
    body = route.request().postDataBuffer()?.toString('latin1') ?? ''
    await route.fulfill({ json: { path: '/lib/clip' } })
  })
  const dialog = await openDialog(page)
  await dialog.locator('input[type=file]').first().setInputFiles(clip)
  await dialog.getByRole('button', { name: '保存' }).click()
  await expect(dialog).not.toBeVisible()
  expect(body).toMatch(/name="thumbnail"[^]*?image\/jpeg\r\n\r\n\xff\xd8/)
})

test('サムネイルを読み込めない作品には「no image」と出す', async ({ page }) => {
  await page.route('**/api/library/thumbnail?*', (route) => route.fulfill({ status: 404 }))
  await page.goto('/library')
  await expect(page.getByText('no image').first()).toBeVisible()
})

test('一覧にドロップすると、ファイルが入った登録ダイアログが開く', async ({ page }) => {
  await page.goto('/library')
  await dropFiles(page.getByTestId('library-drop-area'), [{ name: '10.png' }, { name: '2.png' }])
  const dialog = page.getByRole('dialog', { name: '作品を追加' })
  await expect(dialog.getByRole('listitem')).toHaveText([/2\.png/, /10\.png/])

  // 閉じてから開き直すと、前にドロップしたものは残っていない。
  await dialog.getByRole('button', { name: 'キャンセル' }).click()
  await page.getByRole('button', { name: '作品を追加' }).click()
  await expect(dialog.getByRole('listitem')).toHaveCount(0)
})

test('詳細が未選択なら、詳細欄へのドロップも登録になる', async ({ page }) => {
  await page.goto('/library')
  await dropFiles(page.getByText('作品を選択すると'), [{ name: 'a.cbz' }])
  await expect(page.getByRole('dialog', { name: '作品を追加' }).getByRole('listitem')).toHaveText([/a\.cbz/])
})

test('ダイアログを開いている間のドロップは、ダイアログにだけ入る', async ({ page }) => {
  const dialog = await openDialog(page)
  await dropFiles(dialog.getByText('ここにドロップもできます'), [{ name: '1.png' }])
  await expect(dialog.getByRole('listitem')).toHaveText([/1\.png/])
  await expect(page.getByRole('dialog')).toHaveCount(1)
})

test('一覧のサムネイルをドラッグしても、登録ダイアログは開かない', async ({ page }) => {
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).dispatchEvent('dragstart')
  await dropFiles(page.getByTestId('library-drop-area'), [{ name: 'thumbnail.png' }])
  await page.waitForTimeout(200)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('タスクの権限が無ければ、ドロップしても登録ダイアログは開かない', async ({ page }) => {
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch()
    const user = await response.json()
    await route.fulfill({ json: { ...user, permissions: user.permissions.filter((p: string) => p !== 'tasks') } })
  })
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await dropFiles(page.getByTestId('library-drop-area'), [{ name: '1.png' }])
  await page.waitForTimeout(200)
  await expect(page.getByRole('dialog')).toHaveCount(0)
})

test('画像だけでも種別の初期値はギャラリーで、動画を含むと漫画は選べない', async ({ page }) => {
  let body = ''
  await page.route('**/api/library/imports', async (route) => {
    body = route.request().postDataBuffer()?.toString('latin1') ?? ''
    await route.fulfill({ json: { path: '/lib/clip' } })
  })
  const dialog = await openDialog(page)
  const input = dialog.locator('input[type=file]').first()
  await input.setInputFiles([{ name: '1.png', ...png }, { name: '2.png', ...png }])
  const kind = dialog.getByLabel('種別')
  await expect(kind).toHaveValue('illustration')
  await kind.selectOption('manga')
  await expect(kind).toHaveValue('manga')
  await input.setInputFiles(clip)
  await expect(kind).toHaveValue('illustration')
  await expect(dialog.getByRole('option', { name: /漫画/ })).toHaveAttribute('disabled')
  await dialog.getByRole('button', { name: '保存' }).click()
  await expect(dialog).not.toBeVisible()
  expect(body).toContain('"kind":"illustration"')
})
