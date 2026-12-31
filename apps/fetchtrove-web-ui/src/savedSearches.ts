// 「保存した検索」(作品一覧の検索条件に名前を付けて保存したもの)を
// 専用画面で探す・開くための純粋関数。

import { jaCollator } from './collator'
import { DEFAULT_LIBRARY_URL_STATE, type LibraryUrlState } from './libraryUrl'
import { mergeLegacyFilters } from './searchQuery'
import type { SearchFavorite } from './types'

export type SavedSearchSort = 'newest' | 'oldest' | 'name'

/** 保存した検索の検索語(以前は別欄だったタグも検索語に書き足したもの)。 */
export function savedSearchQuery(fav: SearchFavorite): string {
  return mergeLegacyFilters(fav.titleQuery, fav.tagFilters)
}

/**
 * 保存した検索を開いたときの作品一覧の表示内容。保存していない絞り込み
 * (取得元)は、開く前の状態を引き継がず既定値に戻す
 * (開くたびに結果が変わらないように)。
 */
export function savedSearchUrlState(fav: SearchFavorite): LibraryUrlState {
  return {
    ...DEFAULT_LIBRARY_URL_STATE,
    dir: fav.dir,
    query: savedSearchQuery(fav),
    sortKey: fav.sortKey,
    sortOrder: fav.sortOrder,
  }
}

/** 名前・検索語のどちらかに絞り込み語を含むものを、指定の順に並べる。 */
export function filterSavedSearches(
  favorites: readonly SearchFavorite[],
  filter: string,
  sort: SavedSearchSort,
): SearchFavorite[] {
  const needle = filter.trim().toLowerCase()
  const matched = needle
    ? favorites.filter(
        (fav) => fav.name.toLowerCase().includes(needle) || savedSearchQuery(fav).toLowerCase().includes(needle),
      )
    : [...favorites]
  switch (sort) {
    case 'newest':
      // 保存日時は秒単位で同じになりうる。サーバーは保存順に返すため、
      // 逆順にしてから(安定ソートで)並べ、同じ秒の中でも後に保存したものを先にする。
      return matched.reverse().sort((a, b) => b.createdAt - a.createdAt)
    case 'oldest':
      return matched.sort((a, b) => a.createdAt - b.createdAt)
    case 'name':
      return matched.sort((a, b) => jaCollator.compare(a.name, b.name))
  }
}
