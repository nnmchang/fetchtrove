// ゴミ箱の画面の状態。復元・完全な削除は画面を離れても続くため、処理中かどうかと結果を
// コンポーネントの外に持つ(戻ったときに、二重に操作させず、失敗した理由も出すため)。

import * as api from './api'
import { createStore } from './createStore'
import { invalidateEntries } from './libraryManager'
import type { BatchResult, TrashItem } from './types'

type Operation = 'restore' | 'purge'

export interface TrashState {
  /** まだ読み込んでいなければ`null`。 */
  items: TrashItem[] | null
  loadError: string | null
  /** 選択中のID。 */
  selected: ReadonlySet<string>
  busy: boolean
  /** 直前の操作で失敗した項目と、その理由。 */
  failures: ReadonlyMap<string, string>
  message: { text?: string; failure?: string } | null
}

const INITIAL: TrashState = {
  items: null,
  loadError: null,
  selected: new Set(),
  busy: false,
  failures: new Map(),
  message: null,
}

const { useStore, getState, setState } = createStore<TrashState>(INITIAL)

export const useTrashState = useStore
export const getTrashState = getState

/** 画面を開いているか。 */
let opened = false
let latestLoad = 0
/** ユーザーが替わるたびに増える。前のユーザーの操作の結果を見分けるため。 */
let session = 0

/** ログイン中のユーザーが替わった。前のユーザーの状態を消し、処理中の操作の結果も出さない。 */
export function resetTrash() {
  session += 1
  latestLoad += 1
  setState(INITIAL)
}

/** ゴミ箱の画面を開いた。 */
export function openTrash() {
  opened = true
  // 処理中なら、終わったときに読み込む。
  if (!getState().busy) void loadTrash()
}

/** ゴミ箱の画面を離れた。処理中なら、結果を次に開いたときに出せるように残す。 */
export function leaveTrash() {
  opened = false
  if (getState().busy) return
  latestLoad += 1
  setState(INITIAL)
}

/** 一覧を読み込む。成功したか(後から始めた読み込みに追い越されていないか)を返す。 */
export async function loadTrash(): Promise<boolean> {
  const load = ++latestLoad
  setState({ loadError: null })
  try {
    const items = await api.listTrash()
    if (load !== latestLoad) return false
    setState({ items })
    return true
  } catch (e) {
    if (load === latestLoad) setState({ loadError: (e as Error).message })
    return false
  }
}

export function toggleTrashItem(id: string) {
  const selected = new Set(getState().selected)
  if (!selected.delete(id)) selected.add(id)
  setState({ selected })
}

export function selectTrashItems(ids: string[]) {
  setState({ selected: new Set(ids) })
}

/** 「作品名」か「作品名 3ページ目」。 */
export const trashItemLabel = (item: TrashItem) =>
  item.position === null ? item.title : `${item.title} ${item.position + 1}ページ目`

/**
 * 先に作品を復元しないと戻せないページのIDと、その作品のID。同じパスの作品が複数あれば、ページを
 * 外した後で最初にゴミ箱へ移した作品のもの。
 */
export function parentWorks(items: TrashItem[]): Map<string, string | undefined> {
  const works = new Map<string, TrashItem[]>()
  for (const work of items.filter((i) => i.kind === 'work').sort((a, b) => a.deletedAt - b.deletedAt)) {
    works.set(work.originalPath, [...(works.get(work.originalPath) ?? []), work])
  }
  return new Map(
    items
      .filter((i) => i.waitsForWork)
      .map((page) => [page.id, works.get(page.originalPath)?.find((w) => w.deletedAt >= page.deletedAt)?.id]),
  )
}

const purgeMessage = (count: number) => `${count}件を完全に削除しますか? この操作は取り消せません。`

export function restoreItems(targets: TrashItem[]) {
  if (getState().busy || targets.length === 0) return
  void run('restore', targets, () => api.restoreTrash(targets.map((i) => i.id)))
}

export function purgeItems(targets: TrashItem[]) {
  if (getState().busy || targets.length === 0 || !window.confirm(purgeMessage(targets.length))) return
  void run('purge', targets, () => api.purgeTrash(targets.map((i) => i.id)))
}

/** ゴミ箱を空にする。他の人が増やした分も消えるため、取り直した件数で確認する。取り消せない
 * ので、確認を出している間にさらに増えた分は消さない。 */
export async function emptyTrash() {
  const { busy, message } = getState()
  if (busy) return
  const started = session
  setState({ busy: true, message: { text: 'ゴミ箱の内容を確認しています...' } })
  const loaded = await loadTrash()
  if (started !== session) return
  // 取り消したときに前の結果が残るよう、元に戻す。
  setState({ busy: false, message })
  // 待つ間に画面を離れていたら、別の画面で確認を出さない。
  if (!opened) return leaveTrash()
  const { items } = getState()
  if (!loaded || !items || items.length === 0 || !window.confirm(purgeMessage(items.length))) return
  await run('purge', items, () => api.purgeTrash(items.map((i) => i.id)))
}

async function run(operation: Operation, targets: TrashItem[], request: () => Promise<BatchResult[]>) {
  const verb = operation === 'restore' ? '復元' : '完全に削除'
  const started = session
  setState({ busy: true, message: { text: `${verb}しています...` }, failures: new Map() })
  try {
    const results = await request()
    if (started !== session) return
    const done = new Set(results.filter((r) => r.error === null).map((r) => r.key))
    const failures = new Map(results.flatMap((r) => (r.error === null ? [] : [[r.key, r.error] as const])))
    const labels = new Map(targets.map((i) => [i.id, trashItemLabel(i)]))
    const { items, selected } = getState()
    setState({
      items: items && items.filter((i) => !done.has(i.id)),
      selected: new Set([...[...selected].filter((id) => !done.has(id)), ...failures.keys()]),
      failures,
      message: {
        text: done.size > 0 ? `${done.size}件を${verb}しました。` : undefined,
        failure:
          failures.size > 0
            ? [
                `${failures.size}件は${verb}できませんでした。`,
                ...[...failures].map(([id, reason]) => `${labels.get(id) ?? id}: ${reason}`),
              ].join('\n')
            : undefined,
      },
    })
  } catch (e) {
    if (started !== session) return
    setState({ message: { failure: `${verb}できませんでした: ${(e as Error).message}` } })
  } finally {
    // 要求ごと失敗しても、一部は戻っているかもしれない。
    if (operation === 'restore') invalidateEntries()
  }
  // 作品を操作すると、そのページの状態も変わる。
  await loadTrash()
  if (started === session) setState({ busy: false })
}
