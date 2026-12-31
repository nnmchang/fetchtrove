import { describe, expect, it } from 'vitest'
import { columnsForWidth, getCardLayout, layoutForColumns, shrinkToFit } from './cardLayout'

describe('columnsForWidth', () => {
  it('fits as many slots as the container width allows', () => {
    // slotWidth 126 (110 card + 16 gap): (1000+16)/126 = 8.06 -> 8 columns.
    expect(columnsForWidth(1000, 126)).toBe(8)
  })

  it('never returns fewer than 1 column, even for a very narrow container', () => {
    expect(columnsForWidth(10, 126)).toBe(1)
    expect(columnsForWidth(0, 126)).toBe(1)
  })

  it('fits exactly N columns when the width is an exact multiple', () => {
    // N columns need N*cardWidth + (N-1)*gap = N*slotWidth - gap.
    const slotWidth = 126
    const exactWidthFor5 = 5 * slotWidth - 16
    expect(columnsForWidth(exactWidthFor5, slotWidth)).toBe(5)
  })
})

describe('shrinkToFit', () => {
  const base = { slotWidth: 126, cardWidth: 110, thumbnailHeight: 140, rowHeight: 268, centerRows: false }

  it('returns the base layout unchanged (aside from centerRows) when it already fits', () => {
    const result = shrinkToFit(base, 3, 2000, true)
    expect(result.cardWidth).toBe(base.cardWidth)
    expect(result.thumbnailHeight).toBe(base.thumbnailHeight)
    expect(result.centerRows).toBe(true)
  })

  it('shrinks the card width to fit the requested column count, preserving aspect ratio', () => {
    // 3 columns in 300px: available = 300 - 16*2 = 268, cardWidth = floor(268/3) = 89.
    const result = shrinkToFit(base, 3, 300, true)
    expect(result.cardWidth).toBe(89)
    const scale = 89 / base.cardWidth
    expect(result.thumbnailHeight).toBe(Math.round(base.thumbnailHeight * scale))
    expect(result.slotWidth).toBe(result.cardWidth + 16)
  })

  it('never enlarges the card beyond the base size', () => {
    const result = shrinkToFit(base, 1, 10000, false)
    expect(result.cardWidth).toBe(base.cardWidth)
  })
})

describe('getCardLayout', () => {
  it('returns the base layout when no container width is given', () => {
    const layout = getCardLayout('medium')
    expect(layout.centerRows).toBe(false)
  })

  it('shrinks to guarantee the minimum column count on narrow containers', () => {
    // "large" cards (slotWidth 221) at 400px would naturally fit 1 column,
    // well under MIN_COLUMNS (3), so it should shrink and center.
    const layout = getCardLayout('large', 400)
    expect(layout.centerRows).toBe(true)
    expect(layout.cardWidth).toBeLessThan(205)
  })

  it('keeps the base layout when the container is wide enough for the minimum columns', () => {
    const layout = getCardLayout('small', 2000)
    expect(layout.centerRows).toBe(false)
    expect(layout.cardWidth).toBe(110)
  })
})

describe('layoutForColumns', () => {
  it('fixes the column count and shrinks cards to fit exactly', () => {
    const layout = layoutForColumns('medium', 4, 500, false)
    // available = 500 - 16*3 = 452, cardWidth = floor(452/4) = 113
    expect(layout.cardWidth).toBe(113)
    expect(layout.centerRows).toBe(false)
  })
})
