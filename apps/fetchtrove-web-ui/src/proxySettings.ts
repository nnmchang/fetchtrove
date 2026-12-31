import type { ProxySettings, UpdateProxy } from './types'

/** プロキシ設定フォームの入力値。 */
export interface ProxyForm {
  /** プロキシの一覧(1行1つ)。 */
  urls: string
  username: string
  /** 入力されたパスワード。空なら「変更しない」(保存済みがあれば維持される)。 */
  password: string
  noProxy: string
  /** 保存済みのパスワードを削除する。 */
  clearPassword: boolean
  /** 同時実行数の上限をプロキシごとに数える。 */
  perProxyConcurrency: boolean
}

/** 保存済みの設定から、フォームの初期値を作る(パスワードは返ってこないので常に空)。 */
export function formFromSettings(proxy: ProxySettings): ProxyForm {
  return {
    urls: proxy.urls.join('\n'),
    username: proxy.username ?? '',
    password: '',
    noProxy: proxy.noProxy ?? '',
    clearPassword: false,
    perProxyConcurrency: proxy.perProxyConcurrency,
  }
}

const emptyToNull = (value: string): string | null => {
  const trimmed = value.trim()
  return trimmed === '' ? null : trimmed
}

/** 入力されたプロキシの一覧を、1行1つ(空行・前後の空白は除く)にする。 */
export function splitProxyLines(text: string): string[] {
  return text
    .split('\n')
    .map((line) => line.trim())
    .filter((line) => line !== '')
}

/** フォームの入力から、`PUT /api/admin/settings`の`proxy`を作る。
 * パスワードは、削除指定なら空文字、入力があればその値、空なら送らない(=保存済みを維持)。
 * パスワードは前後の空白も含めて意味を持つため、trimしない。 */
export function buildProxyUpdate(form: ProxyForm): UpdateProxy {
  const update: UpdateProxy = {
    urls: splitProxyLines(form.urls),
    username: emptyToNull(form.username),
    noProxy: emptyToNull(form.noProxy),
    perProxyConcurrency: form.perProxyConcurrency,
  }
  if (form.clearPassword) {
    update.password = ''
  } else if (form.password !== '') {
    update.password = form.password
  }
  return update
}

/** 現在の状態の説明文。画面の設定(手動・WebShare)が優先され、無ければ環境変数の指定が使われる。 */
export function describeProxyStatus(effectiveProxies: string[], hasCustom: boolean): string {
  if (effectiveProxies.length === 0) {
    return 'プロキシは使っていません(標準の HTTP_PROXY 等の環境変数がある場合はそれに従います)。'
  }
  const source = hasCustom ? '画面で設定した' : '環境変数で指定された'
  if (effectiveProxies.length === 1) return `${source}プロキシ経由で通信しています: ${effectiveProxies[0]}`
  return `${source}${effectiveProxies.length}件のプロキシを使い分けて通信しています: ${effectiveProxies[0]} ほか${effectiveProxies.length - 1}件`
}

/** WebShareの状態の説明文。 */
export function describeWebshareStatus(hasApiKey: boolean, proxyCount: number, fetchedAt: string | null): string {
  if (!hasApiKey) return 'WebShare は使っていません。'
  const when = fetchedAt ? `(${new Date(fetchedAt).toLocaleString()} に取得)` : ''
  return `WebShare から ${proxyCount} 件のプロキシを取得しています${when}。6時間ごとに取り直します。`
}
