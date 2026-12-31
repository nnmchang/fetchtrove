import type { DownloadWorksExternalLinksResult } from './api'

/** 作品一覧で選んだ作品の外部リンクをまとめてダウンロード待ちに追加した結果の説明文。 */
export function worksExternalDownloadMessage(workCount: number, result: DownloadWorksExternalLinksResult): string {
  const { queued, skipped, worksWithoutLinks, unreadableWorks } = result
  const notes: string[] = []
  if (skipped > 0) notes.push(`${skipped}件は既にダウンロード中・済み`)
  if (worksWithoutLinks > 0) notes.push(`${worksWithoutLinks}作品は外部リンクなし`)
  if (unreadableWorks > 0) notes.push(`${unreadableWorks}作品は読み込めませんでした`)
  const suffix = notes.length > 0 ? `(${notes.join('、')})` : ''
  if (queued === 0) {
    return `${workCount}作品に、新しくダウンロードする外部リンクはありませんでした${suffix}。`
  }
  return `${workCount}作品の外部リンク${queued}件をダウンロード待ちに追加しました${suffix}。`
}
