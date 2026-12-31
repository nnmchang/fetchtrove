import fs from 'node:fs'
import path from 'node:path'
import { expect, test, type Page } from '@playwright/test'
import type { LibraryGroupsResult, MoveResult, SourceGroup } from '../src/types'
import { runDir, USER_FOLDERS_LIBRARY } from './paths'

// ユーザーが作ったフォルダ。ライブラリは他のテストと共有のため、APIは差し替えて実際の
// フォルダは作らない(最後の1件だけ、専用のライブラリを作って通す)。作品はフィクスチャの3件(library.spec.ts参照)を使う。

const SOURCE: SourceGroup = { host: 'creators.example', label: 'Creators' }

const sidebar = (page: Page) => page.getByRole('navigation').first()
const folderLink = (page: Page, name: string) => sidebar(page).getByRole('link', { name, exact: true })
const addButton = (page: Page) => sidebar(page).getByRole('button', { name: 'フォルダを作る' })
const dialog = (page: Page) => page.getByRole('dialog', { name: 'フォルダを作る' })
const unlistButton = (page: Page) => page.getByRole('button', { name: 'サイドバーから外す' })

const renameButton = (page: Page) => page.getByRole('button', { name: '名前を変更' })
const renameDialog = (page: Page) => page.getByRole('dialog', { name: 'フォルダの名前を変更' })

type Created = { name: string; adopt: boolean }

/** フォルダのAPIを差し替える。`existing`は、ディスクにあるがサイドバーには出していないフォルダ。 */
async function mockFolders(page: Page, initial: string[], existing: string[] = []) {
  let folders = [...initial]
  const created: Created[] = []
  await page.route('**/api/sites', (route) => route.fulfill({ json: [SOURCE] }))
  await page.route(/\/api\/library\/folders(\?|$)/, (route) => {
    const request = route.request()
    if (request.method() === 'GET') return route.fulfill({ json: folders })
    if (request.method() === 'DELETE') {
      const name = new URL(request.url()).searchParams.get('name')
      folders = folders.filter((f) => f !== name)
      return route.fulfill({ status: 204 })
    }
    if (request.method() === 'PATCH') {
      const { name, newName } = request.postDataJSON() as { name: string; newName: string }
      if (folders.includes(newName)) return route.fulfill({ status: 409, body: `「${newName}」は既にあります` })
      folders = folders.map((f) => (f === name ? newName : f))
      return route.fulfill({ json: { name: newName } })
    }
    const { name, adopt } = request.postDataJSON() as Created
    created.push({ name, adopt })
    const listed = folders.includes(name)
    if (listed || (existing.includes(name) && !adopt)) return route.fulfill({ status: 409, json: { name, listed } })
    folders.push(name)
    return route.fulfill({ json: { name } })
  })
  await page.route('**/api/library/groups?*', (route) => {
    const body: LibraryGroupsResult = {
      grouping: 'author',
      groups: [
        { key: '作者A', author: '作者A', count: 3, thumbnailUrl: null, iconUrl: null, creatorUrl: null, latestAt: 0 },
      ],
    }
    return route.fulfill({ json: body })
  })
  // 実際には無いフォルダなので、作品はフォルダを外して取る。
  await page.route('**/api/library?*', (route) => {
    const url = new URL(route.request().url())
    url.searchParams.delete('folder')
    url.searchParams.delete('group')
    return route.continue({ url: url.toString() })
  })
  return { created }
}

const urlFolder = (page: Page) => new URL(page.url()).searchParams.get('folder')

async function withoutTasks(page: Page) {
  await page.route('**/api/auth/me', async (route) => {
    const response = await route.fetch()
    const user = (await response.json()) as { permissions: string[] }
    await route.fulfill({
      response,
      json: { ...user, isAdmin: false, permissions: user.permissions.filter((p) => p !== 'tasks') },
    })
  })
}

test('サイドバーのフォルダを開くと作品が並び、もう一度押すと解除する', async ({ page }) => {
  await mockFolders(page, ['自炊10', '自炊2'])
  await page.goto('/library')
  await expect(sidebar(page).getByRole('link', { name: /^自炊/ })).toHaveText(['自炊2', '自炊10'])

  await folderLink(page, '自炊2').click()
  await expect.poll(() => urlFolder(page)).toBe('自炊2')
  await expect(page.getByText('フォルダ: 自炊2')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(page.getByRole('button', { name: /作者Aのフォルダ/ })).toHaveCount(0)

  await folderLink(page, '自炊2').click()
  await expect.poll(() => urlFolder(page)).toBeNull()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
})

const byAuthor = (page: Page) => page.getByRole('button', { name: '作者でまとめる' })

test('「作者でまとめる」を切り替えられ、次に開いたときも同じ表示になる', async ({ page }) => {
  await mockFolders(page, ['自炊', '同人誌'])
  await page.goto('/library')
  await expect(folderLink(page, '自炊')).toBeVisible()
  await expect(byAuthor(page)).toHaveCount(0)
  await folderLink(page, SOURCE.label).click()
  await expect(page.getByText(`取得元: ${SOURCE.label}`)).toBeVisible()
  await expect(byAuthor(page)).toHaveCount(0)

  await folderLink(page, '自炊').click()
  await expect(byAuthor(page)).toHaveAttribute('aria-pressed', 'false')
  await expect(page.getByRole('combobox', { name: '並び替え', exact: true })).toBeVisible()
  await byAuthor(page).click()
  await expect(byAuthor(page)).toHaveAttribute('aria-pressed', 'true')
  await page.getByRole('button', { name: /作者Aのフォルダ/ }).click()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await page.getByRole('button', { name: '自炊', exact: true }).click()
  await expect(page.getByRole('button', { name: /作者Aのフォルダ/ })).toBeVisible()

  // 条件無しで開き直しても、設定は残っている。
  await page.goto('/library')
  await folderLink(page, '同人誌').click()
  await expect(page.getByRole('button', { name: /作者Aのフォルダ/ })).toBeVisible()
  await byAuthor(page).click()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await page.goBack()
  await expect(page.getByRole('button', { name: /作者Aのフォルダ/ })).toBeVisible()
})

test('フォルダと取得元は、後から選んだ方だけになり、×で解除できる', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  await page.goto('/library?folder=自炊')
  await expect(page.getByText('フォルダ: 自炊')).toBeVisible()
  await folderLink(page, SOURCE.label).click()
  await expect(page.getByText(`取得元: ${SOURCE.label}`)).toBeVisible()
  await expect(page.getByText('フォルダ: 自炊')).toHaveCount(0)

  await folderLink(page, '自炊').click()
  await expect(page.getByText(`取得元: ${SOURCE.label}`)).toHaveCount(0)
  await page.getByRole('button', { name: 'フォルダでの絞り込みを解除' }).click()
  await expect.poll(() => urlFolder(page)).toBeNull()
})

test('別の画面からは、選択中のフォルダや取得元を押すと、解除せずに開く', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  await page.goto('/library')
  for (const [name, chip] of [
    ['自炊', 'フォルダ: 自炊'],
    [SOURCE.label, `取得元: ${SOURCE.label}`],
  ]) {
    await folderLink(page, name).click()
    await expect(page.getByText(chip)).toBeVisible()
    await folderLink(page, 'タスク').click()
    await expect(page).toHaveURL(/\/tasks/)
    await folderLink(page, name).click()
    await expect(page).toHaveURL(/\/library\?/)
    await expect(page.getByText(chip)).toBeVisible()
  }
})

test('取得元も、もう一度押すと解除する', async ({ page }) => {
  await mockFolders(page, [])
  await page.goto('/library')
  await folderLink(page, SOURCE.label).click()
  await expect(page.getByText(`取得元: ${SOURCE.label}`)).toBeVisible()
  await folderLink(page, SOURCE.label).click()
  await expect(page.getByText(`取得元: ${SOURCE.label}`)).toHaveCount(0)
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
})

test('作ったフォルダは一覧に足され、そのまま開く', async ({ page }) => {
  const { created } = await mockFolders(page, [])
  await page.goto('/tasks')
  await addButton(page).click()
  await expect(dialog(page).getByRole('button', { name: '作る', exact: true })).toBeDisabled()
  await dialog(page).getByLabel('フォルダの名前').fill(' 自炊 ')
  await page.keyboard.press('Enter')

  await expect(dialog(page)).toHaveCount(0)
  await expect(folderLink(page, '自炊')).toBeVisible()
  await expect(page.getByText('フォルダ: 自炊')).toBeVisible()
  await expect(page).toHaveURL(/\/library\?/)
  expect(created).toEqual([{ name: '自炊', adopt: false }])
})

test('既にあるフォルダは、確認してから中の作品ごと表示する', async ({ page }) => {
  const { created } = await mockFolders(page, ['出ている'], ['既存'])
  await page.goto('/library')
  await addButton(page).click()
  const name = dialog(page).getByLabel('フォルダの名前')
  await name.fill('出ている')
  await dialog(page).getByRole('button', { name: '作る', exact: true }).click()
  await expect(dialog(page).getByRole('alert')).toHaveText('既に表示しています')

  await name.fill('既存')
  await expect(dialog(page).getByRole('alert')).toHaveCount(0)
  await dialog(page).getByRole('button', { name: '作る', exact: true }).click()
  await expect(dialog(page)).toContainText('既にあるフォルダです。中の作品ごと表示しますか?')
  await dialog(page).getByRole('button', { name: '表示する' }).click()
  await expect(folderLink(page, '既存')).toBeVisible()
  await expect.poll(() => urlFolder(page)).toBe('既存')
  expect(created.at(-1)).toEqual({ name: '既存', adopt: true })
})

test('作れなかった理由を出し、入力を残す', async ({ page }) => {
  await mockFolders(page, [])
  await page.route('**/api/library/folders', (route) => route.fulfill({ status: 400, body: 'この名前は使えません' }))
  await page.goto('/library')
  await addButton(page).click()
  await dialog(page).getByLabel('フォルダの名前').fill('a/b')
  await dialog(page).getByRole('button', { name: '作る', exact: true }).click()
  await expect(dialog(page).getByRole('alert')).toHaveText('この名前は使えません')
  await expect(dialog(page).getByLabel('フォルダの名前')).toHaveValue('a/b')
})

test('開いているフォルダの名前を変えると、新しい名前で開いたままになる', async ({ page }) => {
  await mockFolders(page, ['自炊', '同人誌'])
  await page.goto('/library')
  await expect(folderLink(page, '自炊')).toBeVisible()
  await expect(renameButton(page)).toHaveCount(0)
  await folderLink(page, '自炊').click()
  await renameButton(page).click()
  const name = renameDialog(page).getByLabel('新しい名前')
  const submit = renameDialog(page).getByRole('button', { name: '変更', exact: true })
  await expect(name).toHaveValue('自炊')
  await expect(name).toBeFocused()
  await expect(submit).toBeDisabled()

  await name.fill('同人誌')
  await submit.click()
  await expect(renameDialog(page).getByRole('alert')).toHaveText('「同人誌」は既にあります')
  await expect(name).toHaveValue('同人誌')

  await name.fill(' 自炊した本 ')
  await page.keyboard.press('Enter')
  await expect(renameDialog(page)).toHaveCount(0)
  await expect(folderLink(page, '自炊した本')).toBeVisible()
  await expect(folderLink(page, '自炊')).toHaveCount(0)
  await expect.poll(() => urlFolder(page)).toBe('自炊した本')
  await expect(page.getByText('フォルダ: 自炊した本')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  // 「戻る」で、もう無い名前のフォルダを開かない。
  await page.goBack()
  await expect.poll(() => urlFolder(page)).toBeNull()
})

test('開いているフォルダを、確認してからサイドバーから外す', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  await page.goto('/library?folder=自炊')
  page.once('dialog', (d) => void d.dismiss())
  await unlistButton(page).click()
  await expect(folderLink(page, '自炊')).toBeVisible()

  let message = ''
  page.once('dialog', (d) => {
    message = d.message()
    void d.accept()
  })
  await unlistButton(page).click()
  await expect(folderLink(page, '自炊')).toHaveCount(0)
  await expect.poll(() => urlFolder(page)).toBeNull()
  expect(message).toContain('作品は消えません')
})

test('権限が無ければフォルダは見えるが、作ることも外すこともできない', async ({ page }) => {
  await withoutTasks(page)
  await mockFolders(page, ['自炊'])
  await page.goto('/library?folder=自炊')
  await expect(folderLink(page, '自炊')).toBeVisible()
  await expect(page.getByText('フォルダ: 自炊')).toBeVisible()
  await expect(addButton(page)).toHaveCount(0)
  await expect(unlistButton(page)).toHaveCount(0)
})

test('権限が無く、フォルダも無ければ、見出しを出さない', async ({ page }) => {
  await withoutTasks(page)
  await mockFolders(page, [])
  await page.goto('/library')
  await expect(folderLink(page, SOURCE.label)).toBeVisible()
  await expect(sidebar(page).getByText('フォルダ', { exact: true })).toHaveCount(0)
})

test('フォルダが無くなっていたら、前の一覧を残さず知らせる', async ({ page }) => {
  await mockFolders(page, ['消えた'])
  // このフォルダは実際のサーバーにも無い。
  await page.unroute('**/api/library?*')
  await page.unroute('**/api/library/groups?*')
  await page.goto('/library')
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await folderLink(page, '消えた').click()
  await expect(page.getByText('フォルダが見つかりません')).toBeVisible()
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toHaveCount(0)
})

test('フォルダが多くても、ユーザー名の欄は画面の中に残る', async ({ page }) => {
  await mockFolders(page, Array.from({ length: 60 }, (_, i) => `フォルダ${i + 1}`))
  await page.goto('/library')
  await expect(folderLink(page, 'フォルダ60')).toBeAttached()
  await expect(sidebar(page).getByText('(管理者)')).toBeInViewport()
  await folderLink(page, 'フォルダ60').scrollIntoViewIfNeeded()
  await expect(folderLink(page, 'フォルダ60')).toBeInViewport()
})

const importDialog = (page: Page) => page.getByRole('dialog', { name: '作品を追加' })
const cbz = (name: string) => ({ name, mimeType: 'application/octet-stream', buffer: Buffer.from('zip') })

test('登録の保存先は、開いているフォルダが初期値で、選んだフォルダが全件に付く', async ({ page }) => {
  await mockFolders(page, ['自炊', '同人誌'])
  const works: { folder?: string }[] = []
  await page.route('**/api/library/imports', (route) => {
    const body = route.request().postDataBuffer()?.toString('utf8') ?? ''
    works.push(JSON.parse(/\{.*\}/.exec(body)?.[0] ?? '{}') as { folder?: string })
    return route.fulfill({ json: { path: `/lib/${works.length}.cbz` } })
  })
  await page.goto('/library?folder=自炊')
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await page.getByRole('button', { name: '作品を追加' }).click()
  const input = importDialog(page).locator('input[type=file]').first()
  await input.setInputFiles([cbz('a.cbz'), cbz('b.cbz')])
  await expect(importDialog(page).getByLabel('保存先')).toHaveValue('自炊')
  await importDialog(page).getByLabel('保存先').selectOption('同人誌')
  await importDialog(page).getByRole('button', { name: '2件を保存' }).click()
  await expect(importDialog(page)).toHaveCount(0)
  expect(works.map((w) => w.folder)).toEqual(['同人誌', '同人誌'])

  await page.goto('/library')
  await page.getByRole('button', { name: '作品を追加' }).click()
  await input.setInputFiles([cbz('c.cbz')])
  await expect(importDialog(page).getByLabel('保存先').locator('option:checked')).toHaveText('指定しない')
  await importDialog(page).getByRole('button', { name: '保存', exact: true }).click()
  await expect(importDialog(page)).toHaveCount(0)
  expect(works[2].folder).toBeUndefined()
})

const moveDialog = (page: Page) => page.getByRole('dialog', { name: 'フォルダへ移動' })
const selectionBar = (page: Page) => page.getByTestId('library-selection-bar')

async function openMove(page: Page, titles: string[]) {
  await page.goto('/library')
  await expect(page.getByText('3 / 3件')).toBeVisible()
  await page.getByRole('button', { name: '編集', exact: true }).click()
  for (const title of titles) await page.getByRole('checkbox', { name: title }).click()
  await selectionBar(page).getByRole('button', { name: 'フォルダへ移動' }).click()
  await expect(moveDialog(page)).toContainText(`${titles.length}件`)
}

/** 移動のAPIを差し替え、送られた内容と、一覧を取った回数を返す。 */
async function mockMove(page: Page, respond: (path: string) => string | null = () => null) {
  const sent: { folder: string | null; paths: string[] }[] = []
  const lists = { count: 0 }
  page.on('request', (request) => {
    if (new URL(request.url()).pathname === '/api/library') lists.count += 1
  })
  await page.route('**/api/library/folders/move', (route) => {
    const body = route.request().postDataJSON() as { folder: string | null; paths: string[] }
    sent.push({ folder: body.folder, paths: body.paths })
    const results: MoveResult[] = body.paths.map((key) => {
      const error = respond(key)
      return { key, path: error ? null : `/moved/${key}`, error }
    })
    return route.fulfill({ json: { results } })
  })
  return { sent, lists }
}

test('選んだ作品をフォルダへ移し、一覧を取り直す', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  const { sent, lists } = await mockMove(page)
  await openMove(page, ['Test Comic Alpha', 'Test Comic Beta'])
  await expect(moveDialog(page).getByRole('button', { name: '移動', exact: true })).toBeDisabled()
  await moveDialog(page).getByLabel('移動先').selectOption('自炊')
  const before = lists.count
  await moveDialog(page).getByRole('button', { name: '移動', exact: true }).click()
  await expect(moveDialog(page)).toHaveCount(0)
  await expect(selectionBar(page).getByRole('status')).toHaveText('2件を「自炊」へ移動しました。')
  await expect.poll(() => lists.count).toBeGreaterThan(before)
  expect(sent).toHaveLength(1)
  expect(sent[0].folder).toBe('自炊')
  expect(sent[0].paths).toHaveLength(2)
})

test('「フォルダなし」へも移せる', async ({ page }) => {
  await mockFolders(page, [])
  const { sent } = await mockMove(page)
  await openMove(page, ['Test Comic Alpha'])
  await moveDialog(page).getByLabel('移動先').selectOption({ label: 'フォルダなし' })
  await moveDialog(page).getByRole('button', { name: '移動', exact: true }).click()
  await expect(selectionBar(page).getByRole('status')).toHaveText('1件をフォルダの外へ移動しました。')
  expect(sent[0].folder).toBeNull()
})

test('移せなかった作品だけが、理由とともに選択に残る', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  await mockMove(page, (p) => (p.includes('Beta') ? '使用中です' : null))
  await openMove(page, ['Test Comic Alpha', 'Test Comic Beta'])
  await moveDialog(page).getByLabel('移動先').selectOption('自炊')
  await moveDialog(page).getByRole('button', { name: '移動', exact: true }).click()
  await expect(selectionBar(page).getByRole('status')).toContainText('1件を「自炊」へ移動しました。')
  await expect(selectionBar(page).getByRole('status')).toContainText('Test Comic Beta: 使用中です')
  await expect(page.getByRole('checkbox', { name: 'Test Comic Beta' })).toBeChecked()
  await expect(page.getByRole('checkbox', { name: 'Test Comic Alpha' })).not.toBeChecked()
})

test('移動の通信に失敗したら、一覧を取り直して、途中かもしれないと伝える', async ({ page }) => {
  await mockFolders(page, ['自炊'])
  const { lists } = await mockMove(page)
  await page.route('**/api/library/folders/move', (route) => route.abort())
  await openMove(page, ['Test Comic Alpha'])
  await moveDialog(page).getByLabel('移動先').selectOption('自炊')
  const before = lists.count
  await moveDialog(page).getByRole('button', { name: '移動', exact: true }).click()
  const warning = '一部の作品は、もう移動したか、今も移動中かもしれません。'
  await expect(moveDialog(page).getByRole('alert')).toContainText(warning)
  await expect(selectionBar(page).getByRole('status')).toContainText(warning)
  await expect.poll(() => lists.count).toBeGreaterThan(before)
})

test('フォルダを作り、登録し、名前を変え、外へ移し、サイドバーから外す(実際のサーバー)', async ({ page }) => {
  const library = path.join(runDir, USER_FOLDERS_LIBRARY)
  // 索引(`.`で始まる)は、起動中のサーバーが開いているので残す。
  const removeWorks = () => {
    for (const name of fs.readdirSync(library)) {
      if (!name.startsWith('.')) fs.rmSync(path.join(library, name), { recursive: true })
    }
  }
  removeWorks()
  try {
    await page.goto(`/library?dir=${USER_FOLDERS_LIBRARY}`)
    await addButton(page).click()
    await dialog(page).getByLabel('フォルダの名前').fill('自炊')
    await page.keyboard.press('Enter')
    await expect(page.getByText('フォルダ: 自炊')).toBeVisible()
    expect(fs.existsSync(path.join(library, '自炊'))).toBe(true)

    await page.getByRole('button', { name: '作品を追加' }).click()
    const png = Buffer.from(
      'iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==',
      'base64',
    )
    await importDialog(page).locator('input[type=file]').first().setInputFiles({ name: '1.png', mimeType: 'image/png', buffer: png })
    await importDialog(page).getByLabel('タイトル').fill('取り込んだ本')
    await importDialog(page).getByLabel('作者').fill('山田')
    await importDialog(page).getByRole('button', { name: '保存', exact: true }).click()
    await expect(importDialog(page)).toHaveCount(0)
    expect(fs.existsSync(path.join(library, '自炊', '山田', '取り込んだ本'))).toBe(true)

    await renameButton(page).click()
    await renameDialog(page).getByLabel('新しい名前').fill('本棚')
    await page.keyboard.press('Enter')
    await expect(folderLink(page, '本棚')).toBeVisible()
    await expect(page.getByRole('button', { name: /取り込んだ本/ })).toBeVisible()
    expect(fs.existsSync(path.join(library, '本棚', '山田', '取り込んだ本'))).toBe(true)
    expect(fs.existsSync(path.join(library, '自炊'))).toBe(false)

    await page.getByRole('button', { name: '作者でまとめる' }).click()
    await page.getByRole('button', { name: /山田のフォルダ/ }).click()
    await page.getByRole('button', { name: '編集', exact: true }).click()
    await page.getByRole('checkbox', { name: '取り込んだ本' }).click()
    await selectionBar(page).getByRole('button', { name: 'フォルダへ移動' }).click()
    await moveDialog(page).getByLabel('移動先').selectOption({ label: 'フォルダなし' })
    await moveDialog(page).getByRole('button', { name: '移動', exact: true }).click()
    await expect(selectionBar(page).getByRole('status')).toContainText('1件をフォルダの外へ移動しました。')
    await expect(page.getByRole('checkbox', { name: '取り込んだ本' })).toHaveCount(0)
    expect(fs.readdirSync(path.join(library, '本棚'))).toEqual(['.fetchtrove-folder'])
    expect(fs.existsSync(path.join(library, '山田', '取り込んだ本'))).toBe(true)

    page.once('dialog', (d) => void d.accept())
    await unlistButton(page).click()
    await expect(folderLink(page, '本棚')).toHaveCount(0)
    await expect(page.getByRole('checkbox', { name: '取り込んだ本' })).toBeVisible()
    expect(fs.readdirSync(path.join(library, '本棚'))).toEqual([])
  } finally {
    removeWorks()
  }
})
