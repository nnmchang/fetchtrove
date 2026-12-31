import * as api from './api'
import { createStore } from './createStore'
import { applyAppendedFiles } from './libraryManager'
import { leavePageEdit } from './pageEditSave'
import type { WorkEntry } from './types'
import { addFiles, classifyForWork } from './workImport'

// 作品詳細へドロップされた、まだ保存していないファイル(仮登録)。保存を押すまで
// サーバーには何も送らない。画面を離れても残るよう、コンポーネントの外に持つ。

type TargetWork = Pick<WorkEntry, 'path' | 'kind' | 'title'>

export interface WorkAppendState {
  /** 足す先の作品。 */
  work: TargetWork | null
  pages: File[]
  attachments: File[]
  /** 直近のドロップのうち、この作品には足せないもの。 */
  rejected: File[]
  /** 保存中は送信済みの割合(0〜1)、それ以外は`null`。 */
  progress: number | null
  error: string | null
  /** 保存するたびに増える。添付ファイルの一覧などを読み直す合図。 */
  savedRevision: number
  /** ページの編集(`PageEditor`)に、保存していない変更があるか、保存している途中か。 */
  pageEdit: 'dirty' | 'saving' | null
}

const EMPTY = { work: null, pages: [], attachments: [], rejected: [], progress: null, error: null }

const { useStore, getState, setState } = createStore<WorkAppendState>({ ...EMPTY, savedRevision: 0, pageEdit: null })

export const useWorkAppendState = useStore
export const getWorkAppendState = getState

let saving: AbortController | null = null
// 仮登録の内容ごとのID。応答が届かずに失敗したとき、実は保存できていても、やり直しで
// 同じページが重ならないようにする。
let requestId: string | null = null

/** 送信が終わり、サーバーが書き込んでいる(接続を切っても止まらない)か。 */
const isFinalizing = () => saving !== null && getState().progress === 1

/** 保存していない、追加するファイルがあるか。 */
export function hasStagedFiles(): boolean {
  return getState().pages.length + getState().attachments.length > 0
}

/** 画面を離れると失われるもの(追加するファイル・ページの編集)があるか。 */
export function hasUnsaved(): boolean {
  return hasStagedFiles() || getState().pageEdit !== null
}

const warnBeforeUnload = (e: BeforeUnloadEvent) => e.preventDefault()

function update(patch: Partial<WorkAppendState>) {
  if (patch.pages || patch.attachments) requestId = null
  setState(patch)
  // 付けたままにすると、ブラウザが「戻る」用にページを残せなくなるため、必要な間だけ付ける。
  if (hasUnsaved()) window.addEventListener('beforeunload', warnBeforeUnload)
  else window.removeEventListener('beforeunload', warnBeforeUnload)
}

/** ページの編集に、保存していない変更があるかを知らせる。`saving`は、それを保存している途中か。 */
export function setPageEditDirty(dirty: boolean, saving = false) {
  update({ pageEdit: saving ? 'saving' : dirty ? 'dirty' : null })
}

export function stageFiles(work: TargetWork, files: File[]) {
  if (saving || !confirmLeave(work.path)) return
  if (addFiles([], files).length === 0) {
    update({ work, rejected: [], error: 'ファイルが見つかりませんでした。' })
    return
  }
  const { pages, attachments, rejected } = classifyForWork(work, files)
  update({
    work,
    pages: addFiles(getState().pages, pages),
    attachments: addFiles(getState().attachments, attachments),
    rejected,
    error: null,
  })
}

export function unstageFile(file: File) {
  if (saving) return
  const without = (files: File[]) => files.filter((f) => f !== file)
  update({ pages: without(getState().pages), attachments: without(getState().attachments), error: null })
}

/** 足せなかったファイルの案内を消す。 */
export function dismissRejected() {
  update({ rejected: [] })
}

/** 仮登録をすべて捨てる。保存中なら送信も止める。 */
export function discardStaged() {
  cancelSave()
  update(EMPTY)
}

/** 送信だけを止め、仮登録は残す。送信が終わった後は止められないため、何もしない。 */
export function cancelSave() {
  if (isFinalizing()) return
  saving?.abort()
  saving = null
  update({ progress: null })
}

export async function saveStaged() {
  const { work, pages, attachments } = getState()
  if (saving || !work || !hasStagedFiles()) return
  const controller = new AbortController()
  saving = controller
  update({ progress: 0, error: null, rejected: [] })
  // `crypto.randomUUID`は、httpで開いたLAN内のサーバーでは使えない。
  requestId ??= `${Date.now()}-${Math.random().toString(36).slice(2)}`
  const onProgress = (progress: number) => {
    if (saving === controller) update({ progress })
  }
  try {
    const files = [...pages, ...attachments]
    const result = await api.appendToWork(work.path, files, requestId, onProgress, controller.signal)
    applyAppendedFiles(work.path, result)
    if (saving !== controller) return
    saving = null
    update({ ...EMPTY, savedRevision: getState().savedRevision + 1 })
  } catch (e) {
    if (saving !== controller) return
    saving = null
    update({ progress: null, error: (e as Error).message })
  }
}

/**
 * `nextPath`の作品(作品以外へ移るなら`null`)へ移ってよいか。仮登録があれば確認し、
 * 破棄を選んだら捨てる。サーバーが書き込んでいる間は止められないので、確認せずに保存を
 * 続ける(失敗したら仮登録が残り、作品を選び直すと理由を表示する)。
 *
 * ページの編集は画面(`PageEditor`)が持ち、閉じると消えるため、ここでは確認だけする。保存は
 * 離れても続く。
 */
export function confirmLeave(nextPath: string | null): boolean {
  const { work, pageEdit } = getState()
  const editMessage =
    pageEdit === 'saving'
      ? 'ページの変更を保存しています。結果を待たずに移動しますか?'
      : '保存していないページの変更があります。破棄しますか?'
  if (pageEdit && !window.confirm(editMessage)) return false
  // 確認に答える間に失敗していると、画面が切り替わる直前に結果が届くため、先に知らせておく。
  if (pageEdit === 'saving') leavePageEdit()
  if (!work || work.path === nextPath || isFinalizing()) return true
  const message = saving
    ? 'ファイルを保存しています。中止しますか?'
    : '保存していないファイルがあります。破棄しますか?'
  if (hasStagedFiles() && !window.confirm(message)) return false
  discardStaged()
  return true
}

/** 作品にファイルを足す場所での案内。`progress`は保存中なら送信済みの割合、それ以外は`null`。 */
export const appendDropLabel = (progress: number | null) =>
  progress === null ? 'ドロップしてこの作品に追加' : '保存中です。終わってから追加してください'
