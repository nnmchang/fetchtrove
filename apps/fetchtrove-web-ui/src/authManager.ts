// ログイン状態(現在のユーザー)を、他のmanager(taskManager等)と同じ
// createStoreパターンでモジュール単位に持つ。
//
// api.ts側からこのファイルをimportすると循環import(api.ts⇄authManager.ts、
// authManager.tsはログイン/ログアウトAPIを呼ぶためapi.tsに依存する)に
// なるため、api.ts側には`onUnauthorized`という汎用フックだけを持たせ、
// ここからそこへ`forceLogout`相当の処理を登録する形にしている。

import * as api from './api'
import { createStore } from './createStore'
import { resetPageEditFailures } from './pageEditSave'
import { hydrateThemeFromAccount } from './themeManager'
import { resetTrash } from './trashManager'
import type { CurrentUser } from './types'

export interface AuthState {
  /** `loading`: 起動直後、まだ`/api/auth/me`の結果待ち。 */
  status: 'loading' | 'authenticated' | 'anonymous'
  user: CurrentUser | null
  error: string | null
}

const { useStore, getState, setState } = createStore<AuthState>({
  status: 'loading',
  user: null,
  error: null,
})

export const useAuthState = useStore

/** 誰として操作しているか(代理ログインなら、元の管理者も含む)。 */
const identityOf = (user: CurrentUser | null) => user && `${user.id} ${user.impersonatedBy?.id ?? ''}`

/** ログイン状態を変える。操作する人が替わるなら、画面の外に残る前の人の状態(作品名やエラーを
 * 含む)を消す。 */
function setSession(patch: Pick<AuthState, 'status' | 'user'> & Partial<AuthState>) {
  if (identityOf(patch.user) !== identityOf(getState().user)) {
    resetTrash()
    resetPageEditFailures()
  }
  setState(patch)
}

api.onUnauthorized(() => {
  if (getState().status !== 'anonymous') {
    setSession({ status: 'anonymous', user: null })
  }
})

/** アプリ起動時に一度だけ呼ぶ。ログイン済みかどうかをサーバーに確認する。 */
export async function bootstrapAuth() {
  try {
    const user = await api.me()
    setSession({ status: 'authenticated', user, error: null })
    hydrateThemeFromAccount(user.theme)
  } catch {
    setSession({ status: 'anonymous', user: null })
  }
}

export async function login(username: string, password: string) {
  setState({ error: null })
  try {
    const user = await api.login(username, password)
    setSession({ status: 'authenticated', user, error: null })
    hydrateThemeFromAccount(user.theme)
  } catch (e) {
    setState({ error: (e as Error).message })
    throw e
  }
}

export async function logout() {
  try {
    await api.logout()
  } finally {
    setSession({ status: 'anonymous', user: null })
  }
}

/** 管理者が対象ユーザーとして代理ログインする。 */
export async function impersonate(userId: string) {
  const user = await api.impersonateUser(userId)
  setSession({ status: 'authenticated', user, error: null })
  hydrateThemeFromAccount(user.theme)
}

/** 代理ログインを終了し、元の管理者に戻る。 */
export async function stopImpersonating() {
  const user = await api.stopImpersonating()
  setSession({ status: 'authenticated', user, error: null })
  hydrateThemeFromAccount(user.theme)
}

/** パスワード変更成功後、サーバーに再問い合わせせずローカルの状態だけ
 * 更新する(変更が成功した時点で結果は分かっているため)。 */
export function clearMustChangePassword() {
  const { user } = getState()
  if (user) setState({ user: { ...user, mustChangePassword: false } })
}
