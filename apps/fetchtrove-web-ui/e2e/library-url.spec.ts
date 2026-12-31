import { expect, test } from '@playwright/test'
import type { LibraryGroup, LibraryGroupsResult, SourceGroup } from '../src/types'

// 作品一覧の表示内容(絞り込み・並び替え・開いているフォルダ)がURLと対応すること。
// フィクスチャの3件(library.spec.ts参照)を使う。

test('絞り込みがURLに反映され、そのURLを開くと同じ表示になる', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()

  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('tag:beta')
  await page.keyboard.press('Enter')
  await page.getByLabel('並び替え').selectOption('pageCount')
  await expect(page).toHaveURL(/\/library\?q=tag%3Abeta&sort=pageCount$/)

  await page.goto('/library?q=Alpha&order=desc')
  await expect(page.getByPlaceholder('タイトル・タグ・作者で検索')).toHaveValue('Alpha')
  await expect(page.getByRole('button', { name: '降順 ↓' })).toBeVisible()
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
})

test('ブラウザの戻る/進むで直前の絞り込みに戻れる', async ({ page }) => {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()

  await page.getByLabel('並び替え').selectOption('pageCount')
  await expect(page).toHaveURL(/\/library\?sort=pageCount$/)

  await page.goBack()
  await expect(page).toHaveURL(/\/library$/)
  await expect(page.getByText('3 / 3件')).toBeVisible()

  await page.goForward()
  await expect(page).toHaveURL(/\/library\?sort=pageCount$/)
  await expect(page.getByLabel('並び替え')).toHaveValue('pageCount')
})

test('検索欄の入力では履歴を積まない', async ({ page }) => {
  await page.goto('/library')
  await page.getByLabel('並び替え').selectOption('author')
  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('Alpha')
  await expect(page).toHaveURL(/\/library\?q=Alpha&sort=author$/)

  await page.goBack()
  await expect(page).toHaveURL(/\/library$/)
})

test('以前の種別の選択欄のURLは、検索語の is: に書き換えて開く', async ({ page }) => {
  await page.goto('/library?kind=video&progress=done')
  await expect(page).toHaveURL(/\/library\?q=is%3Avideo$/)
  await expect(page.getByPlaceholder('タイトル・タグ・作者で検索')).toHaveValue('is:video')
  await expect(page.getByText('1 / 1件')).toBeVisible()
})

test('以前のタグ検索のURLも開け、作品を開いて戻ると絞り込みが残っている', async ({ page }) => {
  // 以前は別欄だったタグ検索(`tag=`)は、検索語の`tag:`に書き換えて開く。
  await page.goto('/library?tag=alpha')
  await expect(page).toHaveURL(/\/library\?q=tag%3Aalpha$/)
  await expect(page.getByPlaceholder('タイトル・タグ・作者で検索')).toHaveValue('tag:alpha')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()
  await page.getByText('ビューアを開く', { exact: true }).click()
  await expect(page).toHaveURL(/\/viewer\?/)
  await page.goBack()
  await expect(page).toHaveURL(/\/library\?q=tag%3Aalpha$/)
  await expect(page.getByText('1 / 1件')).toBeVisible()

  // サイドバーの「ライブラリ」(条件無しの/library)から来ても、直前の表示を続ける。
  await page.getByText('ビューアを開く', { exact: true }).click()
  await expect(page).toHaveURL(/\/viewer\?/)
  await page.getByRole('link', { name: 'ライブラリ' }).click()
  await expect(page).toHaveURL(/\/library\?q=tag%3Aalpha$/)
  await expect(page.getByText('1 / 1件')).toBeVisible()
})

test.describe('取得元のフォルダ', () => {
  const SOURCE: SourceGroup = { host: 'creators.example', label: 'Creators' }
  const group = (key: string, author: string): LibraryGroup => ({
    key,
    author,
    count: 1,
    thumbnailUrl: null,
    iconUrl: null,
    creatorUrl: null,
    latestAt: 0,
  })

  test.beforeEach(async ({ page }) => {
    await page.route('**/api/sites', (route) => route.fulfill({ json: [SOURCE] }))
    await page.route('**/api/library/groups?*', (route) => {
      const body: LibraryGroupsResult = {
        grouping: 'creator',
        groups: [group('/alpha/user/1', 'さくらABC'), group('/alpha/user/3', 'Taro')],
      }
      return route.fulfill({ json: body })
    })
  })

  test('取得元とフォルダがURLに反映され、URLから直接開ける', async ({ page }) => {
    await page.goto('/library')
    await page.getByRole('link', { name: SOURCE.label }).click()
    await expect(page).toHaveURL(/\/library\?source=creators\.example$/)

    await page.getByRole('button', { name: /Taroのフォルダ/ }).click()
    await expect(page).toHaveURL(/\/library\?source=creators\.example&group=%2Falpha%2Fuser%2F3$/)

    // URLが変わった直後に戻っても、画面が取り残されない(待ちを挟まずに戻る)。
    await page.goBack()
    await expect(page.getByRole('button', { name: /さくらABCのフォルダ/ })).toBeVisible()
    await expect(page).toHaveURL(/\/library\?source=creators\.example$/)

    await page.goForward()
    await expect(page.getByText('Taro', { exact: true })).toBeVisible()
    await expect(page).toHaveURL(/&group=%2Falpha%2Fuser%2F3$/)

    await page.goto('/library?source=creators.example&group=%2Falpha%2Fuser%2F1')
    await expect(page.getByRole('button', { name: SOURCE.label })).toBeVisible()
    await expect(page.getByText('さくらABC', { exact: true })).toBeVisible()
    await expect(page.getByText('取得元: Creators')).toBeVisible()
  })
})
