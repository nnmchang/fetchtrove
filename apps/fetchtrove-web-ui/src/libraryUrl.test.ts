import { describe, expect, it } from 'vitest'
import {
  DEFAULT_LIBRARY_URL_STATE,
  differsOnlyInTextQuery,
  libraryHref,
  parseLibrarySearch,
  toLibrarySearch,
  type LibraryUrlState,
} from './libraryUrl'

const state = (patch: Partial<LibraryUrlState>): LibraryUrlState => ({ ...DEFAULT_LIBRARY_URL_STATE, ...patch })

describe('toLibrarySearch / parseLibrarySearch', () => {
  it('既定値だけなら空のクエリになる', () => {
    expect(toLibrarySearch(DEFAULT_LIBRARY_URL_STATE)).toBe('')
    expect(libraryHref(DEFAULT_LIBRARY_URL_STATE)).toBe('/library')
    expect(parseLibrarySearch('')).toEqual(DEFAULT_LIBRARY_URL_STATE)
  })

  it('指定した項目を往復できる', () => {
    const s = state({
      dir: 'other',
      query: 'さくら 1 tag:"tag A"',
      sourceHost: 'creators.example',
      groupKey: '/alpha/user/1',
      sortKey: 'publishedAt',
      sortOrder: 'desc',
      groupSort: 'latest',
    })
    expect(parseLibrarySearch(toLibrarySearch(s))).toEqual(s)
    expect(parseLibrarySearch(`?${toLibrarySearch(s)}`)).toEqual(s)
  })

  it('「その他」のフォルダ(空文字のキー)も開いているフォルダとして残る', () => {
    const s = state({ sourceHost: 'creators.example', groupKey: '' })
    expect(toLibrarySearch(s)).toBe('source=creators.example&group=')
    expect(parseLibrarySearch(toLibrarySearch(s))).toEqual(s)
  })

  it('取得元が無ければフォルダ関連の項目は使わない', () => {
    expect(toLibrarySearch(state({ groupKey: 'x', groupSort: 'count' }))).toBe('')
    const parsed = parseLibrarySearch('group=x&gq=y')
    expect(parsed.groupKey).toBeNull()
    expect(parsed.query).toBe('')
  })

  it('フォルダを往復でき、作者で開いた状態も残る', () => {
    const s = state({ folder: '同人誌 & 自炊', byAuthor: true, groupKey: '作者', groupSort: 'count' })
    expect(parseLibrarySearch(toLibrarySearch(s))).toEqual(s)
    expect(toLibrarySearch(state({ folder: '自炊' }))).toBe(`folder=${encodeURIComponent('自炊')}`)
  })

  it('作者でまとめるかどうかは、フォルダを開いているときだけURLに入る', () => {
    const s = state({ folder: 'F', byAuthor: true })
    expect(toLibrarySearch(s)).toBe('folder=F&by=author')
    expect(parseLibrarySearch('folder=F&by=author')).toEqual(s)
    expect(parseLibrarySearch('folder=F')).toEqual(state({ folder: 'F' }))
    expect(toLibrarySearch(state({ byAuthor: true, sourceHost: 's' }))).toBe('source=s')
    expect(parseLibrarySearch('source=s&by=author')).toEqual(state({ sourceHost: 's' }))
  })

  it('フォルダと取得元の両方があれば、フォルダを使う', () => {
    expect(parseLibrarySearch('source=s&folder=F&group=x')).toEqual(state({ folder: 'F', byAuthor: true, groupKey: 'x' }))
    expect(toLibrarySearch(state({ sourceHost: 's', folder: 'F' }))).toBe('folder=F')
  })

  it('不正な値は既定値として扱う', () => {
    const parsed = parseLibrarySearch('progress=x&kind=y&sort=z&order=up&gsort=w')
    expect(parsed).toEqual(state({}))
  })

  it('以前の種別の選択欄は検索語の is: に書き換え、読書状況の選択欄は無視する', () => {
    expect(parseLibrarySearch('kind=video').query).toBe('is:video')
    expect(parseLibrarySearch('q=Alpha&kind=manga&progress=done')).toEqual(state({ query: 'Alpha is:manga' }))
  })

  it('以前の別欄のタグ検索・フォルダの絞り込みは検索語に書き足す(空・重複のタグは除く)', () => {
    expect(parseLibrarySearch('q=x&tag=a&tag=%20&tag=a&tag=b%20c').query).toBe('x tag:a tag:"b c"')
    expect(parseLibrarySearch('source=s&gq=han').query).toBe('author:han')
  })
})

describe('differsOnlyInTextQuery', () => {
  it('検索語だけの違いならtrue', () => {
    expect(differsOnlyInTextQuery('q=a&sort=author', 'sort=author&q=ab')).toBe(true)
  })

  it('他の項目が変わっていればfalse', () => {
    expect(differsOnlyInTextQuery('q=a', 'q=a&tag=b')).toBe(false)
    expect(differsOnlyInTextQuery('source=s&group=1', 'source=s')).toBe(false)
  })
})
