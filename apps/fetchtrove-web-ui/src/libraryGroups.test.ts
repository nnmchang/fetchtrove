import { describe, expect, it } from 'vitest'
import { groupDetail, groupLabel, sortGroups } from './libraryGroups'
import type { LibraryGroup } from './types'

const group = (key: string, author: string | null, count: number, latestAt: number): LibraryGroup => ({
  key,
  author,
  count,
  thumbnailUrl: null,
  iconUrl: null,
  creatorUrl: null,
  latestAt,
})

describe('groupLabel / groupDetail', () => {
  it('作者名を表示し、クリエイター別ならページのパスを補足に出す', () => {
    const g = group('/alpha/user/1', '作者A', 2, 0)
    expect(groupLabel(g, 'creator')).toBe('作者A')
    expect(groupDetail(g, 'creator')).toBe('alpha/user/1')
    expect(groupDetail(group('作者A', '作者A', 1, 0), 'author')).toBeNull()
  })

  it('キーが空のフォルダは「不明」として表示する', () => {
    expect(groupLabel(group('', null, 1, 0), 'creator')).toBe('クリエイター不明')
    expect(groupLabel(group('', null, 1, 0), 'author')).toBe('作者不明')
    expect(groupDetail(group('', null, 1, 0), 'creator')).toBeNull()
  })

  it('作者名が分からなければキーを表示する', () => {
    expect(groupLabel(group('/alpha/user/1', null, 1, 0), 'creator')).toBe('/alpha/user/1')
  })
})

describe('sortGroups', () => {
  const groups = [
    group('', null, 9, 50),
    group('/beta/user/9', 'かきく', 1, 30),
    group('/alpha/user/1', 'あいう', 2, 10),
    group('/alpha/user/2', 'あいう', 5, 20),
  ]

  it('名前順では「その他」を末尾に置き、同じ名前はキーの順', () => {
    expect(sortGroups(groups, 'name').map((g) => g.key)).toEqual([
      '/alpha/user/1',
      '/alpha/user/2',
      '/beta/user/9',
      '',
    ])
  })

  it('作品数・新しさでは多い順・新しい順', () => {
    expect(sortGroups(groups, 'count').map((g) => g.count)).toEqual([9, 5, 2, 1])
    expect(sortGroups(groups, 'latest').map((g) => g.latestAt)).toEqual([50, 30, 20, 10])
  })

  it('元の配列は並べ替えない', () => {
    sortGroups(groups, 'count')
    expect(groups[0].key).toBe('')
  })
})
