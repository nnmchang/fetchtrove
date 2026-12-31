import type { LibraryGroupingSetting, PluginInfo } from '../../types'

const SHORT_LABELS: Record<LibraryGroupingSetting, string> = {
  none: '分けない',
  creator: 'クリエイター別',
  author: '作者名でまとめる',
}

/** 個別の設定が無いときの、フォルダ分けの方法。 */
export function defaultGrouping(plugin: PluginInfo): LibraryGroupingSetting {
  return plugin.creatorPage ? 'creator' : 'none'
}

/** 表に出す、今のフォルダ分け。 */
export function groupingSummary(plugin: PluginInfo): string {
  return plugin.libraryGrouping === null
    ? `既定(${SHORT_LABELS[defaultGrouping(plugin)]})`
    : SHORT_LABELS[plugin.libraryGrouping]
}
