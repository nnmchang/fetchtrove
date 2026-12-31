import { useEffect, useState } from 'react'

/** SSOの失敗の理由(サーバーの`handlers/sso.rs`の`Failure`)と、画面に出す文言。 */
const MESSAGES: Record<string, string> = {
  denied: '認証が許可されなかったか、中止されました。',
  expired: '認証の有効期限が切れたか、途中で状態が変わりました。もう一度試してください。',
  failed: '認証に失敗しました。続く場合は、管理者がログを確認してください。',
  not_linked: 'このアカウントはまだ連携されていません。パスワードでログインし、設定画面から連携してください。',
  username_taken:
    '同じユーザー名のアカウントが既にあります。自分のアカウントなら、パスワードでログインし、設定画面から連携してください。',
  already_linked: 'このアカウントか、認証したアカウントが、既に別の相手と連携しています。',
}

export function ssoErrorMessage(search: string): string | null {
  const reason = new URLSearchParams(search).get('ssoError')
  return reason === null ? null : (MESSAGES[reason] ?? MESSAGES.failed)
}

/** `ssoError`を除いた、今の画面のパス。 */
export function withoutSsoError({ pathname, search }: Pick<Location, 'pathname' | 'search'>): string {
  const params = new URLSearchParams(search)
  if (!params.has('ssoError')) return pathname + search
  params.delete('ssoError')
  const rest = params.toString()
  return rest ? `${pathname}?${rest}` : pathname
}

/** 認証サーバーから戻ったときの失敗の文言。再読み込みで出続けないよう、URLからは消す。 */
export function useSsoError() {
  const state = useState(() => ssoErrorMessage(window.location.search))
  useEffect(() => {
    const path = withoutSsoError(window.location)
    if (path !== window.location.pathname + window.location.search) {
      window.history.replaceState(window.history.state, '', path)
    }
  }, [])
  return state
}
