// タスクの進捗・稼働状況のWebSocket(`/api/tasks/events`、サーバー側は
// `handlers/task_events.rs`)のクライアント。タブごとに1本の接続を共有し、
// 追跡中のタスクの進捗と稼働状況画面のデータを受け取る。
//
// 以前は実行中タスク1件ごとに`GET /tasks/{id}/progress`をポーリングしていた
// ため、同時に動かすタスクが増えるほどリクエストが増えていた。購読者
// (追跡中のタスク・稼働状況画面)がいる間だけ接続し、いなくなれば切る。

import type { TaskDashboard, TaskProgressSnapshot } from './types'

export interface TaskWatchHandlers {
  onProgress: (snapshot: TaskProgressSnapshot) => void
  /** 実行中でなくなった(完了・失敗・中断。結果はタスク一覧で確かめる)。以後は呼ばれない。 */
  onFinished: () => void
  /** サーバーにつながらない状態が続いたため追跡を諦めた。以後は呼ばれない。 */
  onLost: (failures: number) => void
}

export interface DashboardListener {
  onData: (dashboard: TaskDashboard) => void
  /** 接続が切れた(再接続は自動で試みる。次に`onData`が呼ばれれば復帰している)。 */
  onError: (message: string) => void
}

/** 追跡中のタスクの変化は、サーバーが1回の送信分を1つのメッセージにまとめて
 * 送る(タスクごとに別のメッセージだと、多数のタスクを同時に動かしたときに
 * 受信のたびに画面を描き直すことになるため)。ここでは同期的にまとめて
 * 反映するので、Reactの自動バッチングで描き直しは1回に収まる。 */
type ServerMessage =
  | {
      type: 'updates'
      progress: { id: string; progress: TaskProgressSnapshot }[]
      /** 実行中でなくなった(完了・失敗・中断)タスク。 */
      finished: string[]
    }
  | { type: 'dashboard'; dashboard: TaskDashboard }

type ClientMessage =
  | { type: 'watch'; ids: string[] }
  | { type: 'unwatch'; ids: string[] }
  | { type: 'dashboard'; enabled: boolean }

const RECONNECT_BASE_MS = 1000
const RECONNECT_MAX_MS = 30000
/** これだけ続けて接続に失敗したら、タスクの追跡を諦める(サーバーが落ちて
 * いる間、進捗が「実行中」のまま固まって見え続けるのを防ぐ)。 */
const MAX_CONSECUTIVE_FAILURES = 10

const watchers = new Map<string, TaskWatchHandlers>()
const dashboardListeners = new Set<DashboardListener>()
let socket: WebSocket | null = null
let reconnectTimer: ReturnType<typeof setTimeout> | null = null
/** 接続できないまま切れた回数(つながれば0に戻す)。 */
let failures = 0

/** `id`のタスクの進捗を追跡する。既に追跡中なら通知先を差し替える。 */
export function watchTask(id: string, handlers: TaskWatchHandlers) {
  const already = watchers.has(id)
  watchers.set(id, handlers)
  if (!already) send({ type: 'watch', ids: [id] })
  ensureConnected()
}

export function unwatchTask(id: string) {
  if (!watchers.delete(id)) return
  send({ type: 'unwatch', ids: [id] })
  disconnectIfIdle()
}

/** 稼働状況画面のデータを購読する。戻り値は購読の解除。 */
export function subscribeDashboard(listener: DashboardListener): () => void {
  dashboardListeners.add(listener)
  if (dashboardListeners.size === 1) send({ type: 'dashboard', enabled: true })
  ensureConnected()
  return () => {
    if (!dashboardListeners.delete(listener)) return
    if (dashboardListeners.size === 0) send({ type: 'dashboard', enabled: false })
    disconnectIfIdle()
  }
}

function hasSubscribers() {
  return watchers.size > 0 || dashboardListeners.size > 0
}

/** 接続中なら送る。接続中でなければ、つながった時点で購読の全体を送り直す(`onopen`)。 */
function send(msg: ClientMessage) {
  if (socket?.readyState === WebSocket.OPEN) socket.send(JSON.stringify(msg))
}

function ensureConnected() {
  if (socket || reconnectTimer || !hasSubscribers()) return
  connect()
}

function disconnectIfIdle() {
  if (hasSubscribers()) return
  if (reconnectTimer) clearTimeout(reconnectTimer)
  reconnectTimer = null
  failures = 0
  const ws = socket
  socket = null
  ws?.close()
}

function connect() {
  const scheme = location.protocol === 'https:' ? 'wss:' : 'ws:'
  const ws = new WebSocket(`${scheme}//${location.host}/api/tasks/events`)
  socket = ws

  ws.onopen = () => {
    failures = 0
    if (watchers.size > 0) ws.send(JSON.stringify({ type: 'watch', ids: [...watchers.keys()] } satisfies ClientMessage))
    if (dashboardListeners.size > 0) ws.send(JSON.stringify({ type: 'dashboard', enabled: true } satisfies ClientMessage))
  }

  ws.onmessage = (event) => {
    let msg: ServerMessage
    try {
      msg = JSON.parse(String(event.data)) as ServerMessage
    } catch {
      return
    }
    switch (msg.type) {
      case 'updates':
        for (const { id, progress } of msg.progress) watchers.get(id)?.onProgress(progress)
        for (const id of msg.finished) {
          const handlers = watchers.get(id)
          watchers.delete(id)
          handlers?.onFinished()
        }
        if (msg.finished.length > 0) disconnectIfIdle()
        break
      case 'dashboard':
        for (const listener of dashboardListeners) listener.onData(msg.dashboard)
        break
    }
  }

  ws.onclose = () => {
    // 自分から切った(購読者がいなくなった)場合や、既に張り直した後の古い接続は無視する。
    if (socket !== ws) return
    socket = null
    if (!hasSubscribers()) return

    failures += 1
    for (const listener of dashboardListeners) listener.onError('サーバーとの接続が切れました。再接続しています...')
    if (failures >= MAX_CONSECUTIVE_FAILURES) {
      const lost = [...watchers.values()]
      watchers.clear()
      for (const handlers of lost) handlers.onLost(failures)
      // 稼働状況画面は開いている限り(最大間隔で)つなぎ直し続ける。
      if (!hasSubscribers()) {
        failures = 0
        return
      }
    }
    // 指数バックオフ(1s→2s→4s→...、上限30s)。
    const delay = Math.min(RECONNECT_BASE_MS * 2 ** (failures - 1), RECONNECT_MAX_MS)
    reconnectTimer = setTimeout(() => {
      reconnectTimer = null
      ensureConnected()
    }, delay)
  }
}
