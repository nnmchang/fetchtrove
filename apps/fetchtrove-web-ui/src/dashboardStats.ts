// 稼働状況画面(`TaskDashboardPage`)の集計ロジック。描画から切り離して
// 単体テストできるよう、純粋関数だけを置く。

import { hasFailures } from './taskUtils'
import type { ProxyUsage, RunningTaskSnapshot, ScrapeTask } from './types'

/** タスク1件の、稼働状況画面での状態。上から順に優先して判定する。 */
export type TaskState = 'running' | 'queued' | 'failed' | 'succeeded' | 'never'

export const TASK_STATE_ORDER: TaskState[] = ['running', 'queued', 'failed', 'succeeded', 'never']

export const TASK_STATE_LABELS: Record<TaskState, string> = {
  running: '実行中',
  queued: '待機中(空き待ち)',
  failed: '前回失敗あり',
  succeeded: '前回成功',
  never: '未実行',
}

/** `running`はサーバーから取得した実行中タスク(IDごとのキュー待ちか)。
 * 自動実行スケジューラが開始した直後でまだ`running`に載っていない場合も
 * あるため、`task.running`が立っていれば実行中とみなす。 */
export function classifyTask(task: ScrapeTask, running: Map<string, boolean>): TaskState {
  const queued = running.get(task.id)
  if (queued === true) return 'queued'
  if (queued === false || task.running) return 'running'
  if (task.lastRunAt == null) return 'never'
  return hasFailures(task.lastFailed) ? 'failed' : 'succeeded'
}

export function countTaskStates(tasks: ScrapeTask[], running: Map<string, boolean>): Record<TaskState, number> {
  const counts: Record<TaskState, number> = { running: 0, queued: 0, failed: 0, succeeded: 0, never: 0 }
  for (const task of tasks) counts[classifyTask(task, running)] += 1
  return counts
}

/** 速度グラフの1点(区間の終わりの時刻と、その区間の平均バイト/秒)。 */
export interface SpeedPoint {
  at: number
  bps: number
}

/** 1秒ごとのバイト数(最後は集計途中の秒)を`bucketSecs`秒ごとの平均速度に
 * まとめる。集計途中の最後の秒は速度を実際より低く見せるので除き、区切りに
 * 満たない先頭の端数も捨てる。`now`は`history`の最後の要素の時刻。 */
export function bucketSpeed(history: number[], now: number, bucketSecs: number): SpeedPoint[] {
  const complete = history.slice(0, -1)
  const lastAt = now - 1
  const count = Math.floor(complete.length / bucketSecs)
  const start = complete.length - count * bucketSecs
  const points: SpeedPoint[] = []
  for (let i = 0; i < count; i++) {
    const from = start + i * bucketSecs
    const sum = complete.slice(from, from + bucketSecs).reduce((a, b) => a + b, 0)
    points.push({ at: lastAt - (count - 1 - i) * bucketSecs, bps: sum / bucketSecs })
  }
  return points
}

/** 直近`secs`秒(集計途中の最後の秒を除く)の平均速度(バイト/秒)。 */
export function recentSpeed(history: number[], secs: number): number {
  const complete = history.slice(0, -1).slice(-secs)
  if (complete.length === 0) return 0
  return complete.reduce((a, b) => a + b, 0) / complete.length
}

/** 処理済み件数のペースから、残り時間(秒)の目安を出す。件数が確定して
 * いない・まだ1件も終わっていない・キュー待ちの場合は出せないので`null`。 */
export function estimateRemainingSecs(task: RunningTaskSnapshot, now: number): number | null {
  if (task.queued || task.itemTotal == null || task.itemCurrent == null || task.itemCurrent <= 0) return null
  const elapsed = Math.max(0, now - task.startedAt)
  const remaining = Math.max(0, task.itemTotal - task.itemCurrent)
  return (elapsed / task.itemCurrent) * remaining
}

/** 自動実行の次回予定。スケジューラは1分ごとに見るので、予定時刻を
 * 過ぎていても実際に動くのは最大1分後になる。 */
export interface UpcomingRun {
  task: ScrapeTask
  /** 次に実行される予定時刻(unix秒)。一度も実行していなければ`now`。 */
  dueAt: number
}

export function upcomingAutoRuns(tasks: ScrapeTask[], running: Map<string, boolean>, now: number): UpcomingRun[] {
  return tasks
    .filter((t) => t.enabled && t.autoRun && !t.running && !running.has(t.id))
    .map((task) => ({
      task,
      dueAt: task.lastRunAt == null ? now : Math.max(now, task.lastRunAt + task.intervalMinutes * 60),
    }))
    .sort((a, b) => a.dueAt - b.dueAt || a.task.name.localeCompare(b.task.name))
}

/** 秒数を「3分20秒」「1時間5分」のような表示用の文字列にする。 */
export function formatDuration(secs: number): string {
  const s = Math.max(0, Math.round(secs))
  if (s < 60) return `${s}秒`
  const m = Math.floor(s / 60)
  // 10分を超えると秒単位の精度は意味が無く、ポーリングのたびに数字が揺れるだけなので省く。
  if (m < 10) return `${m}分${s % 60 > 0 ? `${s % 60}秒` : ''}`
  if (m < 60) return `${m}分`
  const h = Math.floor(m / 60)
  return `${h}時間${m % 60 > 0 ? `${m % 60}分` : ''}`
}

/** 自動実行の間隔(分)を「30分」「2時間」「1日」のような表示用の文字列にする。 */
export function formatInterval(minutes: number): string {
  if (minutes >= 1440 && minutes % 1440 === 0) return `${minutes / 1440}日`
  if (minutes >= 60 && minutes % 60 === 0) return `${minutes / 60}時間`
  return `${minutes}分`
}

/** バイト数を「12.3 MB」のような表示用の文字列にする。 */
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

/** 速度グラフの縦軸の上限と目盛り(きりのよい値)。止まっている間も目盛りが
 * 「500 B/s」のような半端な値にならないよう、上限は最低でも4KB/sにする。 */
export function niceSpeedTicks(max: number, tickCount = 4): number[] {
  const top = Math.max(max, 4 * 1024)
  const rawStep = top / tickCount
  const magnitude = 1024 ** Math.floor(Math.log(rawStep) / Math.log(1024))
  const unitStep = rawStep / magnitude
  const nice = [1, 2, 2.5, 5, 10, 20, 25, 50, 100, 200, 250, 500, 1000].find((n) => n >= unitStep) ?? 1000
  const step = nice * magnitude
  const ticks: number[] = []
  for (let v = 0; v < top + step * 0.999; v += step) ticks.push(v)
  return ticks
}

/** プロキシ1つの状態(稼働状況画面の表示用)。 */
export type ProxyState = 'benched' | 'active' | 'idle' | 'unused'

export const PROXY_STATE_LABELS: Record<ProxyState, string> = {
  benched: '休止中',
  active: '使用中',
  idle: '待機',
  unused: '未使用',
}

/** 状態ごとの色(稼働状況画面の色帯・一覧の文字色)。 */
export const PROXY_STATE_COLOR: Record<ProxyState, string> = {
  benched: 'var(--danger)',
  active: 'var(--success)',
  idle: 'var(--text-secondary)',
  unused: 'var(--text-tertiary)',
}

/** 直近1分にリクエストを送ったか、受信したか(大きなファイルは1回のリクエストで
 * 長く受信し続けるため、リクエストが無くても受信していれば使っている)。 */
function usedLastMinute(proxy: ProxyUsage): boolean {
  return proxy.requestsLastMinute > 0 || proxy.bytesLastMinute > 0
}

/** 失敗が続いて休止中 > 直近1分に使った > 以前に使った > 一度も使っていない、の順に判定する。 */
export function proxyState(proxy: ProxyUsage): ProxyState {
  if (proxy.benchedSecs != null) return 'benched'
  if (usedLastMinute(proxy)) return 'active'
  if (proxy.lastUsed != null) return 'idle'
  return 'unused'
}

/** プロキシが実際に使われているかの一文。 */
export function summarizeProxyUsage(proxies: ProxyUsage[]): string {
  const viaProxy = proxies.filter((p) => p.label != null)
  const direct = proxies.find((p) => p.label == null)
  if (viaProxy.length === 0) return 'プロキシは使っていません。すべて直接通信しています。'
  const active = viaProxy.filter(usedLastMinute).length
  const requests = viaProxy.reduce((sum, p) => sum + p.requestsLastMinute, 0)
  const bytes = viaProxy.reduce((sum, p) => sum + p.bytesLastMinute, 0)
  const benched = viaProxy.filter((p) => p.benchedSecs != null).length
  const parts = [
    active === 0
      ? `${viaProxy.length}件のプロキシを設定しています(直近1分の通信はありません)`
      : `直近1分で${viaProxy.length}件中${active}件のプロキシを使い、${formatBytes(bytes)}を受信しました(リクエスト${requests}件)`,
  ]
  if (benched > 0) parts.push(`${benched}件は失敗が続いたため休止中です`)
  if (direct && usedLastMinute(direct)) {
    const amount =
      direct.bytesLastMinute > 0
        ? `${formatBytes(direct.bytesLastMinute)}(リクエスト${direct.requestsLastMinute}件)`
        : `${direct.requestsLastMinute}件`
    parts.push(`プロキシを通さない通信が${amount}あります`)
  }
  return `${parts.join('。')}。`
}

/** 表示する順: 直近1分の転送量が多い順、同じならリクエスト数、累計の転送量・リクエスト数の
 * 多い順(元の順は保つ)。 */
export function sortProxyUsage(proxies: ProxyUsage[]): ProxyUsage[] {
  return proxies
    .map((p, i) => [p, i] as const)
    .sort(
      ([a, i], [b, j]) =>
        b.bytesLastMinute - a.bytesLastMinute ||
        b.requestsLastMinute - a.requestsLastMinute ||
        b.bytesTotal - a.bytesTotal ||
        b.requestsTotal - a.requestsTotal ||
        i - j,
    )
    .map(([p]) => p)
}

/** 「すべて停止」の対象: 実行中または空き待ちの保存済みタスク。 */
export function stoppableTaskIds(tasks: ScrapeTask[], running: Map<string, boolean>): string[] {
  return tasks.filter((t) => t.running || running.has(t.id)).map((t) => t.id)
}

/** 「すべて実行」の対象: 有効で、まだ実行中・空き待ちでない保存済みタスク。 */
export function runnableTaskIds(tasks: ScrapeTask[], running: Map<string, boolean>): string[] {
  return tasks.filter((t) => t.enabled && !t.running && !running.has(t.id)).map((t) => t.id)
}
