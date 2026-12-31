// サイドバーに出す、ユーザーがライブラリの直下に作ったフォルダの一覧。登録・移動の画面でも
// 選べるよう、コンポーネントの外に持つ。

import * as api from './api'
import { createStore } from './createStore'

interface UserFoldersState {
  /** `folders`を読み込んだライブラリ。 */
  dir: string
  folders: string[]
}

const { useStore, getState, setState } = createStore<UserFoldersState>({ dir: '', folders: [] })

export const useUserFolders = useStore

const byName = new Intl.Collator('ja', { numeric: true })
let latestLoad = 0

/** ライブラリ`dir`のフォルダを読み込む。失敗したら、今の一覧を残す。 */
export async function loadUserFolders(dir: string): Promise<void> {
  const load = ++latestLoad
  if (dir !== getState().dir) setState({ dir, folders: [] })
  try {
    const folders = await api.listFolders(dir)
    if (load === latestLoad) setState({ folders: folders.sort((a, b) => byName.compare(a, b)) })
  } catch {
    // フォルダが読めなくても、ほかの画面は使える。作品一覧にも同じ理由の失敗が出る。
  }
}
