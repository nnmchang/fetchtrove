/** ビルド日時(vite.config.tsの`define`で埋め込み)。設定画面での表示用。 */
export const buildTime = __BUILD_TIME__

export type UpdateCheckResult = 'up-to-date' | 'updating' | 'unsupported' | 'error'

/**
 * Service Workerに更新確認させる。
 *
 * 新しいバージョンが見つかった場合、`registerType: 'autoUpdate'`により
 * skipWaiting/clientsClaimが自動で走り、main.tsxのcontrollerchange
 * ハンドラが自動的にページをリロードする。そのため呼び出し側は
 * 「更新が見つかったので間もなく再読み込みされる」旨を示すだけでよく、
 * 自分でリロードやSWの入れ替えを行う必要はない。
 */
export async function checkForUpdate(): Promise<UpdateCheckResult> {
  if (!('serviceWorker' in navigator)) return 'unsupported'
  const reg = await navigator.serviceWorker.getRegistration()
  if (!reg) return 'unsupported'
  try {
    await reg.update()
  } catch {
    return 'error'
  }
  return reg.installing || reg.waiting ? 'updating' : 'up-to-date'
}
