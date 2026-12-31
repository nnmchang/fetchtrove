import { describe, expect, it } from 'vitest'
import { formatSpeed, hasFailures, isBusy, isQueued, matchesTaskQuery } from './taskUtils'
import type { RunningTaskState } from './taskManager'
import type { ScrapeTask } from './types'

describe('formatSpeed', () => {
  it('formats bytes/sec without a decimal', () => {
    expect(formatSpeed(500)).toBe('500 B/s')
  })

  it('switches units at each 1024 boundary', () => {
    // Below 10 units, one decimal place is shown (see the next test) unless it's B/s.
    expect(formatSpeed(1024)).toBe('1.0 KB/s')
    expect(formatSpeed(1024 * 1024)).toBe('1.0 MB/s')
    expect(formatSpeed(1024 * 1024 * 1024)).toBe('1.0 GB/s')
  })

  it('shows one decimal place under 10 units, none at or above 10', () => {
    expect(formatSpeed(1024 * 5.4)).toBe('5.4 KB/s')
    expect(formatSpeed(1024 * 12.7)).toBe('13 KB/s')
  })

  it('caps at GB/s and does not overflow to a further unit', () => {
    expect(formatSpeed(1024 * 1024 * 1024 * 2048)).toBe('2048 GB/s')
  })
})

function task(overrides: Partial<ScrapeTask> = {}): ScrapeTask {
  return {
    id: 't1',
    name: 'test',
    url: 'https://example.com',
    outputDir: 'output',
    force: false,
    enabled: true,
    autoRun: false,
    skipKnownListing: false,
    usePageCache: false,
    downloadExternalLinks: false,
    intervalMinutes: 60,
    createdAt: 0,
    lastRunAt: null,
    lastResult: null,
    lastSucceeded: null,
    lastFailed: null,
    lastSkipped: null,
    lastFailedItems: [],
    lastUnavailable: null,
    lastUnavailableItems: [],
    running: false,
    ...overrides,
  }
}

describe('hasFailures', () => {
  it('is false for null or zero', () => {
    expect(hasFailures(null)).toBe(false)
    expect(hasFailures(0)).toBe(false)
  })

  it('is true for any positive count', () => {
    expect(hasFailures(1)).toBe(true)
    expect(hasFailures(5)).toBe(true)
  })
})

describe('isBusy', () => {
  it('is true when the server-side task record says running, even without local state', () => {
    expect(isBusy(task({ running: true }), null)).toBe(true)
  })

  it('is true when local running state is active, even if the task record is not marked running', () => {
    const running: RunningTaskState = {
      status: '',
      log: [],
      active: true,
      queued: false,
      searchProgress: null,
      itemProgress: null,
      pageProgress: null,
      bytesTotal: 0,
      bytesTotalAt: Date.now(),
      speedBaselineBytesTotal: null,
      speedBaselineAt: null,
    }
    expect(isBusy(task({ running: false }), running)).toBe(true)
  })

  it('is false when neither source says running', () => {
    expect(isBusy(task({ running: false }), null)).toBe(false)
  })
})

function runningState(overrides: Partial<RunningTaskState> = {}): RunningTaskState {
  return {
    status: '',
    log: [],
    active: true,
    queued: false,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
    ...overrides,
  }
}

describe('isQueued', () => {
  it('is false when there is no local running state', () => {
    expect(isQueued(null)).toBe(false)
  })

  it('is false once the run is no longer active, even if queued was never cleared', () => {
    expect(isQueued(runningState({ active: false, queued: true }))).toBe(false)
  })

  it('is true only while active and still queued', () => {
    expect(isQueued(runningState({ active: true, queued: true }))).toBe(true)
    expect(isQueued(runningState({ active: true, queued: false }))).toBe(false)
  })
})

describe('matchesTaskQuery', () => {
  const t = task({ name: 'ふしぎな作品集', url: 'https://Example.com/gallery/123', outputDir: '/data/comics' })

  it('空の検索語なら常に一致する', () => {
    expect(matchesTaskQuery(t, '')).toBe(true)
    expect(matchesTaskQuery(t, '   ')).toBe(true)
  })

  it('タスク名・URL・出力先のどれかに含まれれば一致する(大文字小文字は区別しない)', () => {
    expect(matchesTaskQuery(t, '作品')).toBe(true)
    expect(matchesTaskQuery(t, 'example.COM')).toBe(true)
    expect(matchesTaskQuery(t, '/data/')).toBe(true)
    expect(matchesTaskQuery(t, 'nothing')).toBe(false)
  })

  it('空白(全角を含む)で区切った語はすべて含まれる場合だけ一致する', () => {
    expect(matchesTaskQuery(t, 'ふしぎ\u3000gallery')).toBe(true)
    expect(matchesTaskQuery(t, 'ふしぎ nothing')).toBe(false)
  })

  it('全角英数で入力しても一致する', () => {
    expect(matchesTaskQuery(t, '\uff45\uff58\uff41\uff4d\uff50\uff4c\uff45　１２３')).toBe(true)
  })
})
