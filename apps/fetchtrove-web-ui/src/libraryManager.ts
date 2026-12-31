// 作品一覧画面(検索フォルダ/フィルタ/一覧データ/スクロール位置)の状態を
// LibraryPage コンポーネントの外に持つモジュール単位のストア。
// downloadManager.ts / scrapeManager.ts と同じ理由: ビューアからEscapeで
// 戻る等でこのページが一度アンマウントされても、再スキャンやスクロール
// 位置のリセットが起きないようにする。
//
// 検索・取得元/進捗絞り込み・並び替えはサーバー側で行う
// (`GET /api/library`)。`entries`は「取得済みページの累積」であり、
// フィルタ/ソート条件が変わるたびに空にして1ページ目から取り直す。
// スクロールで取得済み範囲の終端に近づいたら`loadMore`で次ページを追記する
// (`VirtualizedGrid.tsx`の無限スクロール)。
//
// 取得元を選んだとき、その取得元をフォルダにまとめる設定(管理画面のプラグイン
// 設定、またはプラグインの宣言)なら、作品の代わりにクリエイター・作者ごとの
// フォルダ(`groups`)を表示し、フォルダを開くとその作品だけを表示する。

import * as api from './api'
import { createStore } from './createStore'
import type { GroupSortKey } from './libraryGroups'
import { libraryHref, type LibraryUrlState } from './libraryUrl'
import { buildNameIndex, toggleTagTerm, type IndexedName } from './searchQuery'
import type {
  CardSize,
  LibraryFolder,
  LibraryGroup,
  LibraryGroupsResult,
  WorkEntry,
  SearchFavorite,
  SortKey,
  SortOrder,
  SourceGroup,
} from './types'

export type { GroupSortKey, SortKey, SortOrder }


/** 1回のフェッチ件数。画面に何件表示されるか(画面幅・カードサイズ)とは
 * 独立した、通信のチャンクサイズ(サーバー既定値と合わせている)。 */
const LIBRARY_PAGE_SIZE = 150

export interface LibraryState {
  dir: string
  /** 取得済みページの累積。 */
  entries: WorkEntry[]
  /** 現在の絞り込み条件に一致する総件数。 */
  total: number
  /** まだ取得していない残りページがあるか。 */
  hasMore: boolean
  /** 初回表示・フォルダ切替・フィルタ/ソート変更時のロード。 */
  loading: boolean
  /** 無限スクロールによる追加ページのロード(`loading`とは別管理)。 */
  loadingMore: boolean
  error: string | null
  /** 検索語(`title:`・`tag:`・`author:`等の書き方は`searchQuery.ts`)。 */
  query: string
  sortKey: SortKey
  sortOrder: SortOrder
  /** 一度でもスキャンを実行したか。再マウント時に自動再スキャンしないため。 */
  scanned: boolean
  /** 保存した検索(作品一覧の検索条件に名前を付けたもの)。 */
  favorites: SearchFavorite[]
  /** カードクリックで選択中の作品(右側にメタデータを表示する)。パスがnullなら非表示。 */
  selectedPath: string | null
  /** 一覧のカードサイズ(サムネイル表示の大きさ)。 */
  cardSize: CardSize
  /** サーバーが許可しているライブラリルート一覧(フォルダ選択セレクトボックス用)。 */
  roots: string[]
  /** サイドバーの取得元グループ子メニューから絞り込む対象。nullなら未絞り込み。 */
  sourceGroupFilter: SourceGroup | null
  /** サイドバーから選んだ、ユーザーが作ったフォルダ。取得元とは同時に選べない。 */
  folderFilter: string | null
  /** フォルダの中を、作者ごとにまとめて並べるか。すべてのフォルダに共通。 */
  groupByAuthor: boolean
  /** 検索欄の`tag:`の補完候補(現在のフォルダ全体、`entries`とは独立。作品数付き)。 */
  tags: IndexedName[]
  /** 検索欄の`author:`の補完候補(`tags`と同じく現在のフォルダ全体)。 */
  authors: IndexedName[]
  /** 検索欄の`source:`の補完候補(現在のフォルダにある作品の取得元)。 */
  sources: SourceGroup[]
  /** 選んだ取得元のまとめ方。まとめない(取得元を選んでいない)なら`null`。 */
  grouping: LibraryGroupsResult['grouping']
  /** 選んだ取得元の作品をまとめたフォルダ(検索語・種別の絞り込み済み)。 */
  groups: LibraryGroup[]
  /** フォルダ一覧を読み込み中か(取得元を選んだ直後に、作品一覧を一瞬出さないため)。 */
  groupsLoading: boolean
  /** 開いているフォルダ。`null`ならフォルダの一覧を表示する。 */
  groupFilter: LibraryGroup | null
  groupSort: GroupSortKey
}

const GROUP_BY_AUTHOR_KEY = 'fetchtrove-folder-by-author'

function loadGroupByAuthor(): boolean {
  try {
    return localStorage.getItem(GROUP_BY_AUTHOR_KEY) === 'true'
  } catch {
    return false
  }
}

const { useStore, getState, setState } = createStore<LibraryState>({
  dir: 'output',
  entries: [],
  total: 0,
  hasMore: false,
  loading: false,
  loadingMore: false,
  error: null,
  query: '',
  sortKey: 'title',
  sortOrder: 'asc',
  scanned: false,
  favorites: [],
  selectedPath: null,
  cardSize: 'medium',
  roots: [],
  sourceGroupFilter: null,
  folderFilter: null,
  groupByAuthor: loadGroupByAuthor(),
  tags: [],
  authors: [],
  sources: [],
  grouping: null,
  groups: [],
  groupsLoading: false,
  groupFilter: null,
  groupSort: 'name',
})

export const useLibraryState = useStore

// スクロール位置は描画には使わず、再マウント時の復元にしか使わない
// (`VirtualizedGrid.tsx`がマウント時に一度読んで、以後はスクロール
// イベントのたびに書き込むだけ)。以前はこれもリアクティブなストアの
// 一部だったため、スクロールのたびに`useLibraryState()`の購読者
// (`LibraryPage`/`Sidebar`)全体が毎フレーム再レンダリングされていた。
// 描画に使わない値なのでストアの外(モジュール変数)に出し、購読も
// 通知も発生しないようにする。
let scrollTopValue = 0

/** マウント時にスクロール位置を一度だけ復元する用途。購読は不要なので直接読む。 */
export function getScrollTop(): number {
  return scrollTopValue
}

/** スクロールのたびに呼ばれる。リアクティブなストアを経由しないため、
 * これ自体は何のコンポーネントの再レンダリングも引き起こさない。 */
export function setScrollTop(scrollTop: number) {
  scrollTopValue = scrollTop
}

// フォルダ一覧のスクロール位置(作品一覧とは別に覚えておき、フォルダを開いて
// 戻ったときに元の位置へ戻す)。
let groupScrollTopValue = 0

export function getGroupScrollTop(): number {
  return groupScrollTopValue
}

export function setGroupScrollTop(scrollTop: number) {
  groupScrollTopValue = scrollTop
}

function currentListParams(dir: string, offset: number): api.ListLibraryParams {
  const state = getState()
  return {
    dir,
    q: state.query.trim() || undefined,
    sourceHost: state.sourceGroupFilter?.host ?? null,
    folder: state.folderFilter,
    group: state.groupFilter?.key ?? null,
    sort: state.sortKey,
    order: state.sortOrder,
    offset,
    limit: LIBRARY_PAGE_SIZE,
  }
}

// 条件変更(フォルダ切替・フィルタ・ソート)による1ページ目からの取り直しと、
// 無限スクロールによる追加ページ取得の両方をこれ経由で行う。片方が進行中に
// もう片方が呼ばれたら(フィルタを素早く変えた場合等)、直前のリクエストを
// `AbortController`で取り消して常に最後の要求だけが反映されるようにする。
let currentFetchAbort: AbortController | null = null

function fetchPage(dir: string, options: { append: boolean }) {
  currentFetchAbort?.abort()
  const controller = new AbortController()
  currentFetchAbort = controller

  const offset = options.append ? getState().entries.length : 0
  if (options.append) {
    setState({ loadingMore: true, error: null })
  } else {
    // 続きの読み込みを中止した場合、中止した側は状態を戻さないため、ここで戻す。
    setState({ loading: true, loadingMore: false, error: null, scanned: true, dir })
  }

  api
    .listLibrary(currentListParams(dir, offset), controller.signal)
    .then((result) => {
      const entries = options.append ? [...getState().entries, ...result.items] : result.items
      setState({ entries, total: result.total, hasMore: entries.length < result.total })
    })
    .catch((e) => {
      if (controller.signal.aborted) return
      // 絞り込んだフォルダが、外されたか改名されている。前の一覧を、その中身のように見せない。
      const isMissing = getState().folderFilter !== null && (e as { status?: number }).status === 404
      setState({ error: (e as Error).message, ...(isMissing ? { entries: [], total: 0, hasMore: false } : {}) })
    })
    .finally(() => {
      if (controller.signal.aborted) return
      setState(options.append ? { loadingMore: false } : { loading: false })
    })
}

let currentGroupsAbort: AbortController | null = null

/** 作品の代わりに、作者・クリエイターごとのまとまりを並べる対象を選んでいるか(取得元に
 * まとめ方の設定が無ければ、`grouping`は`null`のままになる)。 */
export function isGrouped(state: LibraryState): boolean {
  return state.sourceGroupFilter !== null || (state.folderFilter !== null && state.groupByAuthor)
}

/** 選んだ取得元・フォルダの、作者・クリエイターごとのまとまりを取り直す(どちらも選んで
 * いなければ空にする)。 */
function loadGroups() {
  currentGroupsAbort?.abort()
  const state = getState()
  const sourceHost = state.sourceGroupFilter?.host ?? null
  const folder = state.folderFilter
  if (!isGrouped(state)) {
    setState({ grouping: null, groups: [], groupsLoading: false })
    return
  }
  const controller = new AbortController()
  currentGroupsAbort = controller
  setState({ groupsLoading: true })
  api
    .listLibraryGroups(
      {
        dir: state.dir,
        sourceHost,
        folder,
        q: state.query.trim() || undefined,
      },
      controller.signal,
    )
    .then(({ grouping, groups }) => {
      // URLから開いたフォルダ(`applyLibraryUrlState`)は作品数・アイコン等を
      // 持たないため、一覧に同じフォルダがあればそちらに差し替える。
      const opened = getState().groupFilter
      const groupFilter = (opened && groups.find((g) => g.key === opened.key)) ?? opened
      setState({ grouping, groups, groupFilter })
    })
    .catch((e) => {
      if (controller.signal.aborted) return
      setState({ grouping: null, groups: [], error: (e as Error).message })
    })
    .finally(() => {
      if (controller.signal.aborted) return
      setState({ groupsLoading: false })
    })
}

/** 作品一覧だけを取り直す。すべての取り直しを待っている間(`invalidateEntries`)は、一覧だけ
 * 読むと残りが読まれないままになるため、すべて取り直す。 */
function refetchEntries() {
  const { dir, scanned } = getState()
  if (scanned) fetchPage(dir, { append: false })
  else rescan(dir)
}

/** 絞り込み条件が変わったときや、一部の作品が無くなったかもしれないときに、作品一覧と
 * フォルダ一覧を取り直す。取り直せなければ、今の一覧を残す。 */
export function refetch() {
  const { scanned } = getState()
  refetchEntries()
  if (scanned) loadGroups()
}

/** フォルダを開いて、その作品だけを表示する。 */
export function openGroup(group: LibraryGroup) {
  setState({ groupFilter: group, selectedPath: null })
  setScrollTop(0)
  refetchEntries()
}

/** 現在の表示内容をURLに書き出す形にする。 */
export function libraryUrlState(state: LibraryState): LibraryUrlState {
  return {
    dir: state.dir,
    query: state.query,
    sourceHost: state.sourceGroupFilter?.host ?? null,
    folder: state.folderFilter,
    byAuthor: state.groupByAuthor,
    groupKey: state.groupFilter?.key ?? null,
    sortKey: state.sortKey,
    sortOrder: state.sortOrder,
    groupSort: state.groupSort,
  }
}

/**
 * サイドバーの取得元メニューのリンク先。他の絞り込みは残したまま取得元を切り替える
 * (`null`なら取得元での絞り込みを解除する)。
 */
export function sourceGroupHref(host: string | null): string {
  return libraryHref({ ...libraryUrlState(getState()), sourceHost: host, folder: null, groupKey: null })
}

/** サイドバーのフォルダのリンク先(`null`ならフォルダでの絞り込みを解除する)。 */
export function folderHref(folder: string | null): string {
  return libraryHref({ ...libraryUrlState(getState()), sourceHost: null, folder, groupKey: null })
}

/**
 * ビューアの作者名のリンク先(その作品が属する取得元の作者・クリエイターのフォルダ)。
 * 同じ作者の作品がすべて見えるよう、検索語等の絞り込みは外す。
 */
export function libraryFolderHref(folder: LibraryFolder): string {
  return libraryHref({
    ...libraryUrlState(getState()),
    sourceHost: folder.source.host,
    folder: null,
    byAuthor: false,
    groupKey: folder.key,
    query: '',
  })
}

// URLには取得元のホスト名しか無いため、表示用のラベルはプラグインの対応サイト一覧から引く。
let siteLabels: Map<string, string> | null = null

function sourceGroupFor(host: string): SourceGroup {
  const current = getState().sourceGroupFilter
  if (current?.host === host) return current
  if (!siteLabels) {
    api
      .listSites()
      .then((sites) => {
        siteLabels = new Map(sites.map((site) => [site.host, site.label]))
        const source = getState().sourceGroupFilter
        const label = source && siteLabels.get(source.host)
        if (source && label && label !== source.label) setState({ sourceGroupFilter: { ...source, label } })
      })
      .catch(() => {})
  }
  return { host, label: siteLabels?.get(host) ?? host }
}

/**
 * URLに書かれた表示内容を画面に反映する(URLを直接開いた・リンクから来た・
 * ブラウザの戻る/進むで移動した場合)。
 */
export function applyLibraryUrlState(url: LibraryUrlState) {
  const state = getState()
  const sourceGroupFilter = url.sourceHost ? sourceGroupFor(url.sourceHost) : null
  // フォルダを開いていないURLには、まとめるかどうかが書かれていない。
  const groupByAuthor = url.folder === null ? state.groupByAuthor : url.byAuthor
  const sourceChanged =
    sourceGroupFilter?.host !== state.sourceGroupFilter?.host ||
    url.folder !== state.folderFilter ||
    groupByAuthor !== state.groupByAuthor
  // フォルダの作品数・アイコン等は、フォルダ一覧を読み込んだら差し替える(`loadGroups`)。
  const groupFilter: LibraryGroup | null =
    url.groupKey === null
      ? null
      : state.groupFilter?.key === url.groupKey && !sourceChanged
        ? state.groupFilter
        : {
            key: url.groupKey,
            author: null,
            count: 0,
            thumbnailUrl: null,
            iconUrl: null,
            creatorUrl: null,
            latestAt: 0,
          }
  const groupChanged = groupFilter?.key !== state.groupFilter?.key || sourceChanged
  const dirChanged = url.dir !== state.dir
  setState({
    dir: url.dir,
    query: url.query,
    sourceGroupFilter,
    folderFilter: url.folder,
    groupByAuthor,
    groupFilter,
    sortKey: url.sortKey,
    sortOrder: url.sortOrder,
    groupSort: url.groupSort,
    ...(sourceChanged ? { grouping: null, groups: [] } : {}),
    ...(groupChanged ? { selectedPath: null } : {}),
  })
  if (groupChanged) setScrollTop(0)
  if (sourceChanged) setGroupScrollTop(0)
  refetch()
  // まだ読み込んでいなければ、`refetch`が候補も取り直す。
  if (dirChanged && state.scanned) loadFacets(url.dir)
}

/** 開いているフォルダを閉じて、フォルダの一覧に戻る。 */
export function closeGroup() {
  setState({ groupFilter: null, selectedPath: null })
  refetchEntries()
}

export function setGroupSort(groupSort: GroupSortKey) {
  setState({ groupSort })
}

/**
 * 索引の内容をそのまま返す高速パスで1ページ目から取り直し、タグ・取得元
 * グループの候補一覧(facets)も合わせて取得する。外部でのファイル追加/
 * 削除/上書きは自動検知しない(実際にファイルをstatして最新化する「一覧の
 * DB更新」は管理者専用ページ`AdminLibraryRescanPage`から行う)。
 */
export function rescan(targetDir: string) {
  // 別のフォルダでは、開いていた作者・クリエイターのフォルダは無いかもしれない。
  if (targetDir !== getState().dir) setState({ groupFilter: null })
  fetchPage(targetDir, { append: false })
  loadFacets(targetDir)
  loadGroups()
}

/** 初回マウント時だけ呼ぶ。既にスキャン済みなら何もしない。 */
export function scanIfNeeded() {
  if (!getState().scanned) rescan(getState().dir)
}

/** 次に一覧を開いたとき(`scanIfNeeded`)、最初から取り直させる(ゴミ箱から復元したときなど、
 * どの作品がどこに入るか分からない変更の後に呼ぶ)。絞り込みと並び替えは残す。開いている画面は、
 * `scanned`が変わったのを見て取り直す。 */
export function invalidateEntries() {
  currentFetchAbort?.abort()
  currentGroupsAbort?.abort()
  setState({
    entries: [],
    total: 0,
    hasMore: false,
    // 取り直すまでの間に、「作品が見つかりません」と一瞬出さない。
    loading: true,
    loadingMore: false,
    error: null,
    scanned: false,
    groups: [],
    groupsLoading: isGrouped(getState()),
  })
}

/** スクロールが取得済み範囲の終端に近づいたら`VirtualizedGrid`から呼ばれる。
 * 既に全件取得済み、または読み込み中なら何もしない。 */
export function loadMore() {
  const state = getState()
  if (!state.hasMore || state.loading || state.loadingMore) return
  fetchPage(state.dir, { append: true })
}

export function loadFavorites() {
  api
    .listFavorites()
    .then((favorites) => setState({ favorites }))
    .catch((e) => setState({ error: (e as Error).message }))
}

export function loadLibraryRoots() {
  api
    .listLibraryRoots()
    .then((roots) => setState({ roots }))
    .catch((e) => setState({ error: (e as Error).message }))
}

/** 検索欄の`tag:`・`author:`・`source:`のオートコンプリート候補。一覧本体がページングで全件を保持
 * しなくなったため、フォルダを開く/切り替えるたびに別途取る(サイドバーの
 * 取得元メニューはスキャンを待たずに出すため、こちらではなく
 * `api.listSites`(プラグインの対応サイト)を使う)。 */
export function loadFacets(dir: string) {
  api
    .listLibraryFacets(dir)
    // 入力のたびに正規化し直さないよう、受け取った時に1回だけ候補用の形にしておく。
    .then(({ tags, authors, sourceGroups }) =>
      setState({ tags: buildNameIndex(tags), authors: buildNameIndex(authors), sources: sourceGroups }),
    )
    .catch((e) => setState({ error: (e as Error).message }))
}

export function setDir(dir: string) {
  setState({ dir })
}

export function setQuery(query: string) {
  if (query === getState().query) return
  setState({ query })
  refetch()
}

/** 作品のタグをクリックしたとき。そのタグの`tag:`の語を検索語に足す(既にあれば外す)。 */
export function toggleTagSearch(tag: string) {
  setQuery(toggleTagTerm(getState().query, tag))
}

/** サイドバーの取得元グループ子メニューや、絞り込み解除ボタンから呼ぶ。 */
export function setSourceGroupFilter(sourceGroupFilter: SourceGroup | null) {
  narrowTo({ sourceGroupFilter, folderFilter: null })
}

/** ユーザーが作ったフォルダに絞り込む(`null`なら解除する)。 */
export function setFolderFilter(folderFilter: string | null) {
  narrowTo({ sourceGroupFilter: null, folderFilter })
}

/** フォルダ`folder`を開いているなら閉じる(サイドバーから外したときなど)。 */
export function closeFolder(folder: string) {
  if (getState().folderFilter === folder) setFolderFilter(null)
}

/** フォルダの中を作者ごとにまとめるかを切り替え、次に開いたときのために保存する。 */
export function setGroupByAuthor(groupByAuthor: boolean) {
  try {
    localStorage.setItem(GROUP_BY_AUTHOR_KEY, String(groupByAuthor))
  } catch {
    // 保存できなくても、開いている間は切り替えられる。
  }
  setScrollTop(0)
  narrowTo({ groupByAuthor })
}

function narrowTo(target: Partial<Pick<LibraryState, 'sourceGroupFilter' | 'folderFilter' | 'groupByAuthor'>>) {
  setState({ ...target, groupFilter: null, grouping: null, groups: [], selectedPath: null })
  setGroupScrollTop(0)
  refetch()
}

export function setSortKey(sortKey: SortKey) {
  setState({ sortKey })
  refetchEntries()
}

export function setSortOrder(sortOrder: SortOrder) {
  setState({ sortOrder })
  refetchEntries()
}

/** 現在のフォルダ/検索語/並び替えを名前を付けて保存する。
 * 呼び出し元(LibraryPage)はfire-and-forgetで呼ぶので、失敗時のバナー
 * 表示までここで完結させ、保存できたかだけを返す。 */
export async function saveCurrentAsFavorite(name: string): Promise<boolean> {
  try {
    const fav = await api.createFavorite({
      name,
      dir: getState().dir,
      // 以前はタグを別欄で保存していた。今は検索語にすべて含める。
      titleQuery: getState().query,
      tagFilters: [],
      sortKey: getState().sortKey,
      sortOrder: getState().sortOrder,
    })
    setState({ favorites: [...getState().favorites, fav] })
    return true
  } catch (e) {
    setState({ error: (e as Error).message })
    return false
  }
}

/** 保存した検索の画面から呼ぶ。失敗時は例外を投げる(画面側で表示する)。 */
export async function reloadFavorites() {
  setState({ favorites: await api.listFavorites() })
}

/** 失敗時は例外を投げる(画面側で表示する)。 */
export async function renameFavorite(id: string, name: string) {
  const renamed = await api.renameFavorite(id, name)
  setState({ favorites: getState().favorites.map((f) => (f.id === id ? renamed : f)) })
}

/** 失敗時は例外を投げる(画面側で表示する)。 */
export async function deleteFavorite(id: string) {
  await api.deleteFavorite(id)
  setState({ favorites: getState().favorites.filter((f) => f.id !== id) })
}

/** カードをクリックした時に呼ぶ。右側にその作品のメタデータ表示エリアを開く。 */
export function selectEntry(path: string) {
  setState({ selectedPath: path })
}

export function clearSelection() {
  setState({ selectedPath: null })
}

export function setCardSize(cardSize: CardSize) {
  setState({ cardSize })
}

/** ページを足した・編集した作品の表示を更新する。一覧は取り直さず、スクロール位置と読み込み済みの
 * 範囲を保つ。 */
export function applyAppendedFiles(
  path: string,
  { pageCount, thumbnailChanged }: Pick<api.AppendedFiles, 'pageCount' | 'thumbnailChanged'>,
) {
  // サムネイルはブラウザにキャッシュされるため、変わったときはURLを変えて取り直す。
  const thumbnailUrl = `/api/library/thumbnail?path=${encodeURIComponent(path)}&v=${Date.now()}`
  setState({
    entries: getState().entries.map((e) =>
      e.path === path ? { ...e, pageCount, ...(thumbnailChanged ? { thumbnailUrl } : {}) } : e,
    ),
  })
}

/** シリーズを設定した(`series`が空なら消した)作品の表示を更新する。一覧は取り直さない。 */
export function applySeries(series: string, works: { path: string; number: string }[]) {
  const numbers = new Map(works.map((w) => [w.path, w.number]))
  setState({
    entries: getState().entries.map((e) => {
      const number = numbers.get(e.path)
      return number === undefined ? e : { ...e, series: series || null, seriesNumber: (series && number) || null }
    }),
  })
}

/** ゴミ箱へ移した作品を一覧から取り除く。一覧は取り直さず、スクロール位置と読み込み済みの
 * 範囲を保つ。 */
export function removeEntries(paths: string[]) {
  const removed = new Set(paths)
  const { dir, entries, total, hasMore, loading, loadingMore, groupFilter, scanned } = getState()
  // すべての取り直しを待っているなら(`invalidateEntries`)、そこで反映される。
  if (!scanned) return
  const rest = entries.filter((e) => !removed.has(e.path))
  setState({ entries: rest, total: total - (entries.length - rest.length) })
  if (loading) {
    // 読み込み中の一覧は取り除く前の内容かもしれないため、読み込み直す。
    fetchPage(dir, { append: false })
  } else if (loadingMore || (rest.length === 0 && hasMore)) {
    // 続きの位置は読み込み済みの件数で決まるため、減った件数で読み込み直す。すべて無くなると
    // 一覧の表示ごと消え、スクロールでは続きを読み込めないため、ここで読み込む。
    fetchPage(dir, { append: true })
  }
  // 開いているフォルダの作品数も変わる(すべて無くなれば、フォルダ自体が無くなる)。
  if (groupFilter) loadGroups()
}

/** 作品のレーティングを設定する(0で未評価に戻す)。即座に一覧へ反映しつつ保存する。
 * 保存に失敗した場合は表示上の評価を元の値へ戻す(そのままだとリロード
 * するまで「保存できていない」ことに気づけない)。
 * ★評価順に並び替え中でも、この場では再ソート/再取得はしない(頻繁な
 * クリック操作のたびにサーバー往復させるとUXを損なうため。最新の並び順は
 * 次回の一覧再取得で反映される)。 */
export function setEntryRating(path: string, rating: number) {
  const previous = getState().entries.find((e) => e.path === path)?.rating
  setState({ entries: getState().entries.map((e) => (e.path === path ? { ...e, rating } : e)) })
  api.setRating(path, rating).catch((e) => {
    setState({
      error: (e as Error).message,
      entries: getState().entries.map((entry) =>
        entry.path === path ? { ...entry, rating: previous ?? entry.rating } : entry,
      ),
    })
  })
}
