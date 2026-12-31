import { PluginConflictError } from './api'
import type { InstalledPlugin } from './types'

/** プラグインを導入・削除したときに`window`へ送るイベント(サイドバーの取得元を更新する)。 */
export const PLUGINS_CHANGED_EVENT = 'fetchtrove-plugins-changed'

/**
 * プラグインを導入する。別の導入元の同じ名前のプラグインがあれば、置き換えてよいかを
 * `confirm`で確かめてからやり直す。断られたら`null`。
 */
export async function installWithConfirm(
  install: (replace: boolean) => Promise<InstalledPlugin>,
  confirm: (message: string) => boolean,
): Promise<InstalledPlugin | null> {
  try {
    return await install(false)
  } catch (e) {
    if (!(e instanceof PluginConflictError)) throw e
    if (!confirm(`${e.message}。置き換えますか?`)) return null
    return install(true)
  }
}

/**
 * `assets`を1つずつ導入し、結果を知らせる文にする。途中で失敗しても残りは続け、最後にまとめて
 * 例外にする。すべて断られたら`null`。
 */
export async function installEach(
  assets: string[],
  install: (asset: string, replace: boolean) => Promise<InstalledPlugin>,
  confirm: (message: string) => boolean,
): Promise<string | null> {
  const installed: string[] = []
  const failed: string[] = []
  for (const asset of assets) {
    try {
      const plugin = await installWithConfirm((replace) => install(asset, replace), confirm)
      if (plugin) installed.push(`${plugin.name}${plugin.version ? ` ${plugin.version}` : ''}`)
    } catch (e) {
      failed.push(assets.length > 1 ? `${asset}: ${(e as Error).message}` : (e as Error).message)
    }
  }
  const done = installed.length > 0 ? `${installed.join('、')} を導入しました。すぐに使えます。` : null
  if (failed.length === 0) return done
  throw new Error([done, ...failed].filter(Boolean).join('\n'))
}
