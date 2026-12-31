import { describe, expect, it } from 'vitest'
import { filterSavedSearches, savedSearchUrlState } from './savedSearches'
import type { SearchFavorite } from './types'

const fav = (overrides: Partial<SearchFavorite>): SearchFavorite => ({
  id: 'id',
  name: 'name',
  dir: 'output',
  titleQuery: '',
  tagFilters: [],
  sortKey: 'title',
  sortOrder: 'asc',
  createdAt: 0,
  ...overrides,
})

describe('filterSavedSearches', () => {
  const items = [
    fav({ id: 'a', name: 'いぬ', titleQuery: 'tag:動物', createdAt: 1 }),
    fav({ id: 'b', name: 'Cats', titleQuery: 'author:foo', createdAt: 3 }),
    fav({ id: 'c', name: 'あひる', titleQuery: '', tagFilters: ['鳥'], createdAt: 2 }),
  ]

  it('名前・検索語(以前のタグ欄を含む)で絞り込む', () => {
    expect(filterSavedSearches(items, 'cat', 'newest').map((f) => f.id)).toEqual(['b'])
    expect(filterSavedSearches(items, 'FOO', 'newest').map((f) => f.id)).toEqual(['b'])
    expect(filterSavedSearches(items, '鳥', 'newest').map((f) => f.id)).toEqual(['c'])
  })

  it('同じ秒に保存したものは、新しい順では後に保存したものを先にする', () => {
    const same = [fav({ id: 'x', createdAt: 5 }), fav({ id: 'y', createdAt: 5 })]
    expect(filterSavedSearches(same, '', 'newest').map((f) => f.id)).toEqual(['y', 'x'])
    expect(filterSavedSearches(same, '', 'oldest').map((f) => f.id)).toEqual(['x', 'y'])
  })

  it('指定の順に並べ、元の配列は変えない', () => {
    expect(filterSavedSearches(items, '', 'newest').map((f) => f.id)).toEqual(['b', 'c', 'a'])
    expect(filterSavedSearches(items, '  ', 'oldest').map((f) => f.id)).toEqual(['a', 'c', 'b'])
    expect(filterSavedSearches(items, '', 'name').map((f) => f.id)).toEqual(['b', 'c', 'a'])
    expect(items.map((f) => f.id)).toEqual(['a', 'b', 'c'])
  })
})

describe('savedSearchUrlState', () => {
  it('保存していない絞り込みは既定値にする', () => {
    const state = savedSearchUrlState(
      fav({ dir: 'other', titleQuery: 'x', tagFilters: ['t'], sortKey: 'rating', sortOrder: 'desc' }),
    )
    expect(state).toMatchObject({
      dir: 'other',
      query: 'x tag:t',
      sortKey: 'rating',
      sortOrder: 'desc',
      sourceHost: null,
    })
  })
})
