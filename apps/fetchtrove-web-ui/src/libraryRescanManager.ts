// 管理者専用「一覧のDB更新」画面の状態を AdminLibraryRescanPage コンポーネント
// の外に持つモジュール単位のストア。taskManager.ts と同じ理由: 実行中に
// 別画面へ移動しても進捗表示が消えないようにする。
//
// taskManager.ts のダウンロード進捗(NDJSONストリーム・WebSocket)と違い、
// こちらはサーバー側がストリームを持たない単純なポーリングのみ(一度に
// 1フォルダ・短時間で終わるため、それで足りる)。対象はディレクトリ単位なので、タスクIDの
// 代わりにディレクトリ文字列をキーにした Map で複数フォルダの状態を持てる。

import * as api from './api'
import { createStore } from './createStore'

export interface RescanState {
  /** 実行が進行中か(完了/失敗するとfalseになる)。 */
  active: boolean
  status: string
  current: number
  total: number
  error: string | null
}

interface LibraryRescanManagerState {
  byDir: Map<string, RescanState>
}

const { useStore, getState, setState } = createStore<LibraryRescanManagerState>({ byDir: new Map() })

export const useLibraryRescanState = useStore

function setDirState(dir: string, patch: Partial<RescanState>) {
  const byDir = new Map(getState().byDir)
  const current = byDir.get(dir) ?? { active: false, status: '', current: 0, total: 0, error: null }
  byDir.set(dir, { ...current, ...patch })
  setState({ byDir })
}

const POLL_INTERVAL_MS = 1000
const POLL_RETRY_BASE_MS = 3000
const POLL_RETRY_MAX_MS = 60000
/** これだけ連続で失敗したら追跡自体を諦める(taskManager.tsと同じ理由)。 */
const POLL_MAX_CONSECUTIVE_FAILURES = 10

/** 「更新を開始」ボタンから呼ぶ。既に実行中なら何もしない(二重起動防止)。 */
export function startRescan(dir: string) {
  if (getState().byDir.get(dir)?.active) return
  setDirState(dir, { active: true, status: '開始しています...', current: 0, total: 0, error: null })
  api
    .rescanLibrary(dir)
    .then(() => pollProgress(dir))
    .catch((e) =>
      setDirState(dir, { active: false, status: `開始に失敗しました: ${(e as Error).message}`, error: (e as Error).message }),
    )
}

/** 走査を開始し、完了(失敗含む)まで待って最終状態を返す。既に実行中なら
 * 新たには開始せず、その完了を待つ。 */
export function startRescanAndWait(dir: string): Promise<RescanState> {
  startRescan(dir)
  return new Promise((resolve) => {
    const check = () => {
      const state = getState().byDir.get(dir)
      if (state?.active) setTimeout(check, 500)
      else resolve(state ?? { active: false, status: '', current: 0, total: 0, error: null })
    }
    check()
  })
}

/**
 * 画面を開いた(またはフォルダを切り替えた)ときに呼ぶ。ブラウザを閉じて
 * いる間や別端末から開始した更新など、このタブが把握していない実行中の
 * 走査がサーバー側にあれば、進捗を復元して追跡を再開する。
 * 実行中でなければ何もしない(前回の完了結果を古いまま出さないため)。
 */
export function resumeRescanIfRunning(dir: string) {
  if (getState().byDir.get(dir)?.active) return
  api
    .getLibraryRescanProgress(dir)
    .then((snapshot) => {
      // 取得している間に startRescan 等で追跡が始まっていたら二重に始めない。
      if (!snapshot || snapshot.done || getState().byDir.get(dir)?.active) return
      setDirState(dir, {
        active: true,
        status: snapshot.status,
        current: snapshot.current,
        total: snapshot.total,
        error: null,
      })
      pollProgress(dir)
    })
    // 復元はあくまで補助。失敗しても通常表示のままにする。
    .catch(() => {})
}

function pollProgress(dir: string, consecutiveFailures = 0) {
  api
    .getLibraryRescanProgress(dir)
    .then((snapshot) => {
      // ユーザーが画面を離れた等で、もう追跡していなければ止める。
      if (!getState().byDir.get(dir)?.active) return

      if (!snapshot) {
        // 開始直後でサーバー側の記録がまだ間に合っていない可能性がある
        // (通常は起きないはずだが、念のためすぐには諦めない)。
        setTimeout(() => pollProgress(dir, consecutiveFailures), POLL_INTERVAL_MS)
        return
      }

      setDirState(dir, {
        status: snapshot.status,
        current: snapshot.current,
        total: snapshot.total,
        error: snapshot.error,
        active: !snapshot.done,
      })
      if (!snapshot.done) setTimeout(() => pollProgress(dir, 0), POLL_INTERVAL_MS)
    })
    .catch(() => {
      if (!getState().byDir.get(dir)?.active) return

      const failures = consecutiveFailures + 1
      if (failures >= POLL_MAX_CONSECUTIVE_FAILURES) {
        setDirState(dir, { active: false, status: '進捗の取得に失敗し続けたため追跡を中断しました' })
        return
      }
      const delay = Math.min(POLL_RETRY_BASE_MS * 2 ** (failures - 1), POLL_RETRY_MAX_MS)
      setTimeout(() => pollProgress(dir, failures), delay)
    })
}
