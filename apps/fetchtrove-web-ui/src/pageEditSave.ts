// ページの編集(`PageEditor`)の保存。画面を離れても続くため、実行中の保存と、離れた後の
// 失敗をコンポーネントの外に持つ。

import * as api from './api'
import { createStore } from './createStore'
import { applyAppendedFiles } from './libraryManager'

export interface PageEditFailure {
  id: number
  /** 作品名。 */
  title: string
  /** 失敗した理由。 */
  message: string
}

const { useStore, getState, setState } = createStore<{ failures: PageEditFailure[] }>({ failures: [] })

/** 編集画面を離れた後に失敗した保存(閉じるまで残す)。 */
export const usePageEditFailures = () => useStore().failures
export const getPageEditFailures = () => getState().failures

export function dismissPageEditFailure(id: number) {
  setState({ failures: getState().failures.filter((f) => f.id !== id) })
}

interface RunningSave {
  /** 失敗しても成功として終わる。 */
  settled: Promise<void>
  /** 編集画面を離れたか(失敗を画面に出せないか)。 */
  left: boolean
  /** 保存を始めたユーザーから替わったか(失敗を案内に出さない)。 */
  userChanged: boolean
}

const running = new Map<string, RunningSave>()
const settingsSaves = new Map<string, Promise<void>>()
let nextFailureId = 1
/** 返らない読書位置の保存を待つ上限(ミリ秒)。 */
const SETTINGS_SAVE_TIMEOUT = 10_000

/** 読み込んだ後に作品が変わっていたための失敗か。 */
export const isStaleWork = (e: unknown) => e instanceof api.ApiError && e.status === 409

/** `path`の作品の保存が実行中なら、終わる(失敗を含む)まで待つ約束。 */
export const runningPageEdit = (path: string): Promise<void> | undefined => running.get(path)?.settled

/** 編集画面を離れる。実行中の保存が失敗したら、アプリ全体の案内に出す。 */
export function leavePageEdit() {
  for (const save of running.values()) save.left = true
}

/** ログイン中のユーザーが替わった。前のユーザーの失敗の案内を消し、実行中の保存の失敗も出さない。 */
export function resetPageEditFailures() {
  for (const save of running.values()) save.userChanged = true
  setState({ failures: [] })
}

/** 表示設定・読書位置の保存を覚えておく。ページの変更より後にサーバーへ届くと、直した
 *  読書位置を元の番号で上書きしてしまうため、`savePageEdit`が(上限まで)終わるのを待つ。 */
export function trackSettingsSave(path: string, save: Promise<void>) {
  const all = Promise.allSettled([settingsSaves.get(path), save]).then(() => {
    if (settingsSaves.get(path) === all) settingsSaves.delete(path)
  })
  settingsSaves.set(path, all)
}

/** ページの変更を保存し、一覧に反映する。失敗したら例外を投げる。 */
export async function savePageEdit(edit: {
  path: string
  title: string
  version: string
  expected: string[]
  order: string[]
}): Promise<void> {
  const { path, title, version, expected, order } = edit
  let settle = () => {}
  const save: RunningSave = { left: false, userChanged: false, settled: new Promise((resolve) => (settle = resolve)) }
  running.set(path, save)
  try {
    const settingsSave = settingsSaves.get(path)
    if (settingsSave) {
      let timer: ReturnType<typeof setTimeout> | undefined
      await Promise.race([settingsSave, new Promise((resolve) => (timer = setTimeout(resolve, SETTINGS_SAVE_TIMEOUT)))])
      clearTimeout(timer)
    }
    applyAppendedFiles(path, await api.editWorkPages(path, version, expected, order))
  } catch (e) {
    if (save.left && !save.userChanged) {
      const message = isStaleWork(e)
        ? '作品の内容が変わっています。開き直してから、もう一度編集してください。'
        : (e as Error).message
      setState({ failures: [...getState().failures, { id: nextFailureId++, title, message }] })
    }
    throw e
  } finally {
    running.delete(path)
    settle()
  }
}
