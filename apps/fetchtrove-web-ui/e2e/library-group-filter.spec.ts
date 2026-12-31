import { expect, test } from '@playwright/test'
import type { LibraryGroup, LibraryGroupsResult, SourceGroup } from '../src/types'

// 取得元を選んだときのクリエイター別フォルダ一覧を、検索欄の`author:`で絞り込める
// こと(以前の別欄の「クリエイター名で絞り込み」の代わり)。フィクスチャの作品には
// 取得元URLが無いため、取得元とフォルダ一覧はモックし、検索語がサーバーへ渡る
// ことを確かめる(絞り込み自体はサーバーのテストで確かめている)。

const SOURCE: SourceGroup = { host: 'creators.example', label: 'Creators' }

const group = (key: string, author: string | null, count: number): LibraryGroup => ({
  key,
  author,
  count,
  thumbnailUrl: null,
  iconUrl: null,
  creatorUrl: null,
  latestAt: 0,
})

test.beforeEach(async ({ page }) => {
  await page.route('**/api/sites', (route) => route.fulfill({ json: [SOURCE] }))
  await page.route('**/api/library/groups?*', (route) => {
    const q = new URL(route.request().url()).searchParams.get('q') ?? ''
    const groups = [
      group('/alpha/user/1', 'さくらABC', 3),
      group('/beta/user/22', 'Hanako', 2),
      group('/alpha/user/3', 'Taro', 1),
    ]
    const body: LibraryGroupsResult = {
      grouping: 'creator',
      groups: q === 'author:hana' ? groups.filter((g) => g.author === 'Hanako') : groups,
    }
    return route.fulfill({ json: body })
  })
  await page.goto('/library')
  await page.getByRole('link', { name: SOURCE.label }).click()
  // 作品一覧はモックしていない(取得元が架空なので0件になる)ため、フォルダ数だけ見る。
  await expect(page.getByText(/^3フォルダ \//)).toBeVisible()
})

test('検索欄の author: でフォルダを絞り込める', async ({ page }) => {
  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('author:hana')

  await expect(page.getByRole('button', { name: /Hanakoのフォルダ/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /さくらABCのフォルダ/ })).not.toBeVisible()
  await expect(page.getByText(/^1フォルダ \//)).toBeVisible()
  await expect(page.getByTestId('search-term-chip')).toHaveText(/作者:\s*hana/)
})

test('以前のフォルダの絞り込みのURL(gq)は author: として開く', async ({ page }) => {
  await page.goto('/library?source=creators.example&gq=hana')
  await expect(page.getByPlaceholder('タイトル・タグ・作者で検索')).toHaveValue('author:hana')
  await expect(page.getByRole('button', { name: /Hanakoのフォルダ/ })).toBeVisible()
  await expect(page.getByText(/^1フォルダ \//)).toBeVisible()
})
