// 表示テーマ(ホワイト/ブラック)の切り替え。
//
// 保存先はアカウント(サーバー側、users.theme)を正とし、localStorageは
// あくまで「ログイン確認が終わる前に一瞬だけ使う、直近の推測値キャッシュ」
// でしかない。localStorageだけに頼ると、このアプリはLAN IP/Tailscaleの
// ホスト名/localhostなど複数のURL(=複数のオリジン)からアクセスされる前提
// なのに、localStorageはオリジンごとに別の保存先になるため、アクセスに
// 使うURLを変えるたびに設定が消えたように見えてしまう問題があった。
//
// 実際の色の切り替えはCSS変数(index.css)側で行い、ここは
// `<html data-theme="...">` 属性を付け替えるだけにする。インラインstyleを
// 使っている各コンポーネントがReactの再レンダリング無しにテーマへ追従できる。

import * as api from './api'
import { createStore } from './createStore'
import type { Theme } from './types'

export type { Theme }

// 旧名のまま。変えると、各ブラウザに保存済みのテーマの設定が失われる。
const STORAGE_KEY = 'comic-scraper-theme'

function loadCachedTheme(): Theme {
  try {
    const saved = localStorage.getItem(STORAGE_KEY)
    if (saved === 'light' || saved === 'dark') return saved
  } catch {
    // プライベートブラウジング等でlocalStorageが使えない場合は既定値にフォールバックする。
  }
  return 'light'
}

function cacheTheme(theme: Theme) {
  try {
    localStorage.setItem(STORAGE_KEY, theme)
  } catch {
    // 保存できなくても、このセッション中の表示切り替え自体はできるため致命的ではない。
  }
}

function applyTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme
  // PWAのステータスバー/タスクバーの色もテーマに合わせる(index.htmlのmeta参照)。
  const meta = document.querySelector('meta[name="theme-color"]')
  meta?.setAttribute('content', theme === 'dark' ? '#16161a' : '#8b5cf6')
}

const { useStore, getState, setState } = createStore<{ theme: Theme }>({ theme: loadCachedTheme() })

export const useThemeState = useStore

/** アプリ起動時に一度だけ呼ぶ。ログイン確認(bootstrapAuth)が終わる前の
 * 一瞬のちらつき(FOUC)を防ぐため、localStorageの推測値を先に反映する。
 * 実際にログインしているアカウントの値が分かり次第、`hydrateFromAccount`
 * が正しい値で上書きする。 */
export function initTheme() {
  applyTheme(getState().theme)
}

/** ログイン確認/ログイン成功時に呼ぶ。サーバー側の値(アカウントの正)を
 * 反映するだけで、サーバーへの書き戻しはしない(取得した値をそのまま
 * 送り返しても意味が無いため)。 */
export function hydrateThemeFromAccount(theme: Theme) {
  setState({ theme })
  applyTheme(theme)
  cacheTheme(theme)
}

/** ユーザー操作でテーマを切り替える。即座に見た目とlocalStorageキャッシュを
 * 更新しつつ、アカウントにも保存する(失敗してもこのセッション内の見た目は
 * 変わったままにする — 一覧のレーティング等と同様、保存失敗を理由に
 * 表示を元に戻すと分かりにくいため)。 */
export function setTheme(theme: Theme) {
  setState({ theme })
  applyTheme(theme)
  cacheTheme(theme)
  api.setThemePreference(theme).catch(() => {
    // オフライン等で保存できなくても、このタブでの表示切り替え自体は
    // 有効なままにする。次回ログイン/アクセス時にサーバー側の古い値へ
    // 巻き戻る可能性はあるが、それ以上のエラー表示は過剰と判断した。
  })
}
