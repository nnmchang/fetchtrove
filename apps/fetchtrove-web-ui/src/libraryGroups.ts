// 一覧の作者・クリエイターのフォルダ(`GET /api/library/groups`)の表示名と並び順。

import { jaCollator } from './collator'
import type { LibraryGroup, LibraryGroupsResult } from './types'

/** フォルダの並び順(名前順・作品数の多い順・新しい作品のある順)。 */
export type GroupSortKey = 'name' | 'count' | 'latest'

export type Grouping = NonNullable<LibraryGroupsResult['grouping']>

/** フォルダの表示名(作者名。分からなければクリエイターのページのパス)。 */
export function groupLabel(group: LibraryGroup, grouping: Grouping | null): string {
  if (group.key === '') return grouping === 'creator' ? 'クリエイター不明' : '作者不明'
  return group.author ?? group.key
}

/** クリエイター別のフォルダの補足(`alpha/user/123`のようなクリエイターのページの
 * パス。同じ名前でも配信元のサービスが違うフォルダを見分けるため)。 */
export function groupDetail(group: LibraryGroup, grouping: Grouping | null): string | null {
  if (grouping !== 'creator' || group.key === '') return null
  return group.key.replace(/^\//, '')
}

/** フォルダ一覧を`groupSort`の順に並べたもの。 */
export function sortGroups(groups: LibraryGroup[], groupSort: GroupSortKey): LibraryGroup[] {
  const byName = (a: LibraryGroup, b: LibraryGroup) =>
    // 「その他」(キーが空)は名前順では末尾に置く。
    Number(a.key === '') - Number(b.key === '') ||
    jaCollator.compare(a.author ?? a.key, b.author ?? b.key) ||
    jaCollator.compare(a.key, b.key)
  const compare = {
    name: byName,
    count: (a: LibraryGroup, b: LibraryGroup) => b.count - a.count || byName(a, b),
    latest: (a: LibraryGroup, b: LibraryGroup) => b.latestAt - a.latestAt || byName(a, b),
  }[groupSort]
  return [...groups].sort(compare)
}
