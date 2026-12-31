import { expect, test, type Page } from '@playwright/test'
import type { ExternalLink, ExternalLinks, PendingExternalLink, PendingExternalLinks } from '../src/types'

// デブリッドサービスの設定はサーバー全体の設定なので、テストの前後で必ず「未設定」に
// 戻し、このファイルのテストは直列に実行する。

test.describe.configure({ mode: 'serial' })

const clearDebrid = (page: Page) => page.request.put('/api/admin/settings', { data: { debrid: { service: null } } })

test.beforeEach(async ({ page }) => {
  await clearDebrid(page)
})

test.afterEach(async ({ page }) => {
  await clearDebrid(page)
})

test('管理者は設定画面でデブリッドサービスを設定でき、APIキーは画面に戻らず、解除もできる', async ({ page }) => {
  await page.goto('/settings')
  const card = page.getByTestId('debrid-card')
  await expect(card.getByTestId('debrid-status')).toContainText('未設定')

  // サービスを選んだだけでは、APIキーが無いので保存できない。
  await card.getByLabel('サービス').selectOption('alldebrid')
  await expect(card.getByRole('button', { name: '保存', exact: true })).toBeDisabled()
  await card.getByLabel(/APIキー/).fill('secret-alldebrid-key')
  await card.getByRole('button', { name: '保存', exact: true }).click()

  await expect(card.getByText('保存しました。')).toBeVisible()
  await expect(card.getByTestId('debrid-status')).toContainText('AllDebrid を使用中(APIキー保存済み)')
  await expect(card.getByLabel(/APIキー/)).toHaveValue('')
  await expect(card.getByLabel(/APIキー/)).toHaveAttribute('placeholder', /保存済み/)
  await expect(page.locator('body')).not.toContainText('secret-alldebrid-key')

  // 別のサービスへ切り替えるときは、キーを入れ直す必要がある。
  await card.getByLabel('サービス').selectOption('realdebrid')
  await expect(card.getByRole('button', { name: '保存', exact: true })).toBeDisabled()

  // 再読み込みしても保存されている。
  await page.reload()
  await expect(card.getByTestId('debrid-status')).toContainText('AllDebrid を使用中')

  await card.getByLabel('サービス').selectOption('')
  await card.getByRole('button', { name: '保存', exact: true }).click()
  await expect(card.getByTestId('debrid-status')).toContainText('未設定')
})

/** フィクスチャの作品「Test Comic Alpha」のパス(ライブラリAPIの`path`)。 */
async function alphaPath(page: Page): Promise<string> {
  const [root] = (await (await page.request.get('/api/library/roots')).json()) as string[]
  const library = (await (await page.request.get(`/api/library?dir=${encodeURIComponent(root)}`)).json()) as {
    items: { path: string; title: string }[]
  }
  return library.items.find((item) => item.title === 'Test Comic Alpha')!.path
}

const MEGA = 'https://mega.nz/file/AAA#key'
const RAPIDGATOR = 'https://rapidgator.net/file/abc/a.rar.html'

function link(url: string, host: string, patch: Partial<ExternalLink> = {}): ExternalLink {
  return {
    url,
    host,
    status: null,
    fileName: null,
    fileSize: null,
    error: null,
    receivedBytes: null,
    totalBytes: null,
    fileUrl: null,
    media: [],
    ...patch,
  }
}

test('作品の詳細に外部リンクが表示され、未ダウンロードのものを個別にダウンロードできる', async ({ page }) => {
  // 作品の外部リンクは作品ファイル(ComicInfo.xml)から読まれるため、フィクスチャを
  // 増やさずに済むよう応答を差し替える(実際のダウンロードはデブリッドサービスが要る)。
  let megaStatus: ExternalLink = link(MEGA, 'mega.nz')
  const requested: { path: string; url: string }[] = []
  await page.route('**/api/work/external-links?*', (route) => {
    const body: ExternalLinks = {
      configured: true,
      links: [
        megaStatus,
        link(RAPIDGATOR, 'rapidgator.net', {
          status: 'done',
          fileName: 'a.rar',
          fileSize: 3 * 1024 * 1024,
          fileUrl: '/api/work/external-file?path=x&url=y',
        }),
      ],
    }
    return route.fulfill({ json: body })
  })
  await page.route('**/api/work/external-links/download', (route) => {
    requested.push(route.request().postDataJSON())
    megaStatus = link(MEGA, 'mega.nz', { status: 'running', receivedBytes: 512 * 1024, totalBytes: 2 * 1024 * 1024 })
    return route.fulfill({ status: 202 })
  })

  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()

  const section = page.getByTestId('external-links')
  await expect(section).toContainText('外部コンテンツ(リンク2件)')
  const [mega, rapidgator] = [section.getByTestId('external-link').nth(0), section.getByTestId('external-link').nth(1)]
  await expect(mega.getByTestId('external-link-status')).toHaveText('未ダウンロード')
  await expect(rapidgator.getByTestId('external-link-status')).toHaveText('保存済み(3.0 MB)')
  await expect(rapidgator.getByRole('link', { name: 'ファイルを保存' })).toBeVisible()

  await mega.getByRole('button', { name: 'ダウンロード' }).click()
  await expect(mega.getByTestId('external-link-status')).toHaveText('ダウンロード中 512 KB / 2.0 MB(25%)')
  await expect(mega.getByRole('button')).toHaveCount(0)
  expect(requested).toHaveLength(1)
  expect(requested[0].url).toBe(MEGA)
  expect(requested[0].path).toContain('Test Comic Alpha')

  // ダウンロード中は自動で状況を取り直し、完了すると保存ボタンに変わる。
  megaStatus = link(MEGA, 'mega.nz', {
    status: 'done',
    fileName: 'AAA.zip',
    fileSize: 2 * 1024 * 1024,
    fileUrl: '/api/work/external-file?path=x&url=z',
  })
  await expect(mega.getByTestId('external-link-status')).toHaveText('保存済み(2.0 MB)', { timeout: 10_000 })
  await expect(mega.getByRole('link', { name: 'ファイルを保存' })).toBeVisible()

  if (process.env.SCREENSHOT_DIR) {
    await page.screenshot({ path: `${process.env.SCREENSHOT_DIR}/external-links-detail.png` })
  }
})

test('外部リンクの無い作品では何も表示しない', async ({ page }) => {
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Beta/ }).click()
  await expect(page.getByText(/ページ$/).first()).toBeVisible()
  await expect(page.getByTestId('external-links')).toHaveCount(0)
})

test('作品に書かれていないリンクは、サーバーがダウンロードを断る', async ({ page }) => {
  const alpha = { path: await alphaPath(page) }
  // 任意のURLをサーバーにダウンロードさせないため、作品の外部リンク以外は受け付けない
  // (フィクスチャの作品には外部リンクが無い)。
  const res = await page.request.post('/api/work/external-links/download', { data: { path: alpha.path, url: MEGA } })
  expect(res.status()).toBe(400)
  expect(await res.text()).toContain('この作品の外部リンクではありません')

  const links = (await (await page.request.get(`/api/work/external-links?path=${encodeURIComponent(alpha.path)}`)).json()) as ExternalLinks
  expect(links).toEqual({ configured: false, links: [] })
})

test('イラスト投稿のギャラリー表示でも、外部リンクを個別にダウンロードできる', async ({ page }) => {
  const FOLDER = 'https://mega.nz/folder/eORQSL6L#e5bJK9sbFf32mCuQs9juSw'
  // フィクスチャの作品をイラスト投稿として表示させる(ギャラリー表示はkindで切り替わる)。
  await page.route('**/api/work?*', async (route) => {
    const json = await (await route.fetch()).json()
    await route.fulfill({ json: { ...json, kind: 'illustration', description: `All works in June\n\n${FOLDER}` } })
  })
  let status: ExternalLink['status'] = null
  await page.route('**/api/work/external-links?*', (route) =>
    route.fulfill({ json: { configured: true, links: [link(FOLDER, 'mega.nz', { status, receivedBytes: status ? 1024 : null })] } }),
  )
  await page.route('**/api/work/external-links/download', (route) => {
    status = 'running'
    return route.fulfill({ status: 202 })
  })

  await page.goto(`/viewer?path=${encodeURIComponent(await alphaPath(page))}`)
  await expect(page.getByText('All works in June')).toBeVisible()
  const section = page.getByTestId('external-links')
  await expect(section.getByTestId('external-link-status')).toHaveText('未ダウンロード')
  await section.getByRole('button', { name: 'ダウンロード' }).click()
  await expect(section.getByTestId('external-link-status')).toHaveText('ダウンロード中 1.0 KB')
})

test('外部リンクから保存した画像は作品のページに混ぜず、外部コンテンツの枠の中に表示する', async ({ page }) => {
  const alpha = await alphaPath(page)
  const work = (await (await page.request.get(`/api/work?path=${encodeURIComponent(alpha)}`)).json()) as {
    pages: { url: string }[]
  }
  await page.route('**/api/work?*', async (route) => {
    const json = await (await route.fetch()).json()
    await route.fulfill({ json: { ...json, kind: 'illustration' } })
  })
  // 保存した画像の代わりに、作品の1ページ目の画像を使う。
  const media = ['a/1.png', 'a/2.png'].map((name) => ({ url: work.pages[0].url, name, isWide: false, isVideo: false, isText: false }))
  // テキストファイル(日本語の説明書きに多いShift_JISで「パスワード」)も中身を表示する。
  await page.route('**/fake/readme.txt', (route) =>
    route.fulfill({ body: Buffer.from([0x83, 0x70, 0x83, 0x58, 0x83, 0x8f, 0x81, 0x5b, 0x83, 0x68]), contentType: 'text/plain' }),
  )
  media.push({ url: '/fake/readme.txt', name: 'a/readme.txt', isWide: false, isVideo: false, isText: true })
  await page.route('**/api/work/external-links?*', (route) =>
    route.fulfill({
      json: {
        configured: true,
        links: [link(MEGA, 'mega.nz', { status: 'done', fileName: 'a', fileSize: 1024, fileUrl: '/x', media })],
      } satisfies ExternalLinks,
    }),
  )

  await page.goto(`/viewer?path=${encodeURIComponent(alpha)}`)
  const section = page.getByTestId('external-links')
  await expect(section).toContainText('外部コンテンツ')
  await expect(section.getByTestId('external-media').getByRole('button')).toHaveCount(2)
  const text = section.getByTestId('external-text')
  await expect(text).toContainText('a/readme.txt')
  await expect(text).toContainText('パスワード')
  // 作品の画像一覧(ヘッダーの枚数)には含めない。
  await expect(page.getByText(`${work.pages.length}枚`)).toBeVisible()

  if (process.env.SCREENSHOT_DIR) {
    await section.scrollIntoViewIfNeeded()
    await page.screenshot({ path: `${process.env.SCREENSHOT_DIR}/external-content-gallery.png`, fullPage: true })
  }

  await section.getByRole('button', { name: 'a/2.pngを拡大表示' }).click()
  const lightbox = page.getByRole('dialog', { name: '画像の拡大表示' })
  await expect(lightbox).toContainText('2 / 2')
  // Escは拡大表示だけを閉じ、ビューアからは戻らない。
  await page.keyboard.press('Escape')
  await expect(lightbox).toHaveCount(0)
  await expect(section).toBeVisible()
})

function pending(path: string, title: string, url: string, host: string, patch: Partial<PendingExternalLink> = {}): PendingExternalLink {
  return { path, title, url, host, status: null, error: null, receivedBytes: null, totalBytes: null, ...patch }
}

test('未ダウンロードの外部リンクを作品をまたいで一覧し、選んでまとめてダウンロードできる', async ({ page }) => {
  // フィクスチャの作品には外部リンクが無いため、一覧の応答を差し替える。
  const FAILED = 'https://www.mediafire.com/file/xyz/b.zip/file'
  let links: PendingExternalLink[] = [
    pending('/lib/alpha.cbz', 'Alpha', MEGA, 'mega.nz'),
    pending('/lib/alpha.cbz', 'Alpha', RAPIDGATOR, 'rapidgator.net'),
    pending('/lib/beta.cbz', 'Beta', FAILED, 'mediafire.com', { status: 'failed', error: 'リンクが無効です' }),
  ]
  const requested: { path: string; url: string }[][] = []
  await page.route('**/api/external-links/pending', (route) =>
    route.fulfill({ json: { configured: true, links } satisfies PendingExternalLinks }),
  )
  await page.route('**/api/external-links/download', (route) => {
    const items = (route.request().postDataJSON() as { items: { path: string; url: string }[] }).items
    requested.push(items)
    links = links.map((l) => (items.some((i) => i.url === l.url) ? { ...l, status: 'queued', error: null } : l))
    return route.fulfill({ status: 202, json: { queued: items.length, skipped: 0 } })
  })

  await page.goto('/home')
  await page.getByRole('navigation').getByRole('link', { name: 'ライブラリ' }).click()
  await page.getByRole('link', { name: '外部リンク', exact: true }).click()
  await expect(page).toHaveURL(/\/external-links$/)
  await expect(page.getByTestId('pending-count')).toHaveText('3件')
  await expect(page.getByTestId('pending-work')).toHaveCount(2)
  const beta = page.getByRole('region', { name: 'Beta', exact: true })
  await expect(beta.getByTestId('pending-link-status')).toHaveText('失敗: リンクが無効です')
  await expect(beta.getByRole('button', { name: '再試行' })).toBeVisible()

  // サービスで絞り込むと、表示中のものだけが「すべて選択」の対象になる。
  await page.getByLabel('サービスで絞り込み').selectOption('mega.nz')
  await expect(page.getByTestId('pending-link')).toHaveCount(1)
  await page.getByLabel('表示中をすべて選択').check()
  await expect(page.getByRole('button', { name: '選択した1件をダウンロード' })).toBeEnabled()
  await page.getByLabel('サービスで絞り込み').selectOption('')
  await page.getByLabel(`${RAPIDGATOR}を選択`).check()

  if (process.env.SCREENSHOT_DIR) {
    await page.screenshot({ path: `${process.env.SCREENSHOT_DIR}/external-links-pending.png`, fullPage: true })
  }

  await page.getByRole('button', { name: '選択した2件をダウンロード' }).click()
  await expect(page.getByRole('status')).toHaveText('2件をダウンロード待ちに追加しました。')
  expect(requested).toEqual([
    [
      { path: '/lib/alpha.cbz', url: MEGA },
      { path: '/lib/alpha.cbz', url: RAPIDGATOR },
    ],
  ])
  const alpha = page.getByRole('region', { name: 'Alpha', exact: true })
  await expect(alpha.getByTestId('pending-link-status')).toHaveText(['順番待ち', '順番待ち'])
  await expect(alpha.getByRole('button')).toHaveCount(0)
  await expect(page.getByRole('button', { name: '選択した0件をダウンロード' })).toBeDisabled()

  // 個別の再試行もできる。終わったものは、取り直したときに一覧から消える。
  await beta.getByRole('button', { name: '再試行' }).click()
  expect(requested[1]).toEqual([{ path: '/lib/beta.cbz', url: FAILED }])
  links = links.filter((l) => l.url !== MEGA)
  await expect(page.getByTestId('pending-count')).toHaveText('2件', { timeout: 10_000 })
})

test('未ダウンロードの外部リンクの一覧は、実際のライブラリから集め、作品に無いリンクの一括ダウンロードは断る', async ({ page }) => {
  // フィクスチャの作品には外部リンクが無いので、一覧は空。
  const res = await page.request.get('/api/external-links/pending')
  expect(res.ok()).toBe(true)
  expect(await res.json()).toEqual({ configured: false, links: [] })

  const download = await page.request.post('/api/external-links/download', {
    data: { items: [{ path: await alphaPath(page), url: MEGA }] },
  })
  expect(download.status()).toBe(400)
  expect(await download.text()).toContain('この作品の外部リンクではありません')

  await page.goto('/external-links')
  await expect(page.getByTestId('pending-empty')).toBeVisible()
  await expect(page.getByTestId('pending-count')).toHaveText('0件')
})

test('作品一覧で表示中の作品を選び、その外部リンクをまとめてダウンロードできる', async ({ page }) => {
  const requested: string[][] = []
  await page.route('**/api/external-links/download-works', (route) => {
    const { paths } = route.request().postDataJSON() as { paths: string[] }
    requested.push(paths)
    return route.fulfill({
      status: 202,
      json: { queued: 2, skipped: 1, worksWithoutLinks: paths.length - 1, unreadableWorks: 0 },
    })
  })

  await page.goto('/library')
  await expect(page.getByRole('button', { name: /Test Comic Alpha/ })).toBeVisible()
  await expect(page.getByTestId('library-selection-bar')).toHaveCount(0)
  await page.getByRole('button', { name: '編集', exact: true }).click()
  const bar = page.getByTestId('library-selection-bar')
  await expect(bar.getByTestId('library-selection-count')).toHaveText('0件選択中')
  await expect(bar.getByRole('button', { name: '外部リンクをダウンロード' })).toBeDisabled()

  // 編集中はカードを押しても詳細を開かず、選択が切り替わる。
  const alpha = page.getByRole('checkbox', { name: 'Test Comic Alpha' })
  await alpha.click()
  await expect(alpha).toHaveAttribute('aria-checked', 'true')
  await expect(page.getByText('作品を選択すると')).toBeVisible()
  await expect(bar.getByTestId('library-selection-count')).toHaveText('1件選択中')

  // 絞り込みで一覧から外れた作品は、選んでいても対象にしない。
  await page.getByLabel('検索', { exact: true }).fill('Beta')
  await expect(page.getByRole('checkbox', { name: 'Test Comic Alpha' })).toHaveCount(0)
  await expect(bar.getByTestId('library-selection-count')).toHaveText('0件選択中')
  await bar.getByLabel('表示中をすべて選択').check()
  await expect(page.getByRole('checkbox', { name: 'Test Comic Beta' })).toHaveAttribute('aria-checked', 'true')
  await page.getByLabel('検索', { exact: true }).fill('Test Comic')
  await expect(bar.getByTestId('library-selection-count')).toHaveText('2件選択中')

  if (process.env.SCREENSHOT_DIR) {
    await page.screenshot({ path: `${process.env.SCREENSHOT_DIR}/library-select-external-download.png` })
  }

  await bar.getByRole('button', { name: '外部リンクをダウンロード' }).click()
  await expect(bar.getByRole('status')).toContainText(
    '2作品の外部リンク2件をダウンロード待ちに追加しました(1件は既にダウンロード中・済み、1作品は外部リンクなし)。',
  )
  expect(requested).toHaveLength(1)
  expect(requested[0]).toHaveLength(2)
  expect(requested[0].some((p) => p.includes('Test Comic Alpha'))).toBe(true)
  expect(requested[0].some((p) => p.includes('Test Comic Beta'))).toBe(true)
  await expect(bar.getByTestId('library-selection-count')).toHaveText('0件選択中')
  await expect(bar.getByRole('link', { name: '進み具合を見る' })).toHaveAttribute('href', '/external-links')

  // 編集を終えると、カードを押したときに詳細を開くよう戻る。
  await bar.getByRole('button', { name: '編集を終了' }).click()
  await expect(page.getByTestId('library-selection-bar')).toHaveCount(0)
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()
  await expect(page.getByText('作品を選択すると')).toHaveCount(0)
})

test('作品を選んだ外部リンクの一括ダウンロードは、デブリッドサービスが未設定なら断る', async ({ page }) => {
  const res = await page.request.post('/api/external-links/download-works', { data: { paths: [await alphaPath(page)] } })
  expect(res.status()).toBe(400)
  expect(await res.text()).toContain('デブリッドサービスが設定されていません')
})
