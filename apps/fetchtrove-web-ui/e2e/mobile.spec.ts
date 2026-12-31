import { expect, test } from '@playwright/test'
import { editor, editToggle, mockWork, openViewer, pageNames, tile } from './pageEditMock'

// スマホ幅(playwright.config.tsの'mobile'プロジェクト、430x932)で
// 実際に切り替わるレイアウトだけを対象にする。デスクトップ幅前提の
// library.spec.ts等とは分けている(検索欄が常時展開でない、等)。

test('スマホ幅ではサイドバーの代わりに画面下部のタブバーが表示される', async ({ page }) => {
  await page.goto('/library')

  const nav = page.locator('nav')
  await expect(nav.getByRole('link', { name: 'タスク' })).toBeVisible()
  await expect(nav.getByRole('link', { name: 'ライブラリ' })).toBeVisible()

  // デスクトップの縦サイドバーは幅180pxの固定カラムだが、
  // スマホの下部タブバーは画面幅いっぱいに広がる。
  const box = await nav.boundingBox()
  expect(box?.width).toBeGreaterThan(400)
})

test('検索・並び替えツールバーは折りたたまれた状態で始まり、タップで展開できる', async ({ page }) => {
  await page.goto('/library')

  const titleInput = page.getByPlaceholder('タイトル・タグ・作者で検索')
  await expect(titleInput).not.toBeVisible()

  await page.getByRole('button', { name: /絞り込み・並び替え/ }).click()
  await expect(titleInput).toBeVisible()
})

test('作品を選ぶとボトムシート形式の詳細パネルが表示される', async ({ page }) => {
  await page.goto('/library')

  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()

  // サムネイルのホバー用アイコンボタンも同じ"ビューアを開く"をtitleに
  // 持つため(WebKitではtap時にhoverが発火し両方が同時に存在し得る)、
  // role名ではなく実際のテキストノードで一意に絞り込む。
  const openViewerBtn = page.getByText('ビューアを開く', { exact: true })
  await expect(openViewerBtn).toBeVisible()

  // オーバーレイの背景(position:fixed, 下寄せ)であることを確認する。
  // デスクトップの右サイドパネルはposition指定なし(static)で並ぶだけ。
  const backdrop = openViewerBtn.locator('xpath=ancestor::*[3]')
  await expect(backdrop).toHaveCSS('position', 'fixed')
  await expect(backdrop).toHaveCSS('align-items', 'flex-end')
})

test('未設定の作品を開くと単ページ表示がデフォルトになる', async ({ page }) => {
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()
  await page.getByText('ビューアを開く', { exact: true }).click()

  await expect(page).toHaveURL(/\/viewer\?path=/)
  await expect(page.getByTitle('単ページ')).toHaveCSS('background-image', /linear-gradient/)
  await expect(page.getByTitle('自動判定')).toHaveCSS('background-image', 'none')
})

test('スマホ幅でも編集と削除のボタンが画面に収まる', async ({ page }) => {
  // 幅の狭い機種も含めて確かめる。
  for (const width of [430, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await page.goto('/library')
    const edit = page.getByRole('button', { name: '編集', exact: true })
    await expect(edit).toBeInViewport({ ratio: 1 })
    await expect(page.getByRole('button', { name: '作品を追加' })).toBeInViewport({ ratio: 1 })
    await edit.click()
    await page.getByRole('checkbox', { name: 'Test Comic Alpha' }).click()

    const bar = page.getByTestId('library-selection-bar')
    for (const name of ['ゴミ箱へ移動', '外部リンクをダウンロード', '編集を終了']) {
      await expect(bar.getByRole('button', { name })).toBeInViewport({ ratio: 1 })
    }
    await expect(edit).toBeInViewport({ ratio: 1 })
    // ページはoverflow:hiddenなので、はみ出しは中身の幅で確かめる。
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
    expect(
      await page.getByTestId('library-drop-area').evaluate((el) => el.scrollWidth - el.clientWidth),
    ).toBeLessThanOrEqual(0)
  }
})

test('開いているページのタブが、縦に動かさずに見える位置へ来る', async ({ page }) => {
  for (const width of [430, 320]) {
    await page.setViewportSize({ width, height: 800 })
    for (const [path, name] of [
      ['/library/trash', 'ゴミ箱'],
      ['/library', '作品一覧'],
    ]) {
      await page.goto(path)
      const tab = page.getByLabel('ライブラリのページ').getByRole('link', { name })
      // 下端の1pxは、以前から枠線に重ねて隠れている。
      await expect(tab).toBeInViewport({ ratio: 0.95 })
      const scrolled = await tab.evaluate((el) => {
        const tops: number[] = []
        for (let p = el.parentElement; p; p = p.parentElement) tops.push(p.scrollTop)
        return tops.filter((top) => top !== 0)
      })
      expect(scrolled).toEqual([])
    }
  }
})

test('スマホ幅でも、横にスクロールせずにボタンでページを並び替えられる', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await editToggle(page).tap()
  for (const width of [430, 320]) {
    await page.setViewportSize({ width, height: 800 })
    await expect(editToggle(page)).toBeInViewport({ ratio: 1 })
    for (const name of ['選択を削除', '前へ', '後へ', '先頭へ', '末尾へ', '取消', '保存']) {
      await expect(editor(page).getByRole('button', { name, exact: true })).toBeInViewport({ ratio: 1 })
    }
    expect(await editor(page).evaluate((el) => el.scrollWidth - el.clientWidth)).toBeLessThanOrEqual(0)
    expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(width)
  }
  await tile(page, 3).tap()
  await editor(page).getByRole('button', { name: '先頭へ' }).tap()
  await expect.poll(() => pageNames(page)).toEqual(['3.png', '1.png', '2.png', '4.png'])
})

// iOS Safariは、フォーカスしたフォーム要素の(computedな)フォントサイズが
// 16px未満だとページ全体を自動で拡大する。実際にブラウザがズームしたか
// 自体はDOM越しに観測できないが、その引き金になる条件(16px未満)が
// 無いことは確認できる。ログイン画面の入力欄・一覧側でインラインstyleで
// 小さいフォントサイズを指定している「現在の条件に名前を付けて保存」欄の
// 両方を見ておく(前者は元々指定なし、後者は元12pxで!importantが必要
// だったケース)。
test('フォーム要素はiOSの自動拡大を防ぐため16px以上になっている', async ({ page }) => {
  await page.context().clearCookies()
  await page.goto('/')
  await expect(page.getByLabel('ユーザー名')).toHaveCSS('font-size', '16px')
  await expect(page.getByLabel('パスワード')).toHaveCSS('font-size', '16px')
})

test('スマホ幅でも、最大化と操作欄の切り替えをタップだけで行える', async ({ page }) => {
  await mockWork(page)
  await openViewer(page)
  await page.getByRole('button', { name: '最大化', exact: true }).tap()
  await expect(page.locator('nav')).toBeHidden()
  await page.getByRole('button', { name: '操作欄を隠す' }).tap()
  await expect(page.getByRole('slider')).toBeHidden()
  const box = await page.getByTestId('page-viewer').boundingBox()
  expect(box).toEqual({ x: 0, y: 0, ...page.viewportSize()! })

  await page.getByRole('button', { name: '操作欄を表示' }).tap()
  await page.getByRole('button', { name: '最大化を解除' }).tap()
  await expect(page.locator('nav')).toBeVisible()
})
