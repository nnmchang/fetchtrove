import { describe, expect, it } from 'vitest'
import { clampPage, goToPage, isPairStart, isSpread, stepPage, type SpreadConfig } from './viewerSpread'

const noWide = () => false
const allWide = () => true

function config(overrides: Partial<SpreadConfig> = {}): SpreadConfig {
  return {
    pageCount: 10,
    spreadMode: 'auto',
    coverAlone: false,
    rtl: true,
    isWide: noWide,
    ...overrides,
  }
}

describe('isPairStart', () => {
  it('treats odd pages as pair starts when the cover is not shown alone', () => {
    expect(isPairStart(1, false)).toBe(true)
    expect(isPairStart(2, false)).toBe(false)
    expect(isPairStart(3, false)).toBe(true)
  })

  it('excludes the cover and starts pairs on even pages when the cover is shown alone', () => {
    expect(isPairStart(1, true)).toBe(false)
    expect(isPairStart(2, true)).toBe(true)
    expect(isPairStart(3, true)).toBe(false)
    expect(isPairStart(4, true)).toBe(true)
  })
})

describe('isSpread', () => {
  it('is always false in single-page mode', () => {
    expect(isSpread(1, config({ spreadMode: 'single' }))).toBe(false)
  })

  it('is false for the last page (nothing to pair it with)', () => {
    expect(isSpread(10, config({ pageCount: 10 }))).toBe(false)
  })

  it('is false for a page that is not a pair start', () => {
    expect(isSpread(2, config({ coverAlone: false }))).toBe(false)
  })

  it('forces pairing in spread mode even across wide pages', () => {
    expect(isSpread(1, config({ spreadMode: 'spread', isWide: allWide }))).toBe(true)
  })

  it('in auto mode, avoids pairing when either page of the pair is wide', () => {
    expect(isSpread(1, config({ spreadMode: 'auto', isWide: noWide }))).toBe(true)
    expect(isSpread(1, config({ spreadMode: 'auto', isWide: (i) => i === 0 }))).toBe(false)
    expect(isSpread(1, config({ spreadMode: 'auto', isWide: (i) => i === 1 }))).toBe(false)
  })

  it('respects coverAlone when deciding pair starts', () => {
    // page 1 alone is the cover, not a pair start when coverAlone is set.
    expect(isSpread(1, config({ coverAlone: true }))).toBe(false)
    expect(isSpread(2, config({ coverAlone: true }))).toBe(true)
  })
})

describe('clampPage', () => {
  it('clamps to [1, pageCount]', () => {
    expect(clampPage(0, 10)).toBe(1)
    expect(clampPage(-5, 10)).toBe(1)
    expect(clampPage(11, 10)).toBe(10)
    expect(clampPage(5, 10)).toBe(5)
  })

  it('never goes below page 1 even when pageCount is 0 (not yet loaded)', () => {
    expect(clampPage(0, 0)).toBe(1)
  })
})

describe('goToPage', () => {
  it('jumps straight to a pair-start page', () => {
    expect(goToPage(3, config())).toBe(3)
  })

  it('snaps back to the pair start when targeting the second half of a spread', () => {
    // pages 1-2 form a spread (both non-wide, auto mode); jumping to page 2
    // should land on page 1 instead.
    expect(goToPage(2, config())).toBe(1)
  })

  it('does not snap back when the previous page is not actually shown as a spread', () => {
    // page 1 is wide, so 1-2 is not a spread; jumping to page 2 should stay on 2.
    expect(goToPage(2, config({ isWide: (i) => i === 0 }))).toBe(2)
  })

  it('clamps out-of-range targets', () => {
    expect(goToPage(999, config({ pageCount: 10 }))).toBe(9)
    expect(goToPage(-1, config({ pageCount: 10 }))).toBe(1)
  })
})

describe('stepPage', () => {
  it('steps by 2 pages when currently on a spread, otherwise by 1', () => {
    // pages 1-2 form a spread (auto mode, neither page wide), so stepping
    // forward from page 1 lands on the next pair start (page 3), not page 2.
    expect(stepPage(1, 1, config({ rtl: false }))).toBe(3)
  })

  it('steps by 1 page when not currently on a spread', () => {
    expect(stepPage(1, 1, config({ spreadMode: 'single', rtl: false }))).toBe(2)
  })

  it('flips the step direction when rtl is true', () => {
    const cfg = config({ rtl: true, spreadMode: 'single' })
    // rtl flips dir: dir=1 (forward/next) becomes -1 (moves to a lower page number).
    expect(stepPage(5, 1, cfg)).toBe(4)
    expect(stepPage(5, -1, cfg)).toBe(6)
  })

  it('does not step past the last or first page', () => {
    const cfg = config({ pageCount: 10, spreadMode: 'single', rtl: false })
    expect(stepPage(10, 1, cfg)).toBe(10)
    expect(stepPage(1, -1, cfg)).toBe(1)
  })
})
