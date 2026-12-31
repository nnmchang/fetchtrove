import { Bookmark, ChevronDown, ChevronLeft, ChevronUp, Download, FolderInput, Layers, Pencil, Plus, SlidersHorizontal, Trash2, Users } from 'lucide-react'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link, useLocation, useNavigate, useNavigationType } from 'react-router-dom'
import * as api from '../api'
import { useAuthState } from '../authManager'
import type { CardLayout } from '../components/library/cardLayout'
import CreatorLink from '../components/library/CreatorLink'
import DetailPanel, { DETAIL_PANEL_WIDTH } from '../components/library/DetailPanel'
import GroupCard from '../components/library/GroupCard'
import ImportWorkModal from '../components/library/ImportWorkModal'
import MoveToFolderModal from '../components/library/MoveToFolderModal'
import RenameFolderModal from '../components/library/RenameFolderModal'
import SearchBox from '../components/library/SearchBox'
import SeriesModal from '../components/library/SeriesModal'
import VirtualizedGrid from '../components/library/VirtualizedGrid'
import WorkCard from '../components/library/WorkCard'
import DropOverlay from '../components/ui/DropOverlay'
import ProgressBar from '../components/ui/ProgressBar'
import { useFileDrop, type DroppedFiles } from '../fileDrop'
import {
  applyLibraryUrlState,
  applySeries,
  clearSelection,
  closeFolder,
  closeGroup,
  folderHref,
  getGroupScrollTop,
  getScrollTop,
  isGrouped,
  libraryUrlState,
  loadFavorites,
  loadLibraryRoots,
  loadMore,
  openGroup,
  refetch,
  removeEntries,
  saveCurrentAsFavorite,
  scanIfNeeded,
  selectEntry,
  setCardSize,
  setFolderFilter,
  setGroupByAuthor,
  setGroupScrollTop,
  setGroupSort,
  setScrollTop,
  setSortKey,
  setSortOrder,
  setQuery,
  setSourceGroupFilter,
  useLibraryState,
  type GroupSortKey,
  type SortKey,
} from '../libraryManager'
import { groupDetail, groupLabel, sortGroups } from '../libraryGroups'
import { CLEAR_CONDITIONS, differsOnlyInTextQuery, parseLibrarySearch, toLibrarySearch } from '../libraryUrl'
import { activeTagTexts, FIELD_LABELS, parseSearchQuery, removeSearchTerm, type SearchTerm } from '../searchQuery'
import { inputStyle, selectStyle, smallButtonStyle } from '../styles'
import type { CardSize, LibraryGroup, WorkEntry } from '../types'
import { useDelayedFlag } from '../useDelayedFlag'
import { useIsMobile } from '../useIsMobile'
import { loadUserFolders, useUserFolders } from '../userFolders'
import { useConfirmLinks } from '../useConfirmLinks'
import { confirmLeave } from '../workAppendManager'
import { worksExternalDownloadMessage } from '../worksExternalDownloadMessage'

const workKey = (entry: WorkEntry) => entry.path
const groupKey = (group: LibraryGroup) => group.key
// フォルダ一覧は一度に全件を受け取るため、続きを読み込む必要は無い。
const noMoreGroups = () => {}
// 一括の処理中は続きを読み込まない(作品が減る途中で読み込むと、位置がずれて抜けるため)。
// 終わると`loadMore`に戻り、必要ならその時点で読み込まれる。
const pauseLoadMore = () => {}
// これより早く読み込みが終われば、読み込み中の表示を出さない(チラつき防止)。
const LIST_LOADING_DELAY_MS = 200

/** 作品詳細に保存していないファイルがあれば、確認してから別の作品を選ぶ。 */
const selectWork = (path: string) => {
  if (confirmLeave(path)) selectEntry(path)
}

export default function LibraryPage() {
  useConfirmLinks()
  const navigate = useNavigate()
  // 仮想スクロール中に WorkCard/GridRow が毎フレーム再レンダリングされて
  // カクつかないよう、参照を安定させておく(React.memo が効くようにする)。
  const openWork = useCallback(
    (path: string) => {
      if (confirmLeave(null)) void navigate(`/viewer?path=${encodeURIComponent(path)}`)
    },
    [navigate],
  )
  const lib = useLibraryState()
  const activeTags = useMemo(() => activeTagTexts(lib.query), [lib.query])
  const isMobile = useIsMobile()
  const { user } = useAuthState()
  // 編集(シリーズの設定・フォルダやゴミ箱への移動・外部リンクの一括ダウンロード)は、どれもタスクの権限が要る。
  const canEdit = user?.permissions.includes('tasks') ?? false
  const canSaveSearch = user?.permissions.includes('personal_library') ?? false
  const { folders: userFolders } = useUserFolders()
  const canImport = user?.permissions.includes('tasks') ?? false
  const [importing, setImporting] = useState(false)
  const [renamingFolder, setRenamingFolder] = useState<string | null>(null)
  const [droppedFiles, setDroppedFiles] = useState<DroppedFiles>()
  const [importedPaths, setImportedPaths] = useState<string[]>([])
  const [selecting, setSelecting] = useState(false)
  const [checkedPaths, setCheckedPaths] = useState<Set<string>>(() => new Set())
  const [bulkSubmitting, setBulkSubmitting] = useState(false)
  const [bulkMessage, setBulkMessage] = useState<{ text?: string; failure?: string; externalLinks?: boolean } | null>(null)
  /** シリーズを設定するダイアログで開いている作品。 */
  const [seriesWorks, setSeriesWorks] = useState<WorkEntry[] | null>(null)
  /** フォルダへ移動するダイアログで開いている作品。 */
  const [movingWorks, setMovingWorks] = useState<WorkEntry[] | null>(null)
  const toggleChecked = useCallback(
    (path: string) =>
      setCheckedPaths((current) => {
        const next = new Set(current)
        if (next.has(path)) next.delete(path)
        else next.add(path)
        return next
      }),
    [],
  )
  const renderWork = useCallback(
    (entry: WorkEntry, layout: CardLayout) => (
      <WorkCard
        entry={entry}
        onOpen={openWork}
        onSelect={selectWork}
        activeTags={activeTags}
        layout={layout}
        selecting={selecting}
        checked={checkedPaths.has(entry.path)}
        onToggleCheck={toggleChecked}
      />
    ),
    [openWork, activeTags, selecting, checkedPaths, toggleChecked],
  )
  const renderGroup = useCallback(
    (group: LibraryGroup, layout: CardLayout) => (
      <GroupCard group={group} grouping={lib.grouping} onOpen={openGroup} layout={layout} />
    ),
    [lib.grouping],
  )
  // 取得元かフォルダを選んでいて、中を作者・クリエイターごとにまとめるなら、作品の代わりに
  // まとまりを並べる(フォルダ一覧の読み込み中も、作品一覧を一瞬出さない)。
  const showGroups =
    isGrouped(lib) &&
    lib.groupFilter === null &&
    (lib.grouping !== null || lib.groupsLoading)
  const sortedGroups = useMemo(
    () => sortGroups(lib.groups, lib.groupSort),
    [lib.groups, lib.groupSort],
  )
  const openedGroupLabel = lib.groupFilter && groupLabel(lib.groupFilter, lib.grouping)
  const openedGroupDetail = lib.groupFilter && groupDetail(lib.groupFilter, lib.grouping)
  const listLoading = lib.loading || (showGroups && lib.groupsLoading)
  // 条件を変えてから結果が届くまでは前の一覧が残るため、取り直し中であることを
  // 一覧の上端の進捗バーと、前の一覧を薄くすることで示す(すぐ返る場合は出さない)。
  const showListLoading = useDelayedFlag(listLoading, LIST_LOADING_DELAY_MS)
  const countText = listLoading
    ? '読み込み中...'
    : showGroups
      ? `${lib.groups.length}フォルダ / ${lib.total}件`
      : `${lib.entries.length} / ${lib.total}件`
  // スマホ幅ではツールバー(検索/並び替え/サイズ/検索の保存)
  // が一覧の表示領域を圧迫するため、初期状態は折りたたんでおく。
  // PC幅では常に展開(このフラグ自体を見ない)。
  const [mobileExpanded, setMobileExpanded] = useState(false)
  const toolbarExpanded = !isMobile || mobileExpanded
  const [favoriteNameInput, setFavoriteNameInput] = useState('')
  // チップで一覧しなくなったため、保存できたことを一時的に知らせる。
  const [favoriteSavedName, setFavoriteSavedName] = useState<string | null>(null)
  useEffect(() => {
    if (!favoriteSavedName) return
    const timer = setTimeout(() => setFavoriteSavedName(null), 3000)
    return () => clearTimeout(timer)
  }, [favoriteSavedName])

  // 検索語は入力のたびにサーバーへ絞り込み後の一覧を取り直させる
  // ことになるため、キー入力ごとに即座にストアへ反映せず200msデバウンスする。
  // 入力欄自体の表示(`queryInput`)は即座に更新して、入力の見た目のもたつきを
  // 避ける。お気に入り適用/クリアボタン/タグのクリックなど外部から`lib.query`が
  // 変わった場合は表示側にも反映する必要があるが、それをeffectで行うと
  // コミット後にもう1回レンダリングが走ってしまうため、レンダー中に
  // 前回値との差分を見て直接補正する(Reactの「propが変わったらstateを
  // 調整する」公式パターン。前回値はrefではなくstateで持つことで、
  // レンダー中のref読み書きを避ける)。
  const [queryInput, setQueryInputState] = useState(lib.query)
  const [lastSyncedQuery, setLastSyncedQuery] = useState(lib.query)
  if (lib.query !== lastSyncedQuery) {
    setLastSyncedQuery(lib.query)
    setQueryInputState(lib.query)
  }
  const queryDebounceRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const onQueryInputChange = (value: string) => {
    setQueryInputState(value)
    if (queryDebounceRef.current) clearTimeout(queryDebounceRef.current)
    queryDebounceRef.current = setTimeout(() => setQuery(value), 200)
  }
  // タグの補完の確定・Enter・チップの×では、待たずにすぐ検索し直す。
  const commitQuery = (value: string) => {
    if (queryDebounceRef.current) clearTimeout(queryDebounceRef.current)
    setQueryInputState(value)
    setQuery(value)
  }
  // 入力中の検索語の各語(チップで表示する)。
  const queryTerms = useMemo(() => parseSearchQuery(queryInput), [queryInput])
  useEffect(() => {
    return () => {
      if (queryDebounceRef.current) clearTimeout(queryDebounceRef.current)
    }
  }, [])

  // 一覧+詳細パネルを含む領域全体の幅。詳細パネルの開閉でこの内訳(一覧側の
  // 実際の描画幅)は変わるが、この合計幅自体はウィンドウ/サイドバー幅にしか
  // 左右されないため、VirtualizedGridの列数をパネル開閉に影響されずに
  // 決めるための基準値として使う(cardLayout.tsのlayoutForColumns参照)。
  const contentAreaRef = useRef<HTMLDivElement>(null)
  const [contentAreaWidth, setContentAreaWidth] = useState(0)
  useEffect(() => {
    const el = contentAreaRef.current
    if (!el) return
    const measure = () => setContentAreaWidth(el.clientWidth)
    const observer = new ResizeObserver(measure)
    observer.observe(el)
    measure()
    // ResizeObserverだけに頼ると、環境によっては通知が遅れる/来ないことが
    // あるため(サイドバーの折りたたみ等、要素自身ではなく祖先の変化で
    // リサイズされる場合に起きやすい)、ウィンドウ全体のリサイズは`resize`
    // イベントでも直接拾い、保険をかけておく。
    window.addEventListener('resize', measure)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', measure)
    }
  }, [])

  useEffect(() => {
    document.title = '作品一覧 - FetchTrove'
  }, [])

  // 表示内容(絞り込み・並び替え・開いているフォルダ)をURLと対応させる。
  // 画面の操作でストアが変わったらURLを書き換え、URLが変わったら(URLを直接
  // 開いた・リンクから来た・戻る/進む)ストアへ反映する。どちらが変わったかは
  // 前回の値と比べて見分ける。再スキャンの判定(`scanIfNeeded`)より前に反映する
  // 必要があるため、このeffectはそれより先に置く。
  const location = useLocation()
  const navigationType = useNavigationType()
  const storeSearch = toLibrarySearch(libraryUrlState(lib))
  const clearing = (location.state as Partial<typeof CLEAR_CONDITIONS> | null)?.clearConditions === true
  const urlSearch = new URLSearchParams(location.search).toString()
  const prevStoreSearchRef = useRef<string | null>(null)
  const prevUrlSearchRef = useRef<string | null>(null)
  // 画面の操作でURLを書き換えた直後に戻る/進むと、React Routerの更新(transition)が
  // 1つにまとめられ、`urlSearch`は変わらないまま届く。前回の値との比較だけでは
  // 戻ったことに気付けず画面が取り残されるため、戻る/進むの回数も見る。
  const [popCount, setPopCount] = useState(0)
  const prevPopCountRef = useRef(popCount)
  useEffect(() => {
    const onPopState = () => setPopCount((count) => count + 1)
    window.addEventListener('popstate', onPopState)
    return () => window.removeEventListener('popstate', onPopState)
  }, [])
  useEffect(() => {
    const popped = prevPopCountRef.current !== popCount
    prevPopCountRef.current = popCount
    const prevStoreSearch = prevStoreSearchRef.current
    const urlChanged = prevUrlSearchRef.current !== urlSearch
    prevStoreSearchRef.current = storeSearch
    prevUrlSearchRef.current = urlSearch
    if (storeSearch === urlSearch) return
    if (urlChanged || popped) {
      // サイドバー等から条件無しの`/library`へ来たら、直前の表示を続ける
      // (ビューアや他の画面から戻るたびに絞り込みが外れないように)。
      // 戻る/進むで条件無しの履歴に戻ったときは、その通り条件を外す。
      if (urlSearch === '' && !clearing && navigationType !== 'POP' && !popped) {
        void navigate({ search: storeSearch }, { replace: true })
      } else {
        applyLibraryUrlState(parseLibrarySearch(urlSearch))
      }
    } else if (prevStoreSearch !== null && prevStoreSearch !== storeSearch) {
      void navigate({ search: storeSearch }, { replace: differsOnlyInTextQuery(prevStoreSearch, storeSearch) })
    }
  }, [storeSearch, urlSearch, popCount, navigationType, clearing, navigate])

  // ビューアからEscapeで戻る等、このページを再マウントしただけでは
  // 再スキャンしない(既にスキャン済みならそのデータをそのまま使う)。
  // 開いている間に取り直しが必要になったら(`invalidateEntries`)、その場で取り直す。
  useEffect(() => {
    scanIfNeeded()
  }, [lib.scanned])
  useEffect(() => {
    loadLibraryRoots()
  }, [])
  // 保存した検索の件数(専用画面へのリンクに出す)。
  useEffect(() => {
    if (canSaveSearch) loadFavorites()
  }, [canSaveSearch])

  const saveFavorite = () => {
    const name = favoriteNameInput.trim()
    if (!name) return
    // `saveCurrentAsFavorite`は内部でtry/catch済み(失敗時は`error` stateへ
    // 反映するだけ)。意図的なfire-and-forgetであることを`void`で明示する。
    void saveCurrentAsFavorite(name).then((saved) => {
      if (saved) setFavoriteSavedName(name)
    })
    setFavoriteNameInput('')
  }

  const activeFilterCount =
    parseSearchQuery(lib.query).length +
    (lib.sourceGroupFilter ? 1 : 0) +
    (lib.folderFilter !== null ? 1 : 0) +
    (lib.groupFilter ? 1 : 0)

  const selectedEntry = useMemo(
    () => (lib.selectedPath ? (lib.entries.find((e) => e.path === lib.selectedPath) ?? null) : null),
    [lib.entries, lib.selectedPath],
  )
  // スマホでは詳細パネルが固定オーバーレイ(position:fixed)で一覧の幅を
  // 消費しないため差し引かない。デスクトップでは、選択の有無に関わらず
  // 最初から領域を確保しておく(選択のたびに一覧側の列数が変わって
  // クリックした作品を見失う揺れを避けるため)。
  const reservedWidth = !isMobile ? DETAIL_PANEL_WIDTH : 0

  // 絞り込みを変えて一覧から外れた作品は、選んでいても対象にしない
  // (いま表示されている一覧から選んだものだけを処理する)。
  const checkedEntries = useMemo(
    () => (selecting ? lib.entries.filter((e) => checkedPaths.has(e.path)) : []),
    [selecting, lib.entries, checkedPaths],
  )
  const allChecked = lib.entries.length > 0 && checkedEntries.length === lib.entries.length
  const showSelectionBar = selecting && !showGroups
  const startSelecting = () => {
    // 保存していないファイルは詳細パネルにあり、編集中は表示しない。
    if (!confirmLeave(null)) return
    setSelecting(true)
    setCheckedPaths(new Set())
    setBulkMessage(null)
    // スマホでは詳細パネルが一覧を覆うため閉じておく。
    clearSelection()
  }
  const stopSelecting = () => {
    setSelecting(false)
    setCheckedPaths(new Set())
    setBulkMessage(null)
  }
  const downloadCheckedExternalLinks = async () => {
    const targets = checkedEntries
    if (targets.length === 0) return
    setBulkSubmitting(true)
    setBulkMessage(null)
    try {
      const result = await api.downloadWorksExternalLinks(targets.map((e) => e.path))
      setBulkMessage({ text: worksExternalDownloadMessage(targets.length, result), externalLinks: true })
      setCheckedPaths(new Set())
    } catch (e) {
      setBulkMessage({ failure: (e as Error).message })
    }
    setBulkSubmitting(false)
  }

  const uncheck = (paths: string[]) =>
    setCheckedPaths((current) => {
      const next = new Set(current)
      for (const path of paths) next.delete(path)
      return next
    })

  /** シリーズを設定する。ダイアログを途中で閉じても続け、結果は選択バーに出す。 */
  const saveSeries = async (series: string, works: { path: string; number: string }[]) => {
    const targets = seriesWorks ?? []
    setBulkSubmitting(true)
    setBulkMessage({ text: 'シリーズを設定しています...' })
    try {
      const results = await api.setSeries(series, works)
      const errors = new Map(results.map((r) => [r.key, r.error]))
      const saved = works.filter((w) => errors.get(w.path) === null)
      applySeries(series, saved)
      uncheck(saved.map((w) => w.path))
      // ダイアログで設定できないと出した作品は送っていないが、選択に残るので理由も出す。
      const failures = targets
        .filter((e) => errors.get(e.path) !== null)
        .map((e) => `${e.title}: ${errors.get(e.path) ?? '作品を読めません'}`)
      setBulkMessage({
        text:
          saved.length > 0
            ? series
              ? `${saved.length}件をシリーズ「${series}」に設定しました。`
              : `${saved.length}件のシリーズの設定を消しました。`
            : undefined,
        failure:
          failures.length > 0 ? [`${failures.length}件は設定できませんでした。`, ...failures].join('\n') : undefined,
      })
      setSeriesWorks(null)
    } catch (e) {
      // サーバーは接続が切れても続けるため、どこまで設定したかは取り直さないと分からない。
      refetch()
      const failure = `シリーズを設定できませんでした: ${(e as Error).message}\n一部の作品は、もう設定したか、今も設定中かもしれません。`
      setBulkMessage({ failure })
      throw new Error(failure, { cause: e })
    } finally {
      setBulkSubmitting(false)
    }
  }

  /** フォルダへ移動する。ダイアログを途中で閉じても続け、結果は選択バーに出す。 */
  const moveToFolder = async (folder: string | null) => {
    const targets = movingWorks ?? []
    setBulkSubmitting(true)
    setBulkMessage({ text: 'フォルダへ移動しています...' })
    try {
      const results = await api.moveWorks(lib.dir, folder, targets.map((e) => e.path))
      const moved = results.filter((r) => r.error === null).map((r) => r.key)
      const titles = new Map(targets.map((e) => [e.path, e.title]))
      const failures = results.filter((r) => r.error !== null).map((r) => `${titles.get(r.key) ?? r.key}: ${r.error}`)
      uncheck(moved)
      setBulkMessage({
        text:
          moved.length > 0
            ? folder === null
              ? `${moved.length}件をフォルダの外へ移動しました。`
              : `${moved.length}件を「${folder}」へ移動しました。`
            : undefined,
        failure:
          failures.length > 0 ? [`${failures.length}件は移動できませんでした。`, ...failures].join('\n') : undefined,
      })
      setMovingWorks(null)
    } catch (e) {
      // サーバーは接続が切れても続けるため、どこまで移したかは一覧を取り直さないと分からない。
      const failure = `フォルダへ移動できませんでした: ${(e as Error).message}\n一部の作品は、もう移動したか、今も移動中かもしれません。`
      setBulkMessage({ failure })
      throw new Error(failure, { cause: e })
    } finally {
      // 移した作品はパスが変わるため、失敗したときも含めて取り直す。
      refetch()
      setBulkSubmitting(false)
    }
  }

  const trashChecked = async () => {
    const targets = checkedEntries
    if (targets.length === 0) return
    if (!window.confirm(`${targets.length}件をゴミ箱へ移動しますか? ゴミ箱から復元できます。`)) return
    setBulkSubmitting(true)
    setBulkMessage({ text: 'ゴミ箱へ移動しています...' })
    try {
      const results = await api.trashWorks(targets.map((e) => e.path))
      const moved = results.filter((r) => r.error === null).map((r) => r.key)
      const titles = new Map(targets.map((e) => [e.path, e.title]))
      const failures = results.filter((r) => r.error !== null).map((r) => `${titles.get(r.key) ?? r.key}: ${r.error}`)
      removeEntries(moved)
      uncheck(moved)
      setBulkMessage({
        text: moved.length > 0 ? `${moved.length}件をゴミ箱へ移動しました。` : undefined,
        failure:
          failures.length > 0 ? [`${failures.length}件は移動できませんでした。`, ...failures].join('\n') : undefined,
      })
    } catch (e) {
      // サーバーは接続が切れても続けるため、どこまで移したかは一覧を取り直さないと分からない。
      // 選択はパスで持っているので、残っている作品だけが選択中になる。
      refetch()
      setBulkMessage({
        failure: `ゴミ箱へ移動できませんでした: ${(e as Error).message}\n一部の作品は、もう移動したか、今も移動中かもしれません。`,
      })
    }
    setBulkSubmitting(false)
  }
  const bulkDisabled = checkedEntries.length === 0 || bulkSubmitting
  // 一覧の読み込み中に作品を減らすと、続きの位置がずれるため待つ。
  const trashDisabled = bulkDisabled || listLoading || lib.loadingMore

  const hasConditions = queryInput.trim() !== '' || lib.sourceGroupFilter !== null || lib.folderFilter !== null

  const unlistOpenFolder = async () => {
    const folder = lib.folderFilter
    if (folder === null) return
    if (!window.confirm(`「${folder}」をサイドバーから外しますか? フォルダと中の作品は消えません。`)) return
    try {
      await api.unlistFolder(lib.dir, folder)
      closeFolder(folder)
    } catch (e) {
      window.alert(`サイドバーから外せませんでした: ${(e as Error).message}`)
    }
    // 他の人が先に外していたときも、サイドバーを今の状態に合わせる。
    void loadUserFolders(lib.dir)
  }

  const openImport = (dropped?: DroppedFiles) => {
    setImportedPaths([])
    setDroppedFiles(dropped)
    setImporting(true)
  }
  // ダイアログへのドロップもReactのイベントとしてここまで伝わるため、開いている間は受けない。
  const { dragging, handlers: dropHandlers } = useFileDrop(canImport && !importing, openImport)
  const importButton = canImport && (
    <button
      onClick={() => openImport()}
      title="手元の画像・動画・cbzを作品として保存します"
      style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}
    >
      <Plus size={13} />
      作品を追加
    </button>
  )
  // 編集中にすべての作品を移しても、OFFに戻せるよう残す。
  const editButton = canEdit && !showGroups && (selecting || lib.entries.length > 0) && (
    <button
      onClick={selecting ? stopSelecting : startSelecting}
      aria-pressed={selecting}
      disabled={bulkSubmitting}
      title="作品を選んで、シリーズの設定、フォルダ・ゴミ箱への移動、外部リンクのダウンロードをします"
      style={{
        ...smallButtonStyle,
        display: 'flex',
        alignItems: 'center',
        gap: 4,
        flexShrink: 0,
        opacity: bulkSubmitting ? 0.6 : 1,
        ...(selecting && {
          background: 'var(--accent-soft-bg)',
          borderColor: 'var(--accent)',
          color: 'var(--accent-soft-text)',
        }),
      }}
    >
      <Pencil size={13} />
      編集
    </button>
  )
  // スマホでは、件数とボタンを「絞り込み・並び替え」の行に出す。
  const listActions = !isMobile && (
    <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginLeft: 'auto' }}>
      <span style={{ fontSize: 13, color: 'var(--text-secondary)', whiteSpace: 'nowrap' }}>{countText}</span>
      {editButton}
      {/* 編集を切り替えたときに「編集」の位置が動かないよう、場所は残す。 */}
      {importButton && (
        <span style={{ display: 'flex', visibility: selecting ? 'hidden' : undefined }}>{importButton}</span>
      )}
    </div>
  )

  return (
    // カード一覧上でマウスをドラッグする(選択パネルを開く/仮想スクロール中の
    // 誤操作等)と、ブラウザ既定のテキスト範囲選択が発生してしまうため
    // 画面全体で無効化する。入力欄(タイトル/タグ検索等)は<input>要素自体が
    // 独自に選択可能なままなので、検索操作には影響しない。
    <div
      data-testid="library-drop-area"
      {...dropHandlers}
      style={{ position: 'relative', display: 'flex', flexDirection: 'column', height: '100%', userSelect: 'none' }}
    >
      {dragging && <DropOverlay label="ドロップして新しい作品として追加" />}
      <div style={{ padding: '12px 16px', borderBottom: '1px solid var(--border)', display: 'flex', flexDirection: 'column', gap: 8 }}>
        {isMobile && (
          // 幅が足りなければ、文字を折り返さずに右のボタンを次の行へ送る。
          <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8 }}>
          <button
            onClick={() => setMobileExpanded((v) => !v)}
            aria-expanded={mobileExpanded}
            style={{
              flex: '1 0 auto',
              maxWidth: '100%',
              display: 'flex',
              alignItems: 'center',
              gap: 8,
              padding: '6px 2px',
              border: 'none',
              background: 'transparent',
              cursor: 'pointer',
              fontSize: 13,
              color: 'var(--text)',
              textAlign: 'left',
            }}
          >
            <SlidersHorizontal size={15} />
            <span>絞り込み・並び替え</span>
            {activeFilterCount > 0 && (
              <span
                style={{
                  fontSize: 11,
                  color: 'var(--accent-soft-text)',
                  background: 'var(--accent-soft-bg)',
                  borderRadius: 10,
                  padding: '1px 7px',
                }}
              >
                {activeFilterCount}
              </span>
            )}
            <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{countText}</span>
            <span style={{ marginLeft: 'auto', display: 'flex' }}>
              {mobileExpanded ? <ChevronUp size={16} /> : <ChevronDown size={16} />}
            </span>
          </button>
          {editButton}
          {!selecting && importButton}
          </div>
        )}
        {toolbarExpanded && (
        <>
        {/* 検索条件(検索語)は左、表示設定(並び替え/サイズ)は
            右に寄せた1行にまとめる。狭い幅では折り返す。ラベルは省いて
            placeholder/aria-labelで代替し、高さを抑える。 */}
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center' }}>
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 8, alignItems: 'center', flex: '1 1 420px', minWidth: 0 }}>
            <SearchBox
              value={queryInput}
              onChange={onQueryInputChange}
              onCommit={commitQuery}
              tags={lib.tags}
              authors={lib.authors}
              sources={lib.sources}
              style={{ flex: '3 1 260px', minWidth: 0, maxWidth: 560 }}
            />
            {/* 下の「この条件を保存」の行が無いときは、ボタンだけの行を作らないようここに出す。 */}
            {!canSaveSearch && listActions}
          </div>

          <div style={{ display: 'flex', gap: 6, alignItems: 'center', marginLeft: 'auto' }}>
            {lib.folderFilter !== null && (
              <button
                onClick={() => setGroupByAuthor(!lib.groupByAuthor)}
                aria-pressed={lib.groupByAuthor}
                title="フォルダの中を、作者ごとにまとめて並べます"
                style={{
                  ...smallButtonStyle,
                  display: 'flex',
                  alignItems: 'center',
                  gap: 4,
                  flexShrink: 0,
                  ...(lib.groupByAuthor && {
                    background: 'var(--accent-soft-bg)',
                    borderColor: 'var(--accent)',
                    color: 'var(--accent-soft-text)',
                  }),
                }}
              >
                <Users size={13} />
                作者でまとめる
              </button>
            )}
            {showGroups ? (
              <>
                <select
                  aria-label="フォルダの並び替え"
                  value={lib.groupSort}
                  onChange={(e) => setGroupSort(e.target.value as GroupSortKey)}
                  style={selectStyle}
                >
                  <option value="name">名前順</option>
                  <option value="count">作品数の多い順</option>
                  <option value="latest">新しい作品のある順</option>
                </select>
              </>
            ) : (
              <>
                <select
                  aria-label="並び替え"
                  value={lib.sortKey}
                  onChange={(e) => setSortKey(e.target.value as SortKey)}
                  style={selectStyle}
                >
                  <option value="title">タイトル</option>
                  <option value="author">作者</option>
                  <option value="pageCount">ページ数</option>
                  <option value="path">ファイルパス</option>
                  <option value="publishedAt">掲載日</option>
                  <option value="rating">レーティング</option>
                  {/* 検索語が無いときはタイトル順になる(サーバー側)。 */}
                  <option value="relevance">関連度</option>
                </select>
                <button
                  onClick={() => setSortOrder(lib.sortOrder === 'asc' ? 'desc' : 'asc')}
                  disabled={lib.sortKey === 'relevance'}
                  title={lib.sortKey === 'relevance' ? '関連度順は常に関連度の高い順です' : undefined}
                  style={{ ...smallButtonStyle, flexShrink: 0 }}
                >
                  {lib.sortOrder === 'asc' ? '昇順 ↑' : '降順 ↓'}
                </button>
              </>
            )}
            <select
              aria-label="サイズ"
              value={lib.cardSize}
              onChange={(e) => setCardSize(e.target.value as CardSize)}
              style={selectStyle}
            >
              <option value="small">サイズ: 小</option>
              <option value="medium">サイズ: 中</option>
              <option value="large">サイズ: 大</option>
            </select>
          </div>
        </div>

        {hasConditions && (
        <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
          {queryTerms.map((term) => (
            <TermChip
              key={`${term.start}:${term.end}`}
              term={term}
              onRemove={() => commitQuery(removeSearchTerm(queryInput, term))}
            />
          ))}
          {lib.sourceGroupFilter && (
            <PlaceChip
              label={`取得元: ${lib.sourceGroupFilter.label}`}
              removeLabel="取得元での絞り込みを解除"
              onRemove={() => setSourceGroupFilter(null)}
            />
          )}
          {lib.folderFilter !== null && (
            <PlaceChip
              label={`フォルダ: ${lib.folderFilter}`}
              removeLabel="フォルダでの絞り込みを解除"
              onRemove={() => setFolderFilter(null)}
            />
          )}
          {lib.folderFilter !== null && canEdit && userFolders.includes(lib.folderFilter) && (
            <>
              <button onClick={() => setRenamingFolder(lib.folderFilter)} style={smallButtonStyle}>
                名前を変更
              </button>
              <button onClick={() => void unlistOpenFolder()} style={smallButtonStyle}>
                サイドバーから外す
              </button>
            </>
          )}
          <button
            onClick={() => {
              commitQuery('')
              setSourceGroupFilter(null)
            }}
            style={smallButtonStyle}
          >
            クリア
          </button>
        </div>
        )}
        {canSaveSearch && (
        <div style={{ display: 'flex', gap: 8, alignItems: 'center', flexWrap: 'wrap' }}>
          <input
            aria-label="保存する名前"
            value={favoriteNameInput}
            onChange={(e) => setFavoriteNameInput(e.target.value)}
            onKeyDown={(e) => e.key === 'Enter' && saveFavorite()}
            placeholder="現在の条件に名前を付けて保存"
            style={{ ...inputStyle, padding: '6px 10px', fontSize: 12, minWidth: 200 }}
          />
          <button
            onClick={saveFavorite}
            disabled={!favoriteNameInput.trim()}
            style={smallButtonStyle}
          >
            この条件を保存
          </button>
          {favoriteSavedName && (
            <span role="status" style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>
              「{favoriteSavedName}」を保存しました
            </span>
          )}
          <Link
            to="/library/saved-searches"
            style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 4, textDecoration: 'none' }}
          >
            <Bookmark size={13} />
            保存した検索{lib.favorites.length > 0 ? `(${lib.favorites.length})` : ''}
          </Link>
          {listActions}
        </div>
        )}
        </>
        )}
        {importedPaths.length > 0 && (
          <div role="status" style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>
            {importedPaths.length}件の作品を保存しました。{' '}
            {importedPaths.length === 1 && (
              <Link to={`/viewer?path=${encodeURIComponent(importedPaths[0])}`}>開く</Link>
            )}
          </div>
        )}
        {showSelectionBar && (
          <div
            data-testid="library-selection-bar"
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: 10,
              flexWrap: 'wrap',
              padding: '8px 10px',
              borderRadius: 8,
              background: 'var(--accent-soft-bg)',
            }}
          >
            <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13, cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={allChecked}
                onChange={() =>
                  setCheckedPaths((current) => {
                    const next = new Set(current)
                    for (const e of lib.entries) {
                      if (allChecked) next.delete(e.path)
                      else next.add(e.path)
                    }
                    return next
                  })
                }
              />
              表示中をすべて選択
            </label>
            <span data-testid="library-selection-count" style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
              {checkedEntries.length}件選択中
              {lib.entries.length < lib.total && (
                <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
                  (読み込み済みの{lib.entries.length}件から選べます)
                </span>
              )}
            </span>
            <span style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginLeft: 'auto' }}>
              <button
                onClick={() => void downloadCheckedExternalLinks()}
                disabled={bulkDisabled}
                style={{
                  ...smallButtonStyle,
                  display: 'flex',
                  alignItems: 'center',
                  gap: 4,
                  background: 'var(--accent)',
                  borderColor: 'var(--accent)',
                  color: '#fff',
                  fontWeight: 600,
                  opacity: bulkDisabled ? 0.6 : 1,
                }}
              >
                <Download size={13} />
                外部リンクをダウンロード
              </button>
              <button
                onClick={() => setSeriesWorks(checkedEntries)}
                disabled={bulkDisabled}
                style={{
                  ...smallButtonStyle,
                  display: 'flex',
                  alignItems: 'center',
                  gap: 4,
                  opacity: bulkDisabled ? 0.6 : 1,
                }}
              >
                <Layers size={13} />
                シリーズを設定
              </button>
              <button
                onClick={() => setMovingWorks(checkedEntries)}
                disabled={trashDisabled}
                style={{
                  ...smallButtonStyle,
                  display: 'flex',
                  alignItems: 'center',
                  gap: 4,
                  opacity: trashDisabled ? 0.6 : 1,
                }}
              >
                <FolderInput size={13} />
                フォルダへ移動
              </button>
              <button
                onClick={() => void trashChecked()}
                disabled={trashDisabled}
                style={{
                  ...smallButtonStyle,
                  display: 'flex',
                  alignItems: 'center',
                  gap: 4,
                  borderColor: 'var(--danger)',
                  color: 'var(--danger)',
                  fontWeight: 600,
                  opacity: trashDisabled ? 0.6 : 1,
                }}
              >
                <Trash2 size={13} />
                ゴミ箱へ移動
              </button>
              <button
                onClick={stopSelecting}
                disabled={bulkSubmitting}
                style={{ ...smallButtonStyle, opacity: bulkSubmitting ? 0.6 : 1 }}
              >
                編集を終了
              </button>
            </span>
            {/* 後から欄ごと足すと読み上げられないことがあるため、文が無いときも置いておく。 */}
            <div
              role="status"
              tabIndex={bulkMessage ? 0 : undefined}
              style={
                bulkMessage
                  ? {
                      flexBasis: '100%',
                      fontSize: 12,
                      whiteSpace: 'pre-line',
                      overflowWrap: 'anywhere',
                      maxHeight: 120,
                      overflow: 'auto',
                      color: 'var(--text-secondary)',
                    }
                  : { position: 'absolute' }
              }
            >
              {bulkMessage?.text}
              {bulkMessage?.externalLinks && (
                <>
                  {' '}
                  <Link to="/external-links">進み具合を見る</Link>
                </>
              )}
              {bulkMessage?.failure && <div style={{ color: 'var(--danger)' }}>{bulkMessage.failure}</div>}
            </div>
          </div>
        )}
      </div>

      <div ref={contentAreaRef} style={{ flex: 1, minHeight: 0, display: 'flex' }}>
        <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', position: 'relative' }}>
          {showListLoading && (
            <div style={{ position: 'absolute', top: 0, left: 0, right: 0, zIndex: 1 }}>
              <ProgressBar current={0} total={0} indeterminate height={3} label="一覧を読み込み中" trackColor="transparent" />
            </div>
          )}
          {lib.error && <div style={{ color: 'var(--danger)', padding: '8px 16px' }}>{lib.error}</div>}
          {lib.groupFilter && (
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '10px 16px 0', minWidth: 0 }}>
              <button onClick={closeGroup} style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 2, flexShrink: 0 }}>
                <ChevronLeft size={14} />
                {lib.folderFilter ?? lib.sourceGroupFilter?.label}
              </button>
              <span style={{ fontSize: 14, fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                {openedGroupLabel}
              </span>
              {openedGroupDetail && (
                <span style={{ fontSize: 12, color: 'var(--text-tertiary)', whiteSpace: 'nowrap' }}>{openedGroupDetail}</span>
              )}
              {lib.groupFilter.creatorUrl && <CreatorLink url={lib.groupFilter.creatorUrl} />}
            </div>
          )}
          <div
            aria-busy={listLoading}
            style={{
              flex: 1,
              minHeight: 0,
              display: 'flex',
              flexDirection: 'column',
              opacity: showListLoading ? 0.5 : 1,
              transition: 'opacity 0.15s ease',
            }}
          >
            {showGroups ? (
              <>
                {!lib.groupsLoading && lib.groups.length === 0 && !lib.error && (
                  <div style={{ color: 'var(--text-tertiary)', padding: 16 }}>条件に一致する作品が見つかりませんでした。</div>
                )}
                {sortedGroups.length > 0 && (
                  <VirtualizedGrid
                    key="groups"
                    items={sortedGroups}
                    itemKey={groupKey}
                    renderItem={renderGroup}
                    onNearEnd={noMoreGroups}
                    cardSize={lib.cardSize}
                    fullWidth={contentAreaWidth}
                    reservedWidth={reservedWidth}
                    getScrollTop={getGroupScrollTop}
                    setScrollTop={setGroupScrollTop}
                  />
                )}
              </>
            ) : (
              <>
                {!lib.loading && lib.total === 0 && !lib.error && (
                  <div style={{ color: 'var(--text-tertiary)', padding: 16 }}>
                    {activeFilterCount > 0
                      ? '条件に一致する作品が見つかりませんでした。'
                      : canImport
                        ? '作品が見つかりませんでした。手元のファイルは、ここへのドロップか「作品を追加」から登録できます。'
                        : '作品が見つかりませんでした。フォルダを確認してください。'}
                  </div>
                )}
                {/* 読み込み済みの作品をすべてゴミ箱へ移した後、続きを読み込めなかったとき。 */}
                {!lib.loading && !lib.loadingMore && lib.entries.length === 0 && lib.total > 0 && (
                  <div style={{ padding: 16 }}>
                    <button onClick={loadMore} style={smallButtonStyle}>
                      続きを読み込む
                    </button>
                  </div>
                )}
                {lib.entries.length > 0 && (
                  <VirtualizedGrid
                    // フォルダを開き直したら、前のフォルダのスクロール位置を持ち越さない。
                    key={`works:${lib.groupFilter?.key ?? ''}`}
                    items={lib.entries}
                    itemKey={workKey}
                    renderItem={renderWork}
                    onNearEnd={bulkSubmitting ? pauseLoadMore : loadMore}
                    cardSize={lib.cardSize}
                    fullWidth={contentAreaWidth}
                    reservedWidth={reservedWidth}
                    getScrollTop={getScrollTop}
                    setScrollTop={setScrollTop}
                  />
                )}
              </>
            )}
          </div>
        </div>
        {/* デスクトップでは選択の有無に関わらず常にマウントして領域を確保する
            (未選択時はDetailPanel内部でプレースホルダを表示する)。
            スマホはオーバーレイ表示のため、選択時だけマウントする。 */}
        {(!isMobile || selectedEntry) && (
          <DetailPanel
            entry={selectedEntry}
            activeTags={activeTags}
            onOpen={openWork}
            onClose={() => {
              if (confirmLeave(null)) clearSelection()
            }}
            canAppend={canImport}
            onImportAsNew={(files) => openImport({ files, folderCount: 0 })}
            overlay={isMobile}
          />
        )}
      </div>
      {seriesWorks && (
        <SeriesModal dir={lib.dir} works={seriesWorks} onSubmit={saveSeries} onClose={() => setSeriesWorks(null)} />
      )}
      {movingWorks && (
        <MoveToFolderModal
          folders={userFolders}
          count={movingWorks.length}
          onSubmit={moveToFolder}
          onClose={() => setMovingWorks(null)}
        />
      )}
      {renamingFolder !== null && (
        <RenameFolderModal
          dir={lib.dir}
          folder={renamingFolder}
          onRenamed={(name) => {
            setRenamingFolder(null)
            void loadUserFolders(lib.dir)
            // もう無い名前のフォルダへ「戻る」で戻らないよう、履歴を置き換える。
            if (lib.folderFilter === renamingFolder) void navigate(folderHref(name), { replace: true })
          }}
          onClose={() => setRenamingFolder(null)}
        />
      )}
      {importing && (
        <ImportWorkModal
          dir={lib.dir}
          initial={droppedFiles}
          initialFolder={lib.folderFilter}
          onClose={() => setImporting(false)}
          onSaved={setImportedPaths}
        />
      )}
    </div>
  )
}

/** 取得元・フォルダでの絞り込みを示すチップ。 */
function PlaceChip({ label, removeLabel, onRemove }: { label: string; removeLabel: string; onRemove: () => void }) {
  return (
    <span
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 4,
        fontSize: 12,
        color: 'var(--accent-soft-text)',
        background: 'var(--accent-soft-bg)',
        padding: '3px 4px 3px 10px',
        borderRadius: 12,
        minWidth: 0,
        overflowWrap: 'anywhere',
      }}
    >
      {label}
      <button
        onClick={onRemove}
        aria-label={removeLabel}
        style={{
          border: 'none',
          background: 'transparent',
          cursor: 'pointer',
          color: 'var(--accent-strong)',
          fontSize: 14,
          lineHeight: 1,
          padding: '2px 6px',
        }}
      >
        ×
      </button>
    </span>
  )
}

/** 検索語の1語を表すチップ(×でその語を検索語から取り除く)。 */
function TermChip({ term, onRemove }: { term: SearchTerm; onRemove: () => void }) {
  const label = `${term.negated ? '除外 ' : ''}${FIELD_LABELS[term.field]}${term.exact ? '(完全一致)' : ''}`
  const color = term.negated ? 'var(--danger-soft-text)' : 'var(--accent-soft-text)'
  return (
    <span
      data-testid="search-term-chip"
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 4,
        fontSize: 12,
        color,
        background: term.negated ? 'var(--danger-soft-bg)' : 'var(--accent-soft-bg)',
        padding: '3px 4px 3px 10px',
        borderRadius: 12,
        whiteSpace: 'nowrap',
        maxWidth: '100%',
        overflow: 'hidden',
      }}
    >
      <span style={{ opacity: 0.75 }}>{label}:</span>
      <span style={{ overflow: 'hidden', textOverflow: 'ellipsis' }}>{term.text}</span>
      <button
        onClick={onRemove}
        aria-label={`${label}「${term.text}」の条件を削除`}
        style={{
          border: 'none',
          background: 'transparent',
          cursor: 'pointer',
          color,
          fontSize: 14,
          lineHeight: 1,
          padding: '2px 6px',
        }}
      >
        ×
      </button>
    </span>
  )
}
