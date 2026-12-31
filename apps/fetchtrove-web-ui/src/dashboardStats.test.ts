import { describe, expect, it } from 'vitest'
import {
  bucketSpeed,
  classifyTask,
  countTaskStates,
  estimateRemainingSecs,
  formatDuration,
  formatInterval,
  niceSpeedTicks,
  runnableTaskIds,
  stoppableTaskIds,
  proxyState,
  recentSpeed,
  sortProxyUsage,
  summarizeProxyUsage,
  upcomingAutoRuns,
} from './dashboardStats'
import type { ProxyUsage, RunningTaskSnapshot, ScrapeTask } from './types'

function task(overrides: Partial<ScrapeTask> = {}): ScrapeTask {
  return {
    id: 't1',
    name: 'タスク',
    url: 'https://example.com/',
    outputDir: 'output',
    force: false,
    enabled: true,
    autoRun: false,
    skipKnownListing: false,
    usePageCache: false,
    downloadExternalLinks: false,
    intervalMinutes: 60,
    lastRunAt: null,
    lastResult: null,
    lastSucceeded: null,
    lastFailed: null,
    lastSkipped: null,
    lastFailedItems: [],
    lastUnavailable: null,
    lastUnavailableItems: [],
    createdAt: 0,
    running: false,
    ...overrides,
  }
}

function runningSnapshot(overrides: Partial<RunningTaskSnapshot> = {}): RunningTaskSnapshot {
  return {
    id: 't1',
    name: 'タスク',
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
    startedAt: 1000,
    log: [],
    ...overrides,
  }
}

describe('classifyTask', () => {
  it('実行中・キュー待ちは前回の結果より優先する', () => {
    const failedBefore = task({ lastRunAt: 1, lastFailed: 2 })
    expect(classifyTask(failedBefore, new Map([['t1', false]]))).toBe('running')
    expect(classifyTask(failedBefore, new Map([['t1', true]]))).toBe('queued')
  })

  it('サーバーの一覧にまだ載っていなくてもtask.runningなら実行中', () => {
    expect(classifyTask(task({ running: true }), new Map())).toBe('running')
  })

  it('前回の結果で成功・失敗あり・未実行を分ける', () => {
    expect(classifyTask(task(), new Map())).toBe('never')
    expect(classifyTask(task({ lastRunAt: 1, lastFailed: 0 }), new Map())).toBe('succeeded')
    expect(classifyTask(task({ lastRunAt: 1, lastFailed: 1 }), new Map())).toBe('failed')
  })

  it('countTaskStatesは全状態のキーを0埋めして数える', () => {
    const counts = countTaskStates([task(), task({ id: 't2', lastRunAt: 1, lastFailed: 0 })], new Map())
    expect(counts).toEqual({ running: 0, queued: 0, failed: 0, succeeded: 1, never: 1 })
  })
})

describe('bucketSpeed / recentSpeed', () => {
  it('集計途中の最後の秒と、区切りに満たない先頭を除いて平均する', () => {
    // 古い順: [端数1件] [10,20] [30,40] [集計途中]
    const history = [999, 10, 20, 30, 40, 5000]
    expect(bucketSpeed(history, 105, 2)).toEqual([
      { at: 102, bps: 15 },
      { at: 104, bps: 35 },
    ])
  })

  it('recentSpeedは集計途中の最後の秒を含めない', () => {
    expect(recentSpeed([100, 200, 300, 999999], 2)).toBe(250)
    expect(recentSpeed([5], 5)).toBe(0)
  })
})

describe('estimateRemainingSecs', () => {
  it('処理済み件数のペースから残り時間を出す', () => {
    expect(estimateRemainingSecs(runningSnapshot({ itemCurrent: 2, itemTotal: 10, startedAt: 1000 }), 1060)).toBe(240)
  })

  it('件数が未確定・0件・キュー待ちなら出さない', () => {
    expect(estimateRemainingSecs(runningSnapshot(), 1060)).toBeNull()
    expect(estimateRemainingSecs(runningSnapshot({ itemCurrent: 0, itemTotal: 10 }), 1060)).toBeNull()
    expect(estimateRemainingSecs(runningSnapshot({ queued: true, itemCurrent: 2, itemTotal: 10 }), 1060)).toBeNull()
  })
})

describe('upcomingAutoRuns', () => {
  it('自動実行のタスクだけを予定の早い順に並べ、実行中のものは除く', () => {
    const now = 10_000
    const tasks = [
      task({ id: 'late', name: 'b', autoRun: true, lastRunAt: now, intervalMinutes: 60 }),
      task({ id: 'never', name: 'a', autoRun: true }),
      task({ id: 'manual', autoRun: false }),
      task({ id: 'busy', autoRun: true, running: true }),
      task({ id: 'queued', autoRun: true }),
    ]
    const upcoming = upcomingAutoRuns(tasks, new Map([['queued', true]]), now)
    expect(upcoming.map((u) => [u.task.id, u.dueAt])).toEqual([
      ['never', now],
      ['late', now + 3600],
    ])
  })

  it('予定時刻を過ぎていれば今を予定時刻とする', () => {
    const [run] = upcomingAutoRuns([task({ autoRun: true, lastRunAt: 0, intervalMinutes: 1 })], new Map(), 500)
    expect(run.dueAt).toBe(500)
  })
})

describe('formatDuration', () => {
  it('単位を繰り上げて端数が0なら省く', () => {
    expect(formatDuration(42)).toBe('42秒')
    expect(formatDuration(200)).toBe('3分20秒')
    expect(formatDuration(120)).toBe('2分')
    expect(formatDuration(3598)).toBe('59分')
    expect(formatDuration(3900)).toBe('1時間5分')
  })
})

describe('formatInterval', () => {
  it('割り切れる最大の単位で出す', () => {
    expect(formatInterval(30)).toBe('30分')
    expect(formatInterval(90)).toBe('90分')
    expect(formatInterval(120)).toBe('2時間')
    expect(formatInterval(1440)).toBe('1日')
  })
})

describe('niceSpeedTicks', () => {
  it('0から最大値以上までをきりのよい間隔で刻む', () => {
    const mb = 1024 * 1024
    expect(niceSpeedTicks(5 * mb)).toEqual([0, 2 * mb, 4 * mb, 6 * mb])
  })

  it('止まっている間は0〜4KB/sを1KB刻みにする', () => {
    expect(niceSpeedTicks(0)).toEqual([0, 1024, 2048, 3072, 4096])
  })
})

const proxy = (overrides: Partial<ProxyUsage> = {}): ProxyUsage => ({
  label: 'http://1.2.3.4:80',
  requestsTotal: 0,
  requestsLastMinute: 0,
  bytesTotal: 0,
  bytesLastMinute: 0,
  rateLimited: 0,
  errors: 0,
  lastUsed: null,
  benchedSecs: null,
  ...overrides,
})

describe('proxyState', () => {
  it('prefers benched, then recent use, then any past use', () => {
    expect(proxyState(proxy({ benchedSecs: 30, requestsLastMinute: 5 }))).toBe('benched')
    expect(proxyState(proxy({ requestsLastMinute: 1, lastUsed: 10 }))).toBe('active')
    expect(proxyState(proxy({ bytesLastMinute: 1024, lastUsed: 10 }))).toBe('active')
    expect(proxyState(proxy({ lastUsed: 10 }))).toBe('idle')
    expect(proxyState(proxy())).toBe('unused')
  })
})

describe('summarizeProxyUsage', () => {
  it('says when no proxy is configured', () => {
    expect(summarizeProxyUsage([proxy({ label: null, requestsLastMinute: 3 })])).toContain('プロキシは使っていません')
  })

  it('says how many proxies were used in the last minute, benched ones and direct traffic', () => {
    const text = summarizeProxyUsage([
      proxy({ requestsLastMinute: 4, bytesLastMinute: 2 * 1024 * 1024 }),
      proxy({ label: 'http://5.6.7.8:80', requestsLastMinute: 2, bytesLastMinute: 1024 * 1024 }),
      proxy({ label: 'http://9.9.9.9:80', benchedSecs: 20 }),
      proxy({ label: null, requestsLastMinute: 1, bytesLastMinute: 2048 }),
    ])
    expect(text).toContain('直近1分で3件中2件のプロキシを使い、3.0 MBを受信しました(リクエスト6件)')
    expect(text).toContain('1件は失敗が続いたため休止中')
    expect(text).toContain('プロキシを通さない通信が2.0 KB(リクエスト1件)')
  })

  it('counts a proxy that is only receiving a large file as used', () => {
    expect(summarizeProxyUsage([proxy({ bytesLastMinute: 50 * 1024 * 1024 })])).toContain(
      '直近1分で1件中1件のプロキシを使い、50 MBを受信しました(リクエスト0件)',
    )
  })

  it('says when the proxies are configured but idle', () => {
    expect(summarizeProxyUsage([proxy(), proxy({ label: 'http://5.6.7.8:80' })])).toContain(
      '2件のプロキシを設定しています(直近1分の通信はありません)',
    )
  })
})

describe('sortProxyUsage', () => {
  it('puts the busiest proxies first and keeps the original order on ties', () => {
    const a = proxy({ label: 'a', requestsTotal: 1 })
    const b = proxy({ label: 'b', requestsLastMinute: 3 })
    const c = proxy({ label: 'c', requestsTotal: 5 })
    const d = proxy({ label: 'd', requestsTotal: 1 })
    const e = proxy({ label: 'e', bytesLastMinute: 1024 })
    expect(sortProxyUsage([a, b, c, d, e]).map((p) => p.label)).toEqual(['e', 'b', 'c', 'a', 'd'])
  })
})

describe('runnableTaskIds / stoppableTaskIds', () => {
  const tasks = [task({ id: 'idle' }), task({ id: 'busy', running: true }), task({ id: 'queued' })]
  const running = new Map([['queued', true]])

  it('実行中・空き待ちのタスクは実行対象から除き、停止対象にする', () => {
    expect(runnableTaskIds(tasks, running)).toEqual(['idle'])
    expect(stoppableTaskIds(tasks, running)).toEqual(['busy', 'queued'])
  })

  it('無効なタスクは実行対象からも自動実行の予定からも除く', () => {
    const disabled = task({ id: 'disabled', enabled: false, autoRun: true })
    expect(runnableTaskIds([disabled], new Map())).toEqual([])
    expect(upcomingAutoRuns([disabled], new Map(), 0)).toEqual([])
  })
})
