import { describe, expect, it } from 'vitest'
import { computeSpeedBps, type RunningTaskState } from './taskManager'

function running(overrides: Partial<RunningTaskState> = {}): RunningTaskState {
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

describe('computeSpeedBps', () => {
  it('returns null when no baseline sample has been established yet', () => {
    expect(
      computeSpeedBps(running({ speedBaselineAt: null, speedBaselineBytesTotal: null, bytesTotal: 1000 })),
    ).toBeNull()
  })

  it('returns null before at least 1 second has elapsed since the baseline', () => {
    expect(
      computeSpeedBps(running({ speedBaselineAt: Date.now(), speedBaselineBytesTotal: 0, bytesTotal: 1000 })),
    ).toBeNull()
  })

  it('returns null when no bytes have been downloaded since the baseline', () => {
    expect(
      computeSpeedBps(running({ speedBaselineAt: Date.now() - 5000, speedBaselineBytesTotal: 1000, bytesTotal: 1000 })),
    ).toBeNull()
  })

  it('computes bytes/sec from the delta since the baseline once at least 1 second has elapsed', () => {
    const bps = computeSpeedBps(
      running({ speedBaselineAt: Date.now() - 10_000, speedBaselineBytesTotal: 0, bytesTotal: 50_000 }),
    )
    expect(bps).not.toBeNull()
    // Allow slack for the small amount of real time that passes during the test itself.
    expect(bps!).toBeGreaterThan(4000)
    expect(bps!).toBeLessThan(5500)
  })

  it('ignores bytes accumulated before the baseline (speed spike regression)', () => {
    // ページを(再)開いた直後、サーバーから返る bytesTotal は実処理開始時点からの
    // 累積(=画面を閉じていた間の分も含む)。基準サンプルをその値自身で確立した
    // 直後は、差分が0になるため速度は出ない(異常な速度スパイクにならない)。
    const bps = computeSpeedBps(
      running({ speedBaselineAt: Date.now() - 2000, speedBaselineBytesTotal: 500_000_000, bytesTotal: 500_000_000 }),
    )
    expect(bps).toBeNull()
  })
})
