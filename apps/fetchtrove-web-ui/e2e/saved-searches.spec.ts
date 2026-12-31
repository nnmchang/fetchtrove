import { expect, test } from '@playwright/test'

// 作品一覧の検索条件を保存し、専用画面(保存した検索)から探して開く・名前を
// 変える・削除する。他のテストと同じユーザー・DBを並行して使うため、
// 名前はテストごとに一意にし、件数そのものは見ない。

test('作品一覧で保存した条件を、保存した検索の画面から開ける', async ({ page }) => {
  const name = `e2e-open-${Date.now()}`
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await page.getByPlaceholder('タイトル・タグ・作者で検索').fill('tag:beta')
  await page.keyboard.press('Enter')
  await page.getByLabel('並び替え').selectOption('pageCount')
  await page.getByLabel('保存する名前').fill(name)
  await page.getByRole('button', { name: 'この条件を保存' }).click()
  await expect(page.getByRole('status')).toHaveText(`「${name}」を保存しました`)

  // 一覧の条件を外してから、専用画面経由で開き直す。
  await page.getByRole('button', { name: 'クリア' }).click()
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await page.getByRole('link', { name: /保存した検索/ }).first().click()
  await expect(page).toHaveURL(/\/library\/saved-searches$/)
  const row = page.getByTestId('saved-search-row').filter({ hasText: name })
  await expect(row).toContainText('tag:beta')
  await expect(row).toContainText('並び替え: ページ数 ↑')

  await row.getByRole('link', { name }).click()
  await expect(page).toHaveURL(/\/library\?q=tag%3Abeta&sort=pageCount$/)
  await expect(page.getByPlaceholder('タイトル・タグ・作者で検索')).toHaveValue('tag:beta')
})

test('既定の条件を保存したものも、直前の絞り込みを残さずに開く', async ({ page }) => {
  const name = `e2e-default-${Date.now()}`
  await page.goto('/library')
  await page.getByLabel('保存する名前').fill(name)
  await page.getByRole('button', { name: 'この条件を保存' }).click()
  await expect(page.getByRole('status')).toBeVisible()

  await page.goto('/library?q=Alpha')
  await expect(page.getByText('1 / 1件')).toBeVisible()
  await page.goto('/library/saved-searches')
  await page.getByTestId('saved-search-row').filter({ hasText: name }).getByRole('link', { name }).click()
  await expect(page).toHaveURL(/\/library$/)
  await expect(page.getByText('3 / 3件')).toBeVisible()
})

test('名前で絞り込み、名前の変更と削除ができる', async ({ page }) => {
  const stamp = Date.now()
  const name = `e2e-manage-${stamp}`
  const renamed = `e2e-renamed-${stamp}`
  await page.goto('/library')
  await page.getByLabel('保存する名前').fill(name)
  await page.getByRole('button', { name: 'この条件を保存' }).click()
  await expect(page.getByRole('status')).toBeVisible()

  await page.goto('/library/saved-searches')
  await page.getByLabel('名前・検索語で絞り込み').fill(`manage-${stamp}`)
  await expect(page.getByTestId('saved-search-row')).toHaveCount(1)

  await page.getByRole('button', { name: `${name}の名前を変更` }).click()
  await page.getByLabel('新しい名前').fill(renamed)
  await page.keyboard.press('Enter')
  await page.getByLabel('名前・検索語で絞り込み').fill(`renamed-${stamp}`)
  await expect(page.getByTestId('saved-search-row')).toHaveCount(1)
  await expect(page.getByRole('link', { name: renamed })).toBeVisible()

  // 名前の変更はサーバーに保存されている(再読み込みしても残る)。
  await page.reload()
  await page.getByLabel('名前・検索語で絞り込み').fill(`renamed-${stamp}`)
  await expect(page.getByRole('link', { name: renamed })).toBeVisible()

  page.once('dialog', (dialog) => void dialog.accept())
  await page.getByRole('button', { name: `${renamed}を削除` }).click()
  await expect(page.getByText('一致するものはありません')).toBeVisible()
})
