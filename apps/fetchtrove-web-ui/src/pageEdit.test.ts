import { describe, expect, it } from 'vitest'
import { dropAt, isEdited, movePages, pagesBetween, removePages } from './pageEdit'

const order = ['a', 'b', 'c', 'd', 'e']

describe('movePages', () => {
  it('選択したページを、並びを保ったまま端へまとめて動かす', () => {
    expect(movePages(order, new Set(['b', 'd']), 'first')).toEqual(['b', 'd', 'a', 'c', 'e'])
    expect(movePages(order, new Set(['b', 'd']), 'last')).toEqual(['a', 'c', 'e', 'b', 'd'])
  })

  it('選択したページを、それぞれ1つずつ動かす', () => {
    expect(movePages(order, new Set(['b', 'd']), 'prev')).toEqual(['b', 'a', 'd', 'c', 'e'])
    expect(movePages(order, new Set(['b', 'd']), 'next')).toEqual(['a', 'c', 'b', 'e', 'd'])
    expect(movePages(order, new Set(['b', 'c']), 'next')).toEqual(['a', 'd', 'b', 'c', 'e'])
  })

  it('端のページは止まり、続く選択中のページも追い越さない', () => {
    expect(movePages(order, new Set(['a', 'c']), 'prev')).toEqual(['a', 'c', 'b', 'd', 'e'])
    expect(movePages(order, new Set(['a', 'b']), 'prev')).toEqual(order)
    expect(movePages(order, new Set(['d', 'e']), 'next')).toEqual(order)
  })
})

describe('dropAt', () => {
  it('つかんだページを、指したマスへ入れる', () => {
    expect(dropAt(order, new Set(['b']), 'b', 3)).toEqual(['a', 'c', 'd', 'b', 'e'])
    expect(dropAt(order, new Set(['d']), 'd', 0)).toEqual(['d', 'a', 'b', 'c', 'e'])
    expect(dropAt(order, new Set(['a']), 'a', 4)).toEqual(['b', 'c', 'd', 'e', 'a'])
  })

  it('選択したページはまとめて動き、つかんだページが指したマスに入る', () => {
    expect(dropAt(order, new Set(['a', 'd']), 'a', 1)).toEqual(['b', 'a', 'd', 'c', 'e'])
    expect(dropAt(order, new Set(['a', 'd']), 'd', 2)).toEqual(['b', 'a', 'd', 'c', 'e'])
  })

  it('端からはみ出す分は、端で止める', () => {
    expect(dropAt(order, new Set(['a', 'd']), 'd', 0)).toEqual(['a', 'd', 'b', 'c', 'e'])
    expect(dropAt(order, new Set(['a', 'd']), 'a', 4)).toEqual(['b', 'c', 'e', 'a', 'd'])
  })

  it('つかんだマスに戻したら、元の並びにする', () => {
    expect(dropAt(order, new Set(['a', 'd']), 'd', 3)).toEqual(order)
  })
})

it('removePages は、選択したページを除く', () => {
  expect(removePages(order, new Set(['a', 'e']))).toEqual(['b', 'c', 'd'])
})

it('isEdited は、並びか枚数が変わったかを返す', () => {
  expect(isEdited(order, [...order])).toBe(false)
  expect(isEdited(order, ['b', 'a', 'c', 'd', 'e'])).toBe(true)
  expect(isEdited(order, ['a', 'b', 'c', 'd'])).toBe(true)
})

it('pagesBetween は、向きによらず今の並びでの範囲を返す', () => {
  expect(pagesBetween(['c', 'a', 'b', 'd'], 'b', 'c')).toEqual(['c', 'a', 'b'])
  expect(pagesBetween(order, 'x', 'c')).toEqual(['c'])
})
