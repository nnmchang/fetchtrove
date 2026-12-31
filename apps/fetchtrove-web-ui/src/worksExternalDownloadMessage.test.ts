import { describe, expect, it } from 'vitest'
import { worksExternalDownloadMessage } from './worksExternalDownloadMessage'

const result = { queued: 0, skipped: 0, worksWithoutLinks: 0, unreadableWorks: 0 }

describe('worksExternalDownloadMessage', () => {
  it('追加した件数を伝える', () => {
    expect(worksExternalDownloadMessage(2, { ...result, queued: 3 })).toBe(
      '2作品の外部リンク3件をダウンロード待ちに追加しました。',
    )
  })

  it('追加しなかった理由を添える', () => {
    expect(
      worksExternalDownloadMessage(5, { queued: 1, skipped: 2, worksWithoutLinks: 3, unreadableWorks: 1 }),
    ).toBe(
      '5作品の外部リンク1件をダウンロード待ちに追加しました(2件は既にダウンロード中・済み、3作品は外部リンクなし、1作品は読み込めませんでした)。',
    )
  })

  it('1件も追加しなかったことを伝える', () => {
    expect(worksExternalDownloadMessage(2, { ...result, worksWithoutLinks: 2 })).toBe(
      '2作品に、新しくダウンロードする外部リンクはありませんでした(2作品は外部リンクなし)。',
    )
  })
})
