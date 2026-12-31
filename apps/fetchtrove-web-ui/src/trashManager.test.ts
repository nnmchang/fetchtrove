import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import * as api from './api'
import { invalidateEntries } from './libraryManager'
import {
  emptyTrash,
  getTrashState,
  loadTrash,
  openTrash,
  parentWorks,
  purgeItems,
  resetTrash,
  restoreItems,
  toggleTrashItem,
} from './trashManager'
import type { BatchResult, TrashItem } from './types'

vi.mock('./api', () => ({ listTrash: vi.fn(), restoreTrash: vi.fn(), purgeTrash: vi.fn() }))
vi.mock('./libraryManager', () => ({ invalidateEntries: vi.fn() }))

const item = (id: string, kind: TrashItem['kind'], deletedAt: number, patch: Partial<TrashItem> = {}): TrashItem => ({
  id,
  kind,
  title: '作品',
  originalPath: '/lib/a.cbz',
  position: kind === 'page' ? 0 : null,
  bytes: 1,
  deletedAt,
  deletedBy: null,
  waitsForWork: kind === 'page',
  ...patch,
})

it('同じパスの作品が複数あっても、ページを外した作品を見分ける', () => {
  // 一覧と同じく新しい順。同じ名前で保存し直した作品も、後から削除されている。
  const parents = parentWorks([
    item('new', 'work', 40),
    item('newPage', 'page', 30),
    item('old', 'work', 20),
    item('oldPage', 'page', 10),
  ])
  expect([...parents]).toEqual([
    ['newPage', 'new'],
    ['oldPage', 'old'],
  ])
})

it('作品を待たないページは含めず、作品が一覧に無ければ作品のIDを返さない', () => {
  const parents = parentWorks([
    item('w', 'work', 20),
    item('free', 'page', 10, { waitsForWork: false }),
    item('orphan', 'page', 10, { originalPath: '/lib/b.cbz' }),
  ])
  expect([...parents]).toEqual([['orphan', undefined]])
})

const work = item('w', 'work', 20)
const listTrash = vi.mocked(api.listTrash)
const settle = () => new Promise((resolve) => setTimeout(resolve))

describe('復元・完全な削除', () => {
  const [a, b] = [item('a', 'work', 20, { title: '作品A' }), item('b', 'page', 10, { title: '作品B', waitsForWork: false })]
  const confirm = vi.fn((_message: string) => true)

  beforeEach(async () => {
    vi.resetAllMocks()
    confirm.mockReturnValue(true)
    vi.stubGlobal('window', { confirm })
    resetTrash()
    listTrash.mockResolvedValue([a, b])
    openTrash()
    await settle()
    toggleTrashItem('a')
    toggleTrashItem('b')
  })
  afterEach(() => vi.unstubAllGlobals())

  it('成功した項目を選択から外し、失敗した項目は理由を出して選択を残す', async () => {
    vi.mocked(api.restoreTrash).mockResolvedValue([
      { key: 'b', error: '保存先に接続できません' },
      { key: 'a', error: null },
    ])
    listTrash.mockResolvedValue([b])
    restoreItems([a, b])
    expect(getTrashState()).toMatchObject({ busy: true, message: { text: '復元しています...' } })
    await settle()
    expect(api.restoreTrash).toHaveBeenCalledExactlyOnceWith(['a', 'b'])
    expect(getTrashState()).toMatchObject({
      items: [b],
      busy: false,
      message: {
        text: '1件を復元しました。',
        failure: '1件は復元できませんでした。\n作品B 1ページ目: 保存先に接続できません',
      },
    })
    expect([...getTrashState().selected]).toEqual(['b'])
    expect([...getTrashState().failures]).toEqual([['b', '保存先に接続できません']])
    expect(invalidateEntries).toHaveBeenCalledTimes(1)
  })

  it('要求ごと失敗しても、選択を残して一覧を取り直す', async () => {
    vi.mocked(api.purgeTrash).mockRejectedValue(new Error('通信できません'))
    listTrash.mockResolvedValue([b])
    purgeItems([a, b])
    await settle()
    expect(getTrashState()).toMatchObject({
      items: [b],
      busy: false,
      message: { failure: '完全に削除できませんでした: 通信できません' },
    })
    expect(getTrashState().selected.has('b')).toBe(true)
    // 完全な削除では、作品一覧は変わらない。
    expect(invalidateEntries).not.toHaveBeenCalled()
  })

  it('処理中は、次の操作を受けない', async () => {
    vi.mocked(api.restoreTrash).mockReturnValue(new Promise(() => {}))
    restoreItems([a])
    restoreItems([b])
    purgeItems([b])
    await emptyTrash()
    expect(api.restoreTrash).toHaveBeenCalledTimes(1)
    expect(api.purgeTrash).not.toHaveBeenCalled()
  })

  it('空にするときは、取り直して確認した項目だけを消す', async () => {
    const added = item('added', 'work', 30)
    listTrash.mockResolvedValue([added, a, b])
    confirm.mockImplementation(() => {
      // 確認を出している間に、他の人が増やした。
      listTrash.mockResolvedValue([item('unseen', 'work', 40)])
      return true
    })
    vi.mocked(api.purgeTrash).mockResolvedValue(['b', 'added', 'a'].map((key) => ({ key, error: null })))
    await emptyTrash()
    expect(confirm).toHaveBeenCalledExactlyOnceWith('3件を完全に削除しますか? この操作は取り消せません。')
    expect(api.purgeTrash).toHaveBeenCalledExactlyOnceWith(['added', 'a', 'b'])
    expect(getTrashState()).toMatchObject({
      items: [{ id: 'unseen' }],
      busy: false,
      message: { text: '3件を完全に削除しました。' },
    })
  })

  it('空にするのをやめたとき・一覧を取り直せないとき・空のときは、何も消さない', async () => {
    confirm.mockReturnValueOnce(false)
    await emptyTrash()
    expect(confirm).toHaveBeenCalledTimes(1)

    listTrash.mockRejectedValueOnce(new Error('DBを読めません'))
    await emptyTrash()
    expect(getTrashState()).toMatchObject({ items: [a, b], busy: false, loadError: 'DBを読めません' })

    listTrash.mockResolvedValueOnce([])
    await emptyTrash()
    expect(confirm).toHaveBeenCalledTimes(1)
    expect(api.purgeTrash).not.toHaveBeenCalled()
    expect(getTrashState().busy).toBe(false)
  })
})

describe('resetTrash(ユーザーが替わったとき)', () => {
  const initial = { items: null, loadError: null, busy: false, message: null }

  /** 後から`resolve`・`reject`で終わらせる応答。 */
  const pending = <T>() => {
    let resolve = (_value: T) => {}
    let reject = (_error: Error) => {}
    const promise = new Promise<T>((ok, ng) => {
      resolve = ok
      reject = ng
    })
    return { promise, resolve, reject }
  }

  const expectInitial = () => {
    expect(getTrashState()).toMatchObject(initial)
    expect(getTrashState().selected.size + getTrashState().failures.size).toBe(0)
  }

  beforeEach(async () => {
    vi.resetAllMocks()
    resetTrash()
    listTrash.mockResolvedValue([work])
    await loadTrash()
    toggleTrashItem('w')
  })

  it('一覧・選択・結果を消し、読み込み中だった一覧も反映しない', async () => {
    const list = pending<TrashItem[]>()
    listTrash.mockReturnValueOnce(list.promise)
    const loading = loadTrash()
    resetTrash()
    expectInitial()
    list.resolve([work])
    await loading
    expectInitial()
  })

  it.each([
    ['一部の失敗', (r: ReturnType<typeof pending<BatchResult[]>>) => r.resolve([{ key: 'w', error: '失敗' }])],
    ['要求ごとの失敗', (r: ReturnType<typeof pending<BatchResult[]>>) => r.reject(new Error('失敗'))],
  ])('前のユーザーの操作の結果(%s)は出さず、作品一覧だけ取り直させる', async (_name, finish) => {
    const results = pending<BatchResult[]>()
    vi.mocked(api.restoreTrash).mockReturnValue(results.promise)
    restoreItems([work])
    expect(getTrashState().busy).toBe(true)
    resetTrash()
    expectInitial()
    listTrash.mockClear()
    finish(results)
    await settle()
    expectInitial()
    expect(invalidateEntries).toHaveBeenCalledTimes(1)
    // 権限の無いユーザーに替わっているかもしれないので、一覧を読まない。
    expect(listTrash).not.toHaveBeenCalled()
  })

  it('前のユーザーの操作が終わっても、次のユーザーの操作を処理中のままにする', async () => {
    const [first, second] = [pending<BatchResult[]>(), pending<BatchResult[]>()]
    vi.mocked(api.restoreTrash).mockReturnValueOnce(first.promise).mockReturnValueOnce(second.promise)
    restoreItems([work])
    resetTrash()
    restoreItems([work])
    first.resolve([{ key: 'w', error: null }])
    await settle()
    expect(getTrashState()).toMatchObject({ busy: true, message: { text: '復元しています...' } })
    second.resolve([{ key: 'w', error: null }])
    await settle()
    expect(getTrashState()).toMatchObject({ busy: false, message: { text: '1件を復元しました。' } })
  })

  it('空にする前の取り直しの間に替わったら、確認を出さず何も消さない', async () => {
    const confirm = vi.fn(() => true)
    vi.stubGlobal('window', { confirm })
    openTrash()
    await settle()
    const list = pending<TrashItem[]>()
    listTrash.mockReturnValueOnce(list.promise)
    const emptying = emptyTrash()
    resetTrash()
    list.resolve([work])
    await emptying
    expect(confirm).not.toHaveBeenCalled()
    expect(api.purgeTrash).not.toHaveBeenCalled()
    expectInitial()
    vi.unstubAllGlobals()
  })
})
