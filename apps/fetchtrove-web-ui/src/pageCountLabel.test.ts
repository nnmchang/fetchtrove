import { describe, expect, it } from 'vitest'
import { pageCountLabel } from './pageCountLabel'

describe('pageCountLabel', () => {
  it('ページ数を出す', () => {
    expect(pageCountLabel(12)).toBe('12ページ')
  })

  it('画像の無い作品は0ページではなく「画像なし」と出す', () => {
    expect(pageCountLabel(0)).toBe('画像なし')
  })
})
