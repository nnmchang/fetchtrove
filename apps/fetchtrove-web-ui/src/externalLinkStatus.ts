import type { ExternalLink } from './types'

/** バイト数を「1.2 MB」のような表示用文字列にする。 */
export function formatBytes(bytes: number): string {
  const units = ['B', 'KB', 'MB', 'GB', 'TB']
  let value = bytes
  let i = 0
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024
    i += 1
  }
  return `${value.toFixed(value >= 10 || i === 0 ? 0 : 1)} ${units[i]}`
}

/** 外部リンクのダウンロード状況の表示用文字列(作品の詳細・未ダウンロード一覧で共通)。 */
export function statusText(
  link: Pick<ExternalLink, 'status' | 'receivedBytes' | 'totalBytes'> & { fileSize?: number | null },
): string {
  switch (link.status) {
    case 'queued':
      return '順番待ち'
    case 'running': {
      if (link.receivedBytes === null) return 'リンクを解除中...'
      const received = formatBytes(link.receivedBytes)
      if (!link.totalBytes) return `ダウンロード中 ${received}`
      const percent = Math.min(100, Math.floor((link.receivedBytes / link.totalBytes) * 100))
      return `ダウンロード中 ${received} / ${formatBytes(link.totalBytes)}(${percent}%)`
    }
    case 'done':
      return link.fileSize != null ? `保存済み(${formatBytes(link.fileSize)})` : '保存済み'
    case 'failed':
      return '失敗'
    default:
      return '未ダウンロード'
  }
}

/** 順番待ち・ダウンロード中なら`true`(状況を取り直し続ける・ボタンを出さない判定)。 */
export function isActive(link: Pick<ExternalLink, 'status'>): boolean {
  return link.status === 'queued' || link.status === 'running'
}
