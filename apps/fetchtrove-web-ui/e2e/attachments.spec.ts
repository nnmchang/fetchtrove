import { expect, test } from '@playwright/test'

// 作品の添付ファイル(`e2e/fixtures/output/Test Comic Beta.files/`)の表示。
// bonus.zip の中身は、無圧縮のwebm動画・圧縮したjpg・テキスト・表示できないpsd・
// macOSのリソースフォーク(`__MACOSX/`)。voice.mp3 は表示できないファイル。

test('添付ファイルを保存でき、zipの中の画像・動画・テキストは展開せずに表示される', async ({ page }) => {
  await page.goto('/library')
  // 動画は表示した時点で(`preload="metadata"`)`Range`付きで要求される。
  const partial = page.waitForResponse((res) => res.url().includes('/api/work/attachment-page') && res.status() === 206)
  await page.getByRole('button', { name: /Test Comic Beta/ }).click()

  const section = page.getByTestId('attachments')
  await expect(section).toContainText('添付ファイル(2件)')
  const [zip, mp3] = [section.getByTestId('attachment').nth(0), section.getByTestId('attachment').nth(1)]
  await expect(zip).toContainText('bonus.zip')
  await expect(mp3).toContainText('voice.mp3')
  await expect(zip.getByRole('link', { name: /保存/ })).toHaveAttribute('href', /attachment-file\?.*file=bonus\.zip/)
  await expect(mp3.getByRole('link', { name: /保存/ })).toBeVisible()
  await expect(mp3.locator('img, video')).toHaveCount(0)

  // zipの中の画像(圧縮されている)は読み込めて、押すと拡大表示できる。
  const image = zip.locator('img')
  await expect(image).toHaveCount(1)
  await expect.poll(() => image.evaluate((img: HTMLImageElement) => img.naturalWidth)).toBeGreaterThan(0)

  // テキストは中身がそのまま出る。psdと`__MACOSX/`は出ない。
  await expect(zip.getByTestId('external-text')).toContainText('おまけの説明です。')
  await expect(zip).not.toContainText('model.psd')

  // zipの中の無圧縮の動画は、zip内の位置から部分取得で再生・シークできる。
  const video = zip.locator('video')
  await expect(video).toHaveCount(1)
  const result = await video.evaluate(async (v: HTMLVideoElement) => {
    v.muted = true
    await v.play()
    v.currentTime = 2
    await new Promise((resolve) => v.addEventListener('seeked', resolve, { once: true }))
    return { currentTime: v.currentTime, error: v.error?.code ?? null }
  })
  expect(result.error).toBeNull()
  expect(result.currentTime).toBeGreaterThanOrEqual(1.9)
  expect((await partial).headers()['content-range']).toMatch(/^bytes \d+-\d+\/\d+$/)

  await image.click()
  await expect(page.getByRole('dialog')).toBeVisible()
})

test('ページの無い作品(音声だけの投稿等)もビューアで本文と添付ファイルを見られ、音声はその場で再生できる', async ({ page }) => {
  // ページの無い作品は、添付ファイルのある作品の`/api/work`からページを抜いて作る
  // (フィクスチャを増やすと作品数を数える他のテストに響くため)。
  await page.route(/\/api\/work\?/, async (route) => {
    const res = await route.fetch()
    const detail = await res.json()
    await route.fulfill({ response: res, json: { ...detail, pages: [], kind: 'manga' } })
  })
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Beta/ }).click()
  await page.getByText('ビューアを開く', { exact: true }).click()
  // 作品一覧の詳細にも同じ再生欄がある。それを見て終わらないよう、一覧が消えるのを待つ。
  await expect(page.getByTestId('library-drop-area')).toHaveCount(0)

  await expect(page.getByText('ページがありません')).toHaveCount(0)
  const mp3 = page.getByTestId('attachments').getByTestId('attachment').filter({ hasText: 'voice.mp3' })
  const audio = mp3.getByTestId('attachment-audio')
  await expect(audio).toHaveAttribute('src', /attachment-file\?.*file=voice\.mp3/)
  // zipは音声ではないので再生欄を出さない。
  await expect(page.getByTestId('attachment-audio')).toHaveCount(1)

  const src = (await audio.getAttribute('src'))!
  expect((await page.request.get(src)).headers()['content-type']).toBe('audio/mpeg')
})

test('添付ファイルの無い作品には添付ファイルの枠を出さない', async ({ page }) => {
  await page.goto('/library')
  await page.getByRole('button', { name: /Test Comic Alpha/ }).click()
  await expect(page.getByText('ビューアを開く', { exact: true })).toBeVisible()
  await expect(page.getByTestId('attachments')).toHaveCount(0)
})

test('添付ファイルの名前でフォルダの外のファイルは取れない', async ({ page }) => {
  const [root] = (await (await page.request.get('/api/library/roots')).json()) as string[]
  const library = (await (await page.request.get(`/api/library?dir=${encodeURIComponent(root)}`)).json()) as {
    items: { path: string; title: string }[]
  }
  const beta = encodeURIComponent(library.items.find((item) => item.title === 'Test Comic Beta')!.path)
  const ok = await page.request.get(`/api/work/attachment-file?path=${beta}&file=voice.mp3`)
  expect(ok.status()).toBe(200)
  expect(ok.headers()['content-disposition']).toContain('voice.mp3')
  for (const file of ['../Test Comic Alpha.cbz', '..%2FTest%20Comic%20Alpha.cbz']) {
    const res = await page.request.get(`/api/work/attachment-file?path=${beta}&file=${file}`)
    expect(res.status()).toBe(404)
  }
})
