// 作品一覧画面(`/library`)の表示内容(絞り込み・並び替え・開いているフォルダ)と
// URLのクエリ文字列の相互変換。URLを共有・ブックマークしたり、ブラウザの
// 戻る/進むで直前の表示に戻れるようにするため。
//
// カードサイズ・選択中の作品・スクロール位置は「何を表示しているか」ではなく
// 見え方の好みや一時的な状態なので、URLには含めない。

import type { GroupSortKey } from './libraryGroups'
import { mergeLegacyFilters } from './searchQuery'
import type { SortKey, SortOrder } from './types'

export interface LibraryUrlState {
  dir: string
  /** 検索語(`title:`・`tag:`・`author:`等の書き方は`searchQuery.ts`)。 */
  query: string
  /** 取得元のホスト名。`null`なら取得元で絞り込まない。 */
  sourceHost: string | null
  /** ライブラリ直下の、ユーザーが作ったフォルダの名前。取得元とは同時に選べない。 */
  folder: string | null
  /** `folder`の中を、作者ごとにまとめて並べるか(取得元の中のまとめ方は、サーバーが決める)。 */
  byAuthor: boolean
  /** 開いているフォルダのキー(空文字は「その他」のフォルダ)。`null`ならフォルダを開いていない。 */
  groupKey: string | null
  sortKey: SortKey
  sortOrder: SortOrder
  groupSort: GroupSortKey
}

/** URLに何も指定が無いときの表示(既定値の項目はURLから省く)。 */
export const DEFAULT_LIBRARY_URL_STATE: LibraryUrlState = {
  dir: 'output',
  query: '',
  sourceHost: null,
  folder: null,
  byAuthor: false,
  groupKey: null,
  sortKey: 'title',
  sortOrder: 'asc',
  groupSort: 'name',
}

const KIND_VALUES = ['manga', 'illustration', 'video'] as const
const SORT_KEYS = ['title', 'author', 'pageCount', 'path', 'publishedAt', 'rating', 'relevance'] as const
const SORT_ORDERS = ['asc', 'desc'] as const
const GROUP_SORT_KEYS = ['name', 'count', 'latest'] as const

/** 手で書き換えられたURLの不正な値は既定値として扱う。 */
function oneOf<T extends string, F extends T | null>(value: string | null, allowed: readonly T[], fallback: F): T | F {
  return value !== null && (allowed as readonly string[]).includes(value) ? (value as T) : fallback
}

/**
 * 絞り込みを解除するリンクの`state`。条件無しの`/library`へのリンクは、普通は直前の表示を
 * 続けるため、解除のつもりで押したことを伝える。
 */
export const CLEAR_CONDITIONS = { clearConditions: true }

/** 表示内容をクエリ文字列(先頭の`?`無し)にする。既定値の項目は省く。 */
export function toLibrarySearch(state: LibraryUrlState): string {
  const d = DEFAULT_LIBRARY_URL_STATE
  const params = new URLSearchParams()
  if (state.dir !== d.dir) params.set('dir', state.dir)
  if (state.query.trim()) params.set('q', state.query)
  if (state.folder) {
    params.set('folder', state.folder)
    if (state.byAuthor) params.set('by', 'author')
  } else if (state.sourceHost) params.set('source', state.sourceHost)
  if (state.folder || state.sourceHost) {
    if (state.groupKey !== null) params.set('group', state.groupKey)
    if (state.groupSort !== d.groupSort) params.set('gsort', state.groupSort)
  }
  if (state.sortKey !== d.sortKey) params.set('sort', state.sortKey)
  if (state.sortOrder !== d.sortOrder) params.set('order', state.sortOrder)
  return params.toString()
}

/** クエリ文字列(先頭の`?`はあっても無くてもよい)から表示内容を読み取る。 */
export function parseLibrarySearch(search: string): LibraryUrlState {
  const d = DEFAULT_LIBRARY_URL_STATE
  const params = new URLSearchParams(search)
  const folder = params.get('folder') || null
  const sourceHost = folder ? null : params.get('source') || null
  // 以前は別々の欄だったタグ検索(`tag`)・フォルダの作者名での絞り込み(`gq`)の
  // URLも開けるよう、検索語に書き足す。
  const legacyTags = [...new Set(params.getAll('tag').map((tag) => tag.trim()))]
  const legacyAuthor = sourceHost ? (params.get('gq') ?? '') : ''
  // 以前の種別の選択欄(`kind`)も検索語の`is:`に書き換える。読書状況の選択欄(`progress`)は
  // 廃止したため無視する。
  const legacyKind = oneOf(params.get('kind'), KIND_VALUES, null)
  // 作者・クリエイターのまとまりは、取得元かフォルダの中にしか無い。
  const groupKey = sourceHost || folder ? params.get('group') : null
  const query = mergeLegacyFilters(params.get('q') ?? '', legacyTags, legacyAuthor)
  return {
    dir: params.get('dir') || d.dir,
    query: legacyKind ? [query.trim(), `is:${legacyKind}`].filter(Boolean).join(' ') : query,
    sourceHost,
    folder,
    // 作者を開いているなら、まとめて並べた中から選んでいる。
    byAuthor: folder !== null && (params.get('by') === 'author' || groupKey !== null),
    groupKey,
    sortKey: oneOf(params.get('sort'), SORT_KEYS, d.sortKey),
    sortOrder: oneOf(params.get('order'), SORT_ORDERS, d.sortOrder),
    groupSort: oneOf(params.get('gsort'), GROUP_SORT_KEYS, d.groupSort),
  }
}

/** 作品一覧画面へのリンク先。 */
export function libraryHref(state: LibraryUrlState): string {
  const search = toLibrarySearch(state)
  return search ? `/library?${search}` : '/library'
}

/**
 * 2つのクエリ文字列の違いが検索欄の文字だけか。
 * 入力のたびに履歴が積まれて、戻るボタンで1文字ずつ戻ることにならないよう、
 * その場合は履歴を置き換える。
 */
export function differsOnlyInTextQuery(a: string, b: string): boolean {
  const strip = (search: string) => {
    const params = new URLSearchParams(search)
    params.delete('q')
    return params.toString()
  }
  return strip(a) === strip(b)
}
