import type { WorkEntry } from './types'

export type ReadStatus = 'unread' | 'reading' | 'done'

/** 未読/読書中/読了を判定する。`completedAt`を優先し、途中まで戻って
 * 読み返していても「読了」表示のままにする(読了の取り消しは対象外)。 */
export function readStatus(entry: Pick<WorkEntry, 'lastReadPage' | 'completedAt'>): ReadStatus {
  if (entry.completedAt != null) return 'done'
  if (entry.lastReadPage != null && entry.lastReadPage > 0) return 'reading'
  return 'unread'
}

/** 進捗バー用の0〜1の割合。ページ数が不明(0)なら常に0。 */
export function readProgressFraction(entry: Pick<WorkEntry, 'lastReadPage' | 'pageCount'>): number {
  if (!entry.pageCount || !entry.lastReadPage) return 0
  return Math.min(1, entry.lastReadPage / entry.pageCount)
}
