import { describe, expect, it } from 'vitest'
import { compareTitles, currentSeries, numberFromTop, seriesHref } from './series'

const work = (series: string | null) => ({ series })

describe('compareTitles', () => {
  it('題名の数字を、数の順に並べる', () => {
    const titles = ['連載 10', '連載 2', '連載 1'].map((title) => ({ title }))
    expect(titles.sort(compareTitles).map((w) => w.title)).toEqual(['連載 1', '連載 2', '連載 10'])
  })
})

describe('currentSeries', () => {
  it('設定済みのシリーズが1つなら、それを初期値にする', () => {
    expect(currentSeries([work(null), work('A'), work('A')])).toEqual({ initial: 'A', names: ['A'] })
  })
  it('複数のシリーズが混ざっていれば、どれも選ばない', () => {
    expect(currentSeries([work('A'), work('B')])).toEqual({ initial: '', names: ['A', 'B'] })
  })
  it('設定が無ければ空にする', () => {
    expect(currentSeries([work(null)])).toEqual({ initial: '', names: [] })
  })
})

describe('numberFromTop', () => {
  it('読めなかった作品を飛ばして番号を振る', () => {
    const works = [
      { path: 'a', error: null },
      { path: 'b', error: '読めません' },
      { path: 'c', error: null },
    ]
    expect(numberFromTop(works)).toEqual({ a: '1', c: '2' })
  })
})

describe('seriesHref', () => {
  it('既定のフォルダは省き、名前はそのまま戻せる', () => {
    expect(seriesHref('output')).toBe('/library/series')
    const url = new URL(seriesHref('/a b', 'A&B #1'), 'http://x')
    expect(url.searchParams.get('dir')).toBe('/a b')
    expect(url.searchParams.get('name')).toBe('A&B #1')
  })
})
