// @vitest-environment jsdom
import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import type { TaskProgressSnapshot } from './types'

/** テスト用のWebSocket。送った内容を記録し、サーバー側の振る舞いをテストから起こす。 */
class FakeWebSocket {
  static readonly CONNECTING = 0
  static readonly OPEN = 1
  static readonly CLOSED = 3
  static instances: FakeWebSocket[] = []

  readyState = FakeWebSocket.CONNECTING
  sent: unknown[] = []
  onopen: (() => void) | null = null
  onmessage: ((event: { data: string }) => void) | null = null
  onclose: (() => void) | null = null

  url: string

  constructor(url: string) {
    this.url = url
    FakeWebSocket.instances.push(this)
  }

  send(data: string) {
    this.sent.push(JSON.parse(data))
  }

  close() {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.()
  }

  // ---- サーバー側の振る舞い ----
  open() {
    this.readyState = FakeWebSocket.OPEN
    this.onopen?.()
  }

  receive(msg: unknown) {
    this.onmessage?.({ data: JSON.stringify(msg) })
  }

  drop() {
    this.readyState = FakeWebSocket.CLOSED
    this.onclose?.()
  }
}

const snapshot = (overrides: Partial<TaskProgressSnapshot> = {}): TaskProgressSnapshot => ({
  queued: false,
  status: '',
  searchCurrent: null,
  searchTotal: null,
  itemCurrent: null,
  itemTotal: null,
  pageCurrent: null,
  pageTotal: null,
  bytesTotal: 0,
  succeeded: 0,
  skipped: 0,
  failed: 0,
  unavailable: 0,
  startedAt: 0,
  log: [],
  ...overrides,
})

const handlers = () => ({ onProgress: vi.fn(), onFinished: vi.fn(), onLost: vi.fn() })

// 接続はモジュール単位の状態なので、テストごとにモジュールを読み込み直す。
async function load() {
  vi.resetModules()
  return import('./taskEvents')
}

beforeEach(() => {
  FakeWebSocket.instances = []
  vi.stubGlobal('WebSocket', FakeWebSocket)
  vi.useFakeTimers()
})

afterEach(() => {
  vi.useRealTimers()
  vi.unstubAllGlobals()
})

describe('taskEvents', () => {
  it('shares one connection, sends every watch on open, and routes messages per task', async () => {
    const { watchTask } = await load()
    const a = handlers()
    const b = handlers()
    watchTask('a', a)
    watchTask('b', b)
    expect(FakeWebSocket.instances).toHaveLength(1)
    const ws = FakeWebSocket.instances[0]
    expect(ws.url).toMatch(/\/api\/tasks\/events$/)

    ws.open()
    expect(ws.sent).toEqual([{ type: 'watch', ids: ['a', 'b'] }])

    ws.receive({ type: 'updates', progress: [{ id: 'a', progress: snapshot({ itemTotal: 3 }) }], finished: [] })
    expect(a.onProgress).toHaveBeenCalledWith(expect.objectContaining({ itemTotal: 3 }))
    expect(b.onProgress).not.toHaveBeenCalled()

    ws.receive({ type: 'updates', progress: [], finished: ['b'] })
    expect(b.onFinished).toHaveBeenCalledOnce()
  })

  it('applies every task in one updates message', async () => {
    const { watchTask } = await load()
    const a = handlers()
    const b = handlers()
    const c = handlers()
    watchTask('a', a)
    watchTask('b', b)
    watchTask('c', c)
    const ws = FakeWebSocket.instances[0]
    ws.open()

    ws.receive({
      type: 'updates',
      progress: [
        { id: 'a', progress: snapshot({ status: 'A' }) },
        { id: 'b', progress: snapshot({ status: 'B' }) },
      ],
      finished: ['c'],
    })
    expect(a.onProgress).toHaveBeenCalledWith(expect.objectContaining({ status: 'A' }))
    expect(b.onProgress).toHaveBeenCalledWith(expect.objectContaining({ status: 'B' }))
    expect(c.onFinished).toHaveBeenCalledOnce()
    expect(ws.readyState).toBe(FakeWebSocket.OPEN)
  })

  it('closes the connection once nothing is subscribed', async () => {
    const { watchTask, unwatchTask } = await load()
    watchTask('a', handlers())
    const ws = FakeWebSocket.instances[0]
    ws.open()
    watchTask('b', handlers())
    expect(ws.sent.at(-1)).toEqual({ type: 'watch', ids: ['b'] })

    ws.receive({ type: 'updates', progress: [], finished: ['a'] })
    expect(ws.readyState).toBe(FakeWebSocket.OPEN)
    unwatchTask('b')
    expect(ws.readyState).toBe(FakeWebSocket.CLOSED)
    // 自分から切った場合は再接続しない。
    vi.advanceTimersByTime(60_000)
    expect(FakeWebSocket.instances).toHaveLength(1)
  })

  it('reconnects with backoff and re-sends the subscriptions', async () => {
    const { watchTask, subscribeDashboard } = await load()
    const onError = vi.fn()
    watchTask('a', handlers())
    subscribeDashboard({ onData: vi.fn(), onError })
    FakeWebSocket.instances[0].open()
    FakeWebSocket.instances[0].drop()
    expect(onError).toHaveBeenCalledOnce()

    vi.advanceTimersByTime(999)
    expect(FakeWebSocket.instances).toHaveLength(1)
    vi.advanceTimersByTime(1)
    const ws = FakeWebSocket.instances[1]
    ws.open()
    expect(ws.sent).toEqual([
      { type: 'watch', ids: ['a'] },
      { type: 'dashboard', enabled: true },
    ])
  })

  it('gives up on watched tasks after repeated connection failures', async () => {
    const { watchTask } = await load()
    const a = handlers()
    watchTask('a', a)
    for (let i = 0; i < 10; i++) {
      FakeWebSocket.instances.at(-1)!.drop()
      vi.advanceTimersByTime(30_000)
    }
    expect(a.onLost).toHaveBeenCalledWith(10)
    // 追跡するものが無くなれば、つなぎ直すのもやめる。
    const count = FakeWebSocket.instances.length
    vi.advanceTimersByTime(60_000)
    expect(FakeWebSocket.instances).toHaveLength(count)
  })

  it('toggles the dashboard subscription on the open connection', async () => {
    const { watchTask, subscribeDashboard } = await load()
    watchTask('a', handlers())
    const ws = FakeWebSocket.instances[0]
    ws.open()
    const onData = vi.fn()
    const unsubscribe = subscribeDashboard({ onData, onError: vi.fn() })
    expect(ws.sent.at(-1)).toEqual({ type: 'dashboard', enabled: true })

    ws.receive({ type: 'dashboard', dashboard: { workerCount: 8 } })
    expect(onData).toHaveBeenCalledWith({ workerCount: 8 })

    unsubscribe()
    expect(ws.sent.at(-1)).toEqual({ type: 'dashboard', enabled: false })
    expect(ws.readyState).toBe(FakeWebSocket.OPEN)
  })
})
