import type { RunningTaskState } from './taskManager'
import type { ScrapeTask } from './types'

/** 直近実行に失敗件数があれば失敗ありとみなす。 */
export function hasFailures(lastFailed: number | null): boolean {
  return (lastFailed ?? 0) > 0
}

/** `task.running`(サーバー側の実行時状態)も合わせて見ることで、自動実行
 * スケジューラが開始したタスクにローカルのrunning Mapがまだ気づいて
 * いない場合でも実行中と判定できるようにする。 */
export function isBusy(task: ScrapeTask, runningState: RunningTaskState | null): boolean {
  return task.running || (runningState?.active ?? false)
}

/** ワーカースレッドプールが塞がっていて、まだ実処理が始まっていない状態か。
 * `runningState`が無い(ローカルではまだ実行中と気づいていない、例えば
 * 自動実行スケジューラが開始した直後)場合は判定できないため`false`を返す。 */
export function isQueued(runningState: RunningTaskState | null): boolean {
  return (runningState?.active ?? false) && (runningState?.queued ?? false)
}

/** バイト/秒を「1.2 MB/s」のような表示用文字列にする。 */
export function formatSpeed(bps: number): string {
  const units = ['B/s', 'KB/s', 'MB/s', 'GB/s']
  let value = bps
  let i = 0
  while (value >= 1024 && i < units.length - 1) {
    value /= 1024
    i += 1
  }
  return `${value.toFixed(value >= 10 || i === 0 ? 0 : 1)} ${units[i]}`
}

/** 検索語を比較用にそろえる(全角英数・全角スペースを半角に、大文字を小文字に)。 */
function normalizeForSearch(text: string): string {
  return text.normalize('NFKC').toLowerCase()
}

/** タスクが検索語に一致するか。タスク名・URL・出力先のどれかに含まれれば一致とし、
 * 空白で区切った複数の語はすべて含まれる場合(AND)だけ一致とする。空なら常に一致。 */
export function matchesTaskQuery(task: ScrapeTask, query: string): boolean {
  const terms = normalizeForSearch(query).split(/\s+/).filter(Boolean)
  if (terms.length === 0) return true
  const haystack = normalizeForSearch(`${task.name}\n${task.url}\n${task.outputDir}`)
  return terms.every((term) => haystack.includes(term))
}
