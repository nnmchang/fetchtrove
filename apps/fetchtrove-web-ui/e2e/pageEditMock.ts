import { expect, type Page } from '@playwright/test'

/** 差し替えた`Test Comic Alpha`の内容(他の作品の読み込みは差し替えない)。テストの途中で書き換えると、以後の応答に使う。 */
export interface MockWork {
  kind: string
  version: string
  names: string[]
  settings: Record<string, unknown>
  /** `null`以外なら、保存・読み込みをこの内容で失敗させる。 */
  failure: { status: number; body: string } | null
  loadFailure: { status: number; body: string } | null
  /** 保存の応答を、これが終わるまで返さない。 */
  hold: Promise<void> | null
  /** 読み込みの応答を、これが終わるまで返さない。 */
  loadHold: Promise<void> | null
  /** 表示設定・読書位置の保存の応答を、これが終わるまで返さない。 */
  settingsHold: Promise<void> | null
  /** 作品を読み込んだ回数。 */
  loads: number
  /** 保存したときにサーバーが直す読書位置。 */
  positionAfterEdit: number | null
  edits: { version: string; expected: string[]; order: string[] }[]
  savedSettings: { lastReadPage: number }[]
}

export async function mockWork(page: Page, options: Partial<MockWork> = {}): Promise<MockWork> {
  const work: MockWork = {
    kind: 'manga',
    version: 'v1',
    names: ['1.png', '2.png', '3.png', '4.png'],
    failure: null,
    loadFailure: null,
    hold: null,
    loadHold: null,
    settingsHold: null,
    loads: 0,
    positionAfterEdit: null,
    edits: [],
    savedSettings: [],
    ...options,
    settings: {
      spreadMode: 'auto',
      railPos: 'side',
      rtl: true,
      coverAlone: false,
      railCollapsed: false,
      lastReadPage: null,
      completedAt: null,
      ...options.settings,
    },
  }
  let edited = 1
  let detail: { pages: { url: string }[] } | undefined
  await page.route('**/api/work?*', async (route) => {
    if (!route.request().url().includes('Alpha')) return route.fallback()
    work.loads += 1
    if (work.loadFailure) return route.fulfill(work.loadFailure)
    const original = detail ?? (await (await route.fetch()).json())
    detail = original
    await work.loadHold
    const url = original.pages[0].url.replace(/&v=.*/, '')
    const pages = work.names.map((name, index) => ({
      index,
      name,
      url: `${url}&name=${encodeURIComponent(name)}&v=${work.version}`,
      isWide: false,
      isVideo: name.endsWith('.webm'),
    }))
    await route.fulfill({ json: { ...original, kind: work.kind, version: work.version, pages } })
  })
  await page.route('**/api/work/viewer-settings*', async (route) => {
    if (route.request().method() === 'GET') {
      return route.request().url().includes('Alpha') ? route.fulfill({ json: work.settings }) : route.fallback()
    }
    const { path, ...settings } = route.request().postDataJSON()
    if (path.includes('Alpha')) {
      work.savedSettings.push(settings)
      work.settings = settings
      await work.settingsHold
    }
    await route.fulfill({ status: 204 })
  })
  await page.route('**/api/work/pages', async (route) => {
    if (route.request().method() === 'POST') {
      return route.fulfill({ json: { pageCount: work.names.length + 1, addedPages: 1, addedAttachments: 0, thumbnailChanged: false } })
    }
    const { version, expected, order } = route.request().postDataJSON()
    work.edits.push({ version, expected, order })
    await work.hold
    if (work.failure) return route.fulfill(work.failure)
    edited += 1
    work.version = `v${edited}`
    // 順番を変えると、連番の名前が付く。
    const kept = expected.filter((name: string) => order.includes(name))
    const reordered = kept.some((name: string, i: number) => name !== order[i])
    work.names = reordered ? order.map((_name: string, i: number) => `00${i}.png`) : order
    if (work.positionAfterEdit) work.settings = { ...work.settings, lastReadPage: work.positionAfterEdit }
    await route.fulfill({ json: { pageCount: order.length, thumbnailChanged: false } })
  })
  return work
}

/** 一覧から`Test Comic Alpha`をビューアで開く。 */
export async function openViewer(page: Page) {
  await page.goto('/library')
  await openFromList(page, 'Test Comic Alpha')
}

/** 表示中の一覧から、作品をビューアで開く。 */
export async function openFromList(page: Page, title: string) {
  await page.getByRole('button', { name: new RegExp(title) }).click()
  await page.getByRole('region', { name: `${title}の詳細` }).getByText(/^(ビューアを開く|続きから読む.*)$/).click()
  await expect(page).toHaveURL(/\/viewer/)
}

/** `await`させておく約束と、それを終わらせる関数。 */
export function hold(): { until: Promise<void>; release: () => void } {
  let release!: () => void
  const until = new Promise<void>((resolve) => {
    release = resolve
  })
  return { until, release }
}

export const editToggle = (page: Page) => page.getByRole('button', { name: '編集', exact: true })
export const editor = (page: Page) => page.getByRole('region', { name: 'ページの編集' })
export const tile = (page: Page, n: number) => page.getByRole('checkbox', { name: `${n}ページ目`, exact: true })

/** 編集画面に並んでいるページの名前(`mockWork`がURLに入れたもの)。 */
export const pageNames = (page: Page) =>
  editor(page)
    .getByRole('checkbox')
    .locator('img, video')
    .evaluateAll((media) => media.map((m) => new URL((m as HTMLImageElement).src).searchParams.get('name')))
