// @vitest-environment jsdom
import { act, createElement, useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeAll, beforeEach, describe, expect, it, vi } from 'vitest'
import * as api from './api'
import {
  applyLibraryUrlState,
  closeGroup,
  folderHref,
  invalidateEntries,
  loadMore,
  openGroup,
  removeEntries,
  rescan,
  scanIfNeeded,
  setFolderFilter,
  setGroupByAuthor,
  setQuery,
  setSortKey,
  setSortOrder,
  setSourceGroupFilter,
  sourceGroupHref,
  useLibraryState,
  type LibraryState,
} from './libraryManager'
import { parseLibrarySearch } from './libraryUrl'
import type { LibraryGroup, LibraryGroupsResult, LibraryListResult, WorkEntry } from './types'

vi.mock('./api', () => ({
  listLibrary: vi.fn(),
  listLibraryGroups: vi.fn(),
  listLibraryFacets: vi.fn(() => new Promise(() => {})),
}))

const listLibrary = vi.mocked(api.listLibrary)
const listLibraryGroups = vi.mocked(api.listLibraryGroups)
const page = (names: string[], total: number) =>
  ({ items: names.map((path) => ({ path }) as WorkEntry), total }) as LibraryListResult

let state: LibraryState
const shown = () => ({ paths: state.entries.map((e) => e.path), total: state.total, hasMore: state.hasMore })

/** `names`を読み込み済みにする(条件に合うのは全部で`total`件)。 */
async function load(names: string[], total: number) {
  listLibrary.mockResolvedValueOnce(page(names, total))
  await act(async () => rescan('/lib'))
}

beforeAll(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const Probe = () => {
    const current = useLibraryState()
    useEffect(() => {
      state = current
    }, [current])
    return null
  }
  act(() => createRoot(document.createElement('div')).render(createElement(Probe)))
})

beforeEach(() => {
  listLibrary.mockReset()
  listLibraryGroups.mockReset()
})

/** 実際の`fetch`と同じく、中止されたら失敗する、終わらない応答。 */
const pendingList: typeof api.listLibrary = (_params, signal) =>
  new Promise((_resolve, reject) => {
    signal?.addEventListener('abort', () => reject(new Error('中止しました')))
  })

describe('loadMore', () => {
  it('続きの読み込み中に条件を変えても、その後また続きを読み込める', async () => {
    await load(['a', 'b'], 4)
    listLibrary.mockImplementationOnce(pendingList)
    act(() => loadMore())
    expect(state.loadingMore).toBe(true)

    listLibrary.mockResolvedValueOnce(page(['d', 'c'], 4))
    await act(async () => setSortOrder('desc'))
    expect(state).toMatchObject({ loading: false, loadingMore: false })

    listLibrary.mockResolvedValueOnce(page(['b', 'a'], 4))
    await act(async () => loadMore())
    expect(shown()).toEqual({ paths: ['d', 'c', 'b', 'a'], total: 4, hasMore: false })
  })

  it('一覧の読み込み中は、読み込みを中止せず何もしない', async () => {
    await load(['a'], 2)
    listLibrary.mockImplementationOnce(pendingList)
    act(() => setSortOrder('asc'))
    act(() => loadMore())
    expect(listLibrary).toHaveBeenCalledTimes(2)
    expect(listLibrary.mock.lastCall?.[1]?.aborted).toBe(false)
    expect(state).toMatchObject({ loading: true, loadingMore: false })
  })
})

describe('removeEntries', () => {
  it('一覧を取り直さずに取り除き、一覧にあった分だけtotalを減らす', async () => {
    await load(['a', 'b', 'c'], 5)
    act(() => removeEntries(['a', 'c', '一覧に無い']))
    expect(shown()).toEqual({ paths: ['b'], total: 3, hasMore: true })
    expect(listLibrary).toHaveBeenCalledTimes(1)
  })

  it('読み込み済みの作品がすべて無くなったら、続きを読み込む', async () => {
    await load(['a', 'b'], 3)
    listLibrary.mockResolvedValueOnce(page(['c'], 1))
    await act(async () => removeEntries(['a', 'b']))
    expect(listLibrary.mock.lastCall?.[0].offset).toBe(0)
    expect(shown()).toEqual({ paths: ['c'], total: 1, hasMore: false })
  })

  it('続きを読み込んでいる途中なら、取り除いた後の位置から読み込み直す', async () => {
    await load(['a', 'b'], 3)
    listLibrary.mockImplementationOnce(pendingList)
    act(() => loadMore())
    listLibrary.mockResolvedValueOnce(page(['c'], 2))
    await act(async () => removeEntries(['a']))
    expect(listLibrary.mock.calls[1][1]?.aborted).toBe(true)
    expect(listLibrary.mock.lastCall?.[0].offset).toBe(1)
    expect(shown()).toEqual({ paths: ['b', 'c'], total: 2, hasMore: false })
  })

  it('一覧の読み込み中なら、最初から読み込み直す', async () => {
    await load(['a', 'b'], 2)
    listLibrary.mockImplementationOnce(pendingList)
    act(() => setSortOrder('desc'))
    listLibrary.mockResolvedValueOnce(page(['b'], 1))
    await act(async () => removeEntries(['a']))
    expect(listLibrary.mock.calls[1][1]?.aborted).toBe(true)
    expect(listLibrary.mock.lastCall?.[0].offset).toBe(0)
    expect(shown()).toEqual({ paths: ['b'], total: 1, hasMore: false })
    expect(state).toMatchObject({ loading: false, loadingMore: false })
  })

  it('フォルダを開いているときだけ、フォルダの一覧を取り直す', async () => {
    await load(['a', 'b'], 2)
    act(() => removeEntries(['b']))
    expect(listLibraryGroups).not.toHaveBeenCalled()

    const group = (count: number) => ({ key: 'x', count }) as LibraryGroup
    const groups = (count: number) => ({ grouping: 'author', groups: [group(count)] }) as LibraryGroupsResult
    listLibrary.mockResolvedValue(page(['a', 'b'], 2))
    listLibraryGroups.mockResolvedValueOnce(groups(2))
    await act(async () => setSourceGroupFilter({ host: 'example.com', label: 'example.com' }))
    await act(async () => openGroup(group(2)))
    listLibraryGroups.mockResolvedValueOnce(groups(1))
    await act(async () => removeEntries(['a']))
    expect(listLibraryGroups).toHaveBeenCalledTimes(2)
    expect(state.groups[0].count).toBe(1)
    expect(state.groupFilter?.count).toBe(1)
    expect(shown().paths).toEqual(['b'])
  })
})

describe('invalidateEntries', () => {
  // 前のテストの絞り込みを外す。
  beforeEach(async () => {
    listLibrary.mockResolvedValue(page([], 0))
    await act(async () => {
      setSourceGroupFilter(null)
      setQuery('')
    })
    listLibrary.mockReset()
  })

  it('次に開いたとき、絞り込みを残したまま最初から取り直す', async () => {
    await load(['a', 'b'], 2)
    listLibrary.mockResolvedValueOnce(page(['a'], 1))
    await act(async () => setQuery('tag:x'))
    act(() => invalidateEntries())
    expect(listLibrary).toHaveBeenCalledTimes(2)
    // 取り直すまでの間に、古い一覧や「作品が無い」の案内を出さない。
    expect(shown()).toEqual({ paths: [], total: 0, hasMore: false })
    expect(state).toMatchObject({ loading: true, dir: '/lib', query: 'tag:x' })

    listLibrary.mockResolvedValueOnce(page(['a', 'c'], 2))
    await act(async () => scanIfNeeded())
    expect(listLibrary.mock.lastCall?.[0]).toMatchObject({ dir: '/lib', q: 'tag:x', offset: 0 })
    expect(shown().paths).toEqual(['a', 'c'])
    expect(state.loading).toBe(false)
  })

  it('読み込み中だった古い一覧は、中止して反映しない', async () => {
    await load(['a'], 2)
    listLibrary.mockImplementationOnce(pendingList)
    act(() => loadMore())
    await act(async () => invalidateEntries())
    expect(listLibrary.mock.lastCall?.[1]?.aborted).toBe(true)
    expect(state).toMatchObject({ entries: [], loading: true, loadingMore: false, error: null })
  })

  it('取得元のフォルダの一覧も、古いものを残さない', async () => {
    const groups = { grouping: 'author', groups: [{ key: 'x' }] } as LibraryGroupsResult
    listLibrary.mockResolvedValue(page(['a'], 1))
    listLibraryGroups.mockResolvedValue(groups)
    await act(async () => setSourceGroupFilter({ host: 'example.com', label: 'example.com' }))
    act(() => invalidateEntries())
    expect(state).toMatchObject({ groups: [], groupsLoading: true, sourceGroupFilter: { host: 'example.com' } })
    await act(async () => scanIfNeeded())
    expect(state.groups).toHaveLength(1)
    expect(state.groupsLoading).toBe(false)
  })

  describe('取得元で絞り込んだまま取り直しを待つ間', () => {
    const group = { key: 'x' } as LibraryGroup
    beforeEach(async () => {
      listLibrary.mockResolvedValue(page(['a', 'b'], 2))
      listLibraryGroups.mockResolvedValue({ grouping: 'author', groups: [group] } as LibraryGroupsResult)
      await act(async () => setSourceGroupFilter({ host: 'example.com', label: 'example.com' }))
      act(() => invalidateEntries())
      vi.mocked(api.listLibraryFacets).mockClear()
      listLibraryGroups.mockClear()
    })

    it('先に始めたゴミ箱への移動が終わっても、次に開いたときにすべて取り直す', async () => {
      await act(async () => removeEntries(['a']))
      expect(state.scanned).toBe(false)
      await act(async () => scanIfNeeded())
      expect(state).toMatchObject({ loading: false, groupsLoading: false, groups: [group] })
    })

    it.each([
      ['並び替えの項目を変える', () => setSortKey('author')],
      ['並び順を変える', () => setSortOrder('desc')],
      ['フォルダを開く', () => openGroup(group)],
      ['フォルダを閉じる', () => closeGroup()],
      ['検索語を変える', () => setQuery('tag:y')],
    ])('%s操作でも、フォルダの一覧と補完の候補まで取り直す', async (_name, change) => {
      await act(async () => change())
      await act(async () => scanIfNeeded())
      expect(state).toMatchObject({ loading: false, groupsLoading: false, groups: [group] })
      expect(listLibraryGroups).toHaveBeenCalledTimes(1)
      expect(api.listLibraryFacets).toHaveBeenCalledTimes(1)
    })
  })
})

describe('フォルダでの絞り込み', () => {
  const groups = { grouping: 'author', groups: [{ key: 'x' }] } as LibraryGroupsResult
  beforeEach(async () => {
    listLibrary.mockResolvedValue(page(['a'], 1))
    listLibraryGroups.mockResolvedValue(groups)
    await act(async () => {
      setSourceGroupFilter(null)
      setGroupByAuthor(false)
      setQuery('tag:x')
      setSortOrder('desc')
    })
  })

  it('リンク先は、取得元とフォルダの一方だけを選び、検索語と並び順を残す', async () => {
    await act(async () => setSourceGroupFilter({ host: 'example.com', label: 'example.com' }))
    const toFolder = new URLSearchParams(folderHref('自炊').split('?')[1])
    expect(Object.fromEntries(toFolder)).toMatchObject({ folder: '自炊', q: 'tag:x', order: 'desc' })
    expect(toFolder.has('source')).toBe(false)

    await act(async () => setFolderFilter('自炊'))
    expect(state).toMatchObject({ folderFilter: '自炊', sourceGroupFilter: null })
    const toSource = new URLSearchParams(sourceGroupHref('example.com').split('?')[1])
    expect(toSource.get('source')).toBe('example.com')
    expect(toSource.has('folder')).toBe(false)
    expect(folderHref(null)).not.toContain('folder=')
  })

  it('初めは作品を直接並べ、作者でまとめるかは次に開いたフォルダにも引き継ぐ', async () => {
    listLibraryGroups.mockClear()
    await act(async () => setFolderFilter('F'))
    expect(listLibraryGroups).not.toHaveBeenCalled()
    expect(state).toMatchObject({ groupByAuthor: false, grouping: null, groupsLoading: false })
    act(() => invalidateEntries())
    expect(state.groupsLoading).toBe(false)

    await act(async () => setGroupByAuthor(true))
    expect(state.grouping).toBe('author')
    expect(localStorage.getItem('fetchtrove-folder-by-author')).toBe('true')
    expect(folderHref('G')).toContain('by=author')
    // フォルダを開いていないURLは、設定を変えない。
    await act(async () => applyLibraryUrlState(parseLibrarySearch('')))
    expect(state.groupByAuthor).toBe(true)
    // まとめない表示のURLを開いても、保存した設定は変えない。
    await act(async () => applyLibraryUrlState(parseLibrarySearch('folder=F')))
    expect(state).toMatchObject({ groupByAuthor: false, grouping: null, groups: [] })
    expect(localStorage.getItem('fetchtrove-folder-by-author')).toBe('true')
    await act(async () => applyLibraryUrlState(parseLibrarySearch('folder=F&by=author')))
    expect(state).toMatchObject({ groupByAuthor: true, grouping: 'author' })
  })

  it('まとめるのをやめると、開いていた作者を閉じて、すべての作品を並べる', async () => {
    await act(async () => setGroupByAuthor(true))
    await act(async () => setFolderFilter('F'))
    await act(async () => openGroup({ key: 'x' } as LibraryGroup))
    await act(async () => setGroupByAuthor(false))
    expect(state).toMatchObject({ groupFilter: null, grouping: null, groups: [] })
    expect(listLibrary.mock.lastCall?.[0]).toMatchObject({ folder: 'F' })
    expect(listLibrary.mock.lastCall?.[0].group ?? null).toBeNull()
  })

  it('まとめていれば作者のまとまりを読み込み、別のフォルダを選ぶと開いていた作者を閉じる', async () => {
    await act(async () => setGroupByAuthor(true))
    await act(async () => setFolderFilter('F'))
    expect(listLibrary.mock.lastCall?.[0]).toMatchObject({ folder: 'F', sourceHost: null })
    expect(listLibraryGroups.mock.lastCall?.[0]).toMatchObject({ folder: 'F', q: 'tag:x' })
    expect(state).toMatchObject({ grouping: 'author', groupsLoading: false })
    await act(async () => openGroup({ key: 'x' } as LibraryGroup))
    expect(listLibrary.mock.lastCall?.[0]).toMatchObject({ folder: 'F', group: 'x' })
    await act(async () => setFolderFilter('G'))
    expect(state.groupFilter).toBeNull()
    act(() => invalidateEntries())
    expect(state.groupsLoading).toBe(true)
  })

  it('フォルダが無くなっていたら、前の一覧を残さず理由を出す', async () => {
    await act(async () => setFolderFilter('F'))
    expect(state.entries).toHaveLength(1)
    const missing = Object.assign(new Error('フォルダが見つかりません'), { status: 404 })
    listLibrary.mockRejectedValue(missing)
    listLibraryGroups.mockRejectedValue(missing)
    await act(async () => setFolderFilter('G'))
    expect(state).toMatchObject({ entries: [], total: 0, hasMore: false, groups: [], error: 'フォルダが見つかりません' })
  })
})
