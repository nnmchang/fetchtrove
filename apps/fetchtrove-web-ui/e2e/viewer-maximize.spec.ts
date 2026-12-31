import { expect, test, type Page } from '@playwright/test'
import { editToggle, editor, mockWork, openFromList, openViewer } from './pageEditMock'

// ページ送りのビューアの「最大化」(サイドバーを隠す)と、操作欄を隠す切り替え。

const viewer = (page: Page) => page.getByTestId('page-viewer')
const sidebar = (page: Page) => page.getByRole('navigation')
const maximize = (page: Page) => page.getByRole('button', { name: '最大化', exact: true })
const restore = (page: Page) => page.getByRole('button', { name: '最大化を解除' })
const hideControls = (page: Page) => page.getByRole('button', { name: '操作欄を隠す' })
const showControls = (page: Page) => page.getByRole('button', { name: '操作欄を表示' })
const thumbnails = (page: Page) => page.getByRole('img', { name: /thumbnail/ })
const width = async (page: Page) => (await viewer(page).boundingBox())!.width

test('最大化すると、サイドバーが隠れてビューアが全幅になる', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await expect(sidebar(page)).toBeVisible()
  const windowWidth = page.viewportSize()!.width
  expect(await width(page)).toBeLessThan(windowWidth)

  await maximize(page).click()
  await expect(sidebar(page)).toBeHidden()
  expect(await width(page)).toBe(windowWidth)
  // ブラウザの全画面機能は使わない。
  expect(await page.evaluate(() => document.fullscreenElement)).toBeNull()

  // ページをめくっても続く。
  await page.keyboard.press('End')
  await expect(page.getByText('3-4 / 4', { exact: true })).toBeVisible()
  await expect(sidebar(page)).toBeHidden()

  await restore(page).click()
  await expect(sidebar(page)).toBeVisible()
  await page.keyboard.press('m')
  await expect(sidebar(page)).toBeHidden()
  await page.keyboard.press('m')
  await expect(sidebar(page)).toBeVisible()
})

test('操作欄を隠すと、ツールバー・サムネイル・スライダーが消え、ボタンで戻せる', async ({ page }) => {
  await mockWork(page, { settings: { spreadMode: 'single' } })
  await openViewer(page)
  await expect(thumbnails(page)).toHaveCount(4)

  await hideControls(page).click()
  await expect(thumbnails(page)).toHaveCount(0)
  await expect(page.getByRole('button', { name: '戻る' })).toBeHidden()
  await expect(page.getByRole('slider')).toBeHidden()
  // 右→左の漫画では、左が次のページ。
  await page.keyboard.press('ArrowLeft')
  await expect(page.getByRole('img', { name: 'ページ 2' })).toBeVisible()

  // 戻すボタンを押しても、ページはめくられない。
  await showControls(page).click()
  await expect(page.getByText('2 / 4', { exact: true })).toBeVisible()
  await expect(thumbnails(page)).toHaveCount(4)
  await page.keyboard.press('h')
  await expect(thumbnails(page)).toHaveCount(0)
})

test('Escは、操作欄を戻す・最大化を解除する・前の画面へ戻るの順に1つずつ効く', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await expect(maximize(page)).toBeVisible()
  await page.keyboard.press('m')
  await page.keyboard.press('h')
  await expect(showControls(page)).toBeVisible()

  await page.keyboard.press('Escape')
  await expect(restore(page)).toBeVisible()
  await expect(sidebar(page)).toBeHidden()
  await page.keyboard.press('Escape')
  await expect(sidebar(page)).toBeVisible()
  await expect(page).toHaveURL(/\/viewer/)
  await page.keyboard.press('Escape')
  await expect(page).toHaveURL(/\/library/)
})

test('別の画面へ移るとサイドバーが戻り、開き直しても最大化しない', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await maximize(page).click()
  await page.getByRole('button', { name: '戻る' }).click()
  await expect(page).toHaveURL(/\/library/)
  await expect(sidebar(page)).toBeVisible()

  await openFromList(page, 'Test Comic Alpha')
  await expect(maximize(page)).toBeVisible()
  await expect(sidebar(page)).toBeVisible()
})

test('ページの編集を始めると、最大化を解除する', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await maximize(page).click()
  await editToggle(page).click()
  await expect(editor(page)).toBeVisible()
  await expect(sidebar(page)).toBeVisible()
  await editToggle(page).click()
  await expect(maximize(page)).toBeVisible()
})
