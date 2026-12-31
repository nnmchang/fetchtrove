import { useCallback, useEffect, useMemo, useRef, useState, type ReactNode, type TouchEvent } from 'react'
import {
  BookOpen,
  ChevronLeft,
  ChevronRight,
  Columns2,
  Expand,
  Eye,
  EyeOff,
  HelpCircle,
  Info,
  Maximize,
  Minimize,
  PanelBottom,
  PanelLeft,
  PlayCircle,
  RectangleVertical,
  Shrink,
  Wand2,
  ZoomIn,
  ZoomOut,
} from 'lucide-react'
import { useNavigate, useSearchParams } from 'react-router-dom'
import * as api from '../api'
import { useAuthState } from '../authManager'
import DropOverlay from '../components/ui/DropOverlay'
import Modal from '../components/ui/Modal'
import type { LibraryFolder, RailPos, SpreadMode, ViewerSettings, WorkDetail, WorkKind } from '../types'
import { useConfirmLinks } from '../useConfirmLinks'
import { useFileDrop } from '../fileDrop'
import { useIsMobile } from '../useIsMobile'
import { initialView } from '../viewerInitial'
import { appendDropLabel, confirmLeave, hasStagedFiles, stageFiles, useWorkAppendState } from '../workAppendManager'
import { goToPage, isSpread as isSpreadPure, stepPage } from '../viewerSpread'
import AppendFilesSection from '../components/library/AppendFilesSection'
import AttachmentsSection from '../components/library/AttachmentsSection'
import ExternalLinksSection from '../components/library/ExternalLinksSection'
import AuthorLink from '../components/viewer/AuthorLink'
import GalleryViewer from '../components/viewer/GalleryViewer'
import PageEditor from '../components/viewer/PageEditor'
import { formatPublishedAt } from '../publishedAt'
import { runningPageEdit, trackSettingsSave } from '../pageEditSave'
import { EditToggle, ToolbarDivider, ViewerHeader, ViewerPlaceholder } from '../components/viewer/ViewerChrome'
import {
  ACCENT_FROM,
  ACCENT_GLOW,
  ACCENT_GRADIENT,
  ACCENT_TO,
  STAGE_BACKGROUND,
  VIEWER_COLORS,
  iconButtonStyle,
  navButtonStyle,
  pageBadgeStyle,
  pageFrameStyle,
} from '../components/viewer/viewerTheme'

const MIN_ZOOM = 1
const MAX_ZOOM = 3
const ZOOM_STEP = 0.25
/** スワイプと判定する最小の横移動量(px)。縦スクロール(無いが誤タップ揺れ等)
 *  との切り分けのため、横移動が縦移動の1.5倍を超える場合のみ採用する。 */
const SWIPE_THRESHOLD_PX = 50

const DEFAULT_SETTINGS: ViewerSettings = {
  spreadMode: 'auto',
  railPos: 'side',
  rtl: true,
  coverAlone: false,
  railCollapsed: false,
  lastReadPage: null,
  completedAt: null,
}

export default function ViewerPage({
  maximized,
  onMaximizedChange,
}: {
  /** ブラウザの全画面機能を使わずに、サイドバーを隠して広げているか(隠すのは`App`)。 */
  maximized: boolean
  onMaximizedChange: (maximized: boolean) => void
}) {
  const navigate = useNavigate()
  const isMobile = useIsMobile()
  const { user } = useAuthState()
  const { work: stagedWork, savedRevision, progress: appendProgress, pageEdit } = useWorkAppendState()
  useConfirmLinks()
  const [searchParams] = useSearchParams()
  const path = searchParams.get('path')
  const [title, setTitle] = useState('')
  const [author, setAuthor] = useState<string | null>(null)
  const [libraryFolder, setLibraryFolder] = useState<LibraryFolder | null>(null)
  const [description, setDescription] = useState<string | null>(null)
  const [publishedAt, setPublishedAt] = useState<string | null>(null)
  const [tags, setTags] = useState<string[]>([])
  // 作者名。押すとその作者・クリエイターの作品一覧(ライブラリのフォルダ)を開く。
  const authorNode = author ? <AuthorLink author={author} folder={libraryFolder} /> : null
  const [kind, setKind] = useState<WorkKind>('manga')
  // 版とページは、必ず同じ応答のものを組にして持つ(`PageEditor`が両方を送るため)。
  const [{ version, pages }, setWork] = useState<Pick<WorkDetail, 'version' | 'pages'>>({ version: '', pages: [] })
  const [loading, setLoading] = useState(false)
  /** 読み込む前に、この作品のページの変更の保存を待っているか。 */
  const [waitingForSave, setWaitingForSave] = useState(false)
  const [error, setError] = useState<string | null>(null)

  // ページの編集。開くたびにOFFから始め、どこにも保存しない。
  const [editing, setEditing] = useState(false)
  /** 競合の後に読み直している途中か。 */
  const [editorReloading, setEditorReloading] = useState(false)
  /** 読み直すたびに増やし、`PageEditor`を新しい内容で作り直す。 */
  const [editorKey, setEditorKey] = useState(0)
  /** 一度でも編集を切り替えたか(`EditToggle`へフォーカスを戻す)。 */
  const [editToggled, setEditToggled] = useState(false)
  /** 作品全体の読み直し。`editedPath`は、直前にページの編集を保存した作品。 */
  const [reload, setReload] = useState<{ count: number; editedPath: string | null }>({ count: 0, editedPath: null })
  const loadIdRef = useRef(0)
  /** 表示中の内容が古いと分かっているか(保存が競合した)。 */
  const staleRef = useRef(false)

  const [current, setCurrent] = useState(1)
  const [spreadMode, setSpreadMode] = useState<SpreadMode>(isMobile ? 'single' : DEFAULT_SETTINGS.spreadMode)
  const [railPos, setRailPos] = useState<RailPos>(DEFAULT_SETTINGS.railPos)
  const [rtl, setRtl] = useState(DEFAULT_SETTINGS.rtl)
  const [coverAlone, setCoverAlone] = useState(DEFAULT_SETTINGS.coverAlone)
  const [railCollapsed, setRailCollapsed] = useState(DEFAULT_SETTINGS.railCollapsed)
  const thumbRefs = useRef<Record<number, HTMLButtonElement | null>>({})
  // 設定を読み込んだ直後の1サイクルだけ保存をスキップし、読み込んだ値を
  // そのまま書き戻すだけの無駄なPUTを避ける。
  const skipNextSaveRef = useRef(false)
  /** 少し待ってから行う保存を、すぐに行う。待っている保存が無ければ`null`。 */
  const flushSaveRef = useRef<(() => void) | null>(null)
  // 読了日時は表示に使わない(状態を持つと再レンダリング/保存エフェクトの
  // 再実行を招く)ため、保存ペイロードにだけ使う値としてrefで持つ。
  const completedAtRef = useRef<number | null>(null)
  /** 最終ページの動画を最後まで再生した回数。読了の記録と保存のきっかけにする。 */
  const [videoEndedCount, setVideoEndedCount] = useState(0)

  const [zoom, setZoom] = useState(1)
  const [isFullscreen, setIsFullscreen] = useState(false)
  /** ツールバー・サムネイル・下のスライダーを隠しているか。 */
  const [controlsHidden, setControlsHidden] = useState(false)
  const [showHelp, setShowHelp] = useState(false)
  const [showInfo, setShowInfo] = useState(false)
  const rootRef = useRef<HTMLDivElement>(null)
  const touchStartRef = useRef<{ x: number; y: number } | null>(null)

  const pageCount = pages.length
  /** ページ送りではなく`GalleryViewer`で表示する作品か(理由は下の描画の箇所)。 */
  const isGallery = kind === 'illustration' || pageCount === 0
  /** 保存していないファイルがあれば確認してから、前の画面へ戻る。 */
  const leave = useCallback(() => {
    if (confirmLeave(null)) void navigate(-1)
  }, [navigate])
  const canAppend = user?.permissions.includes('tasks') ?? false
  // ギャラリーへのドロップは`GalleryViewer`が受ける。
  const { dragging, handlers: dropHandlers } = useFileDrop(canAppend && !isGallery && !editing, ({ files }) => {
    if (path) stageFiles({ path, kind, title }, files)
  })

  useEffect(() => {
    document.title = path ? `${title || '読み込み中...'} - fetchtrove` : 'ビューア - FetchTrove'
  }, [path, title])

  /** 読み込んだ作品と表示設定を、画面に反映する。 */
  const applyWork = (detail: WorkDetail, settings: ViewerSettings) => {
    setTitle(detail.title)
    setAuthor(detail.author)
    setLibraryFolder(detail.libraryFolder)
    setDescription(detail.description)
    setPublishedAt(detail.publishedAt)
    setTags(detail.tags)
    setKind(detail.kind)
    setWork({ version: detail.version, pages: detail.pages })
    staleRef.current = false
    skipNextSaveRef.current = true
    // 表示設定が未変更の作品は、中身(動画を含むか)や画面幅に合わせた
    // 既定値で開く。続きのページがあればそこから開く(`viewerInitial.ts`)。
    const view = initialView(detail.pages, settings, DEFAULT_SETTINGS, isMobile)
    setSpreadMode(view.spreadMode)
    setRailPos(settings.railPos)
    setRtl(view.rtl)
    setCoverAlone(settings.coverAlone)
    setRailCollapsed(settings.railCollapsed)
    completedAtRef.current = settings.completedAt
    // ページの編集で読書位置が見開きの後半へずれることがあるため、対の先頭に揃える。
    setCurrent(
      goToPage(view.page, {
        pageCount: detail.pages.length,
        spreadMode: view.spreadMode,
        coverAlone: settings.coverAlone,
        rtl: view.rtl,
        isWide: (index0) => detail.pages[index0]?.isWide ?? false,
      }),
    )
  }

  useEffect(() => {
    const loadId = ++loadIdRef.current
    setEditing(false)
    if (!path) return
    setLoading(true)
    setError(null)
    const load = async () => {
      // この作品のページの変更を保存している途中なら、終わるまで待つ。先に読むと、古い並びの
      // まま表示し、直した読書位置も元の番号で上書きしてしまう。
      const saving = runningPageEdit(path)
      setWaitingForSave(saving !== undefined)
      await saving
      if (loadIdRef.current !== loadId) return
      setWaitingForSave(false)
      const settings = api.getViewerSettings(path)
      const [detail, loaded] = await Promise.all([
        api.getWork(path),
        // 編集した後は、サーバーが直した読書位置を取れないまま開くと、元の位置で上書きしてしまう。
        saving || reload.editedPath === path ? settings : settings.catch(() => DEFAULT_SETTINGS),
      ])
      if (loadIdRef.current === loadId) applyWork(detail, loaded)
    }
    load()
      .catch((e) => {
        if (loadIdRef.current === loadId) setError((e as Error).message)
      })
      .finally(() => {
        if (loadIdRef.current === loadId) setLoading(false)
      })
    // isMobileは意図的に依存配列から外している(画面回転/リサイズだけで
    // 作品を再読み込みし、currentが1ページ目に戻ってしまうのを避けるため)。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [path, reload])

  const toggleEditing = () => {
    if (editing) {
      if (confirmLeave(null)) closeEditor()
      return
    }
    // めくった直後の読書位置は、編集でページがずれる前に保存しておく。
    flushSaveRef.current?.()
    setEditToggled(true)
    setEditing(true)
  }
  /** 作品と読書位置を読み直す。編集中なら、編集も終える。 */
  const reloadWork = () => setReload((r) => ({ count: r.count + 1, editedPath: path }))
  const closeEditor = () => {
    if (staleRef.current) {
      reloadWork()
      return
    }
    // 編集中は表示設定も読書位置も変わらないので、閉じただけで保存しない。
    skipNextSaveRef.current = true
    setEditing(false)
  }
  /** 競合の後に、新しい内容で編集をやり直す。 */
  const reloadEditor = async () => {
    if (!path) return
    // 前に始めた読み込みが後から届いても、古い内容に戻さない。
    const loadId = ++loadIdRef.current
    setEditorReloading(true)
    try {
      const [detail, settings] = await Promise.all([api.getWork(path), api.getViewerSettings(path)])
      if (loadIdRef.current !== loadId) return
      applyWork(detail, settings)
      setEditorKey((key) => key + 1)
      if (detail.pages.length === 0) setEditing(false)
    } finally {
      setEditorReloading(false)
    }
  }

  // ドロップしたファイルを保存したら、開いたままページだけを読み直す。
  const shownRevisionRef = useRef(savedRevision)
  useEffect(() => {
    if (!path || shownRevisionRef.current === savedRevision) return
    shownRevisionRef.current = savedRevision
    let cancelled = false
    const loadId = loadIdRef.current
    api
      .getWork(path)
      .then((detail) => {
        // 待つ間に作品全体を読み直していたら、そちらの方が新しい。
        if (!cancelled && loadIdRef.current === loadId) setWork({ version: detail.version, pages: detail.pages })
      })
      .catch((e) => console.error('追加したページの読み込みに失敗しました:', e))
    return () => {
      cancelled = true
    }
  }, [path, savedRevision])

  // 表示設定・読書位置が変わるたびに、この作品用としてサーバーへ保存する
  // (次回同じ作品を開いたときに復元される)。PUTは全項目を上書きするため、
  // 表示設定とページ位置のどちらが変わった場合でも両方まとめて送る。
  useEffect(() => {
    // ギャラリー表示(illustration)にはページ送り・見開き・読了の概念が
    // 無いため、この作品向けの表示設定・読書位置は保存しない。
    if (!path || loading || error || kind === 'illustration') return
    // ページの編集中は止める(ページ番号の指すページが、保存で変わるため)。
    if (editing) return
    if (skipNextSaveRef.current) {
      skipNextSaveRef.current = false
      return
    }
    // 最終ページに到達したら読了として記録する(前のページへ戻っても
    // 読了状態は取り消さない = 読み返し中も「読了」表示のまま)。最終ページが
    // 動画の場合は、開いただけでは読了にせず、最後まで再生したとき
    // (`<video>`の`onEnded`)に記録する。
    const lastPageIsVideo = pages[pages.length - 1]?.isVideo ?? false
    if (pageCount > 0 && current >= pageCount && !lastPageIsVideo) {
      completedAtRef.current = Math.floor(Date.now() / 1000)
    }
    const save = () => {
      flushSaveRef.current = null
      const saved = api
        .saveViewerSettings(path, {
          spreadMode,
          railPos,
          rtl,
          coverAlone,
          railCollapsed,
          lastReadPage: current,
          completedAt: completedAtRef.current,
        })
        .catch((e) => console.error('ビューア設定の保存に失敗しました:', e))
      trackSettingsSave(path, saved)
    }
    const handle = setTimeout(save, 400)
    flushSaveRef.current = save
    return () => {
      clearTimeout(handle)
      flushSaveRef.current = null
    }
  }, [path, loading, error, editing, kind, spreadMode, railPos, rtl, coverAlone, railCollapsed, current, pageCount, pages, videoEndedCount])

  // 見開き自動判定用の横長判定はサーバー側(`GET /api/work`の`isWide`)で
  // 既に済んでいる。以前はここで全ページ分`new Image()`を並行生成し、
  // フル解像度画像を先読み+デコードして判定していた(200ページ・1枚800KB
  // なら開いた瞬間に約160MBが並列で走り、1ページ目の表示が後回しになって
  // いた)。
  const isWide = useCallback((index0: number) => pages[index0]?.isWide ?? false, [pages])

  const spreadConfig = useMemo(
    () => ({ pageCount, spreadMode, coverAlone, rtl, isWide }),
    [pageCount, spreadMode, coverAlone, rtl, isWide],
  )

  const isSpread = useCallback((n: number) => isSpreadPure(n, spreadConfig), [spreadConfig])

  const goTo = useCallback((n: number) => setCurrent(goToPage(n, spreadConfig)), [spreadConfig])

  const step = useCallback(
    (dir: number) => setCurrent(stepPage(current, dir, spreadConfig)),
    [current, spreadConfig],
  )

  // 見開きモードや表紙単独設定を切り替えたときに、現在位置が新しい
  // ルールの下でも対の先頭になっているよう揃え直す。
  useEffect(() => {
    goTo(current)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [spreadMode, coverAlone])

  // ページをめくるたびに拡大率をリセットする(前のページの拡大位置のまま
  // 次のページを表示すると、はみ出た状態で開始してしまうため)。
  useEffect(() => {
    setZoom(1)
  }, [current])

  const zoomIn = useCallback(() => setZoom((z) => Math.min(MAX_ZOOM, +(z + ZOOM_STEP).toFixed(2))), [])
  const zoomOut = useCallback(() => setZoom((z) => Math.max(MIN_ZOOM, +(z - ZOOM_STEP).toFixed(2))), [])

  const toggleFullscreen = useCallback(() => {
    if (document.fullscreenElement) {
      document.exitFullscreen().catch(() => {})
    } else {
      rootRef.current?.requestFullscreen().catch(() => {})
    }
  }, [])

  useEffect(() => {
    const onFsChange = () => setIsFullscreen(document.fullscreenElement !== null && document.fullscreenElement === rootRef.current)
    document.addEventListener('fullscreenchange', onFsChange)
    return () => document.removeEventListener('fullscreenchange', onFsChange)
  }, [])

  // 別の作品・別の画面へ移るときと、編集を始めるときは元に戻す。どちらもページ送りの画面に
  // しか戻すボタンが無いため。
  useEffect(
    () => () => {
      onMaximizedChange(false)
      setControlsHidden(false)
    },
    [path, editing, onMaximizedChange],
  )

  useEffect(() => {
    // 編集中はページをめくらず、戻る操作だけを受ける。
    if (!editing) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') leave()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [editing, leave])

  useEffect(() => {
    // ギャラリーのキー操作は`GalleryViewer`と`Lightbox`が受ける。
    if (isGallery || editing) return
    const onKey = (e: KeyboardEvent) => {
      // フォーム要素(下のツールバーのselect/range/ボタン)にフォーカスが
      // あるときは、Spaceのページ送りだけ抑止する(ボタンのSpaceクリックや
      // rangeスライダーのSpaceスクロール抑止と衝突しないようにするため)。
      const active = document.activeElement
      const isFormField =
        active instanceof HTMLElement && ['INPUT', 'SELECT', 'BUTTON', 'TEXTAREA'].includes(active.tagName)

      // ウィンドウの最小化(Cmd+M)や履歴(Ctrl+H)などと重ならないようにする。
      const hasModifier = e.ctrlKey || e.metaKey || e.altKey

      if (e.key === 'ArrowLeft') step(-1)
      else if (e.key === 'ArrowRight') step(1)
      else if (e.key === ' ') {
        if (isFormField) return
        e.preventDefault()
        step(1)
      } else if (e.key === 'Home') goTo(1)
      else if (e.key === 'End') goTo(pageCount)
      else if (e.key === 'f' || e.key === 'F') toggleFullscreen()
      else if ((e.key === 'm' || e.key === 'M') && !hasModifier) onMaximizedChange(!maximized)
      else if ((e.key === 'h' || e.key === 'H') && !hasModifier) setControlsHidden((v) => !v)
      else if (e.key === '+' || e.key === '=') zoomIn()
      else if (e.key === '-') zoomOut()
      else if (e.key === '?') setShowHelp((v) => !v)
      else if (e.key === 'Escape') {
        if (showHelp) setShowHelp(false)
        else if (controlsHidden) setControlsHidden(false)
        else if (maximized) onMaximizedChange(false)
        else leave()
      }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [isGallery, editing, step, goTo, pageCount, toggleFullscreen, zoomIn, zoomOut, showHelp, controlsHidden, maximized, onMaximizedChange, leave])

  useEffect(() => {
    const el = thumbRefs.current[current]
    if (el) el.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'smooth' })
  }, [current])

  // 読み込みや編集から戻ったときと、操作欄を戻したときは、サムネイルの一覧は作り直されて先頭に戻っている。
  useEffect(() => {
    if (!loading && !editing && !controlsHidden) thumbRefs.current[current]?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
    // ページをめくったときは、上のエフェクトが滑らかに動かす。
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [loading, editing, controlsHidden])

  const handleTouchStart = (e: TouchEvent<HTMLDivElement>) => {
    if (zoom > 1) return
    const t = e.touches[0]
    touchStartRef.current = { x: t.clientX, y: t.clientY }
  }

  // ネイティブの`touchend`が`preventDefault`可能な間だけ、直後の合成`click`
  // イベント(タップ扱い)を抑止できる。スワイプでページ送りした直後に
  // 同じジェスチャーがタップとしても解釈され、二重にページが進むのを防ぐ。
  const handleTouchEnd = (e: TouchEvent<HTMLDivElement>) => {
    const start = touchStartRef.current
    touchStartRef.current = null
    if (zoom > 1 || !start) return
    const t = e.changedTouches[0]
    const dx = t.clientX - start.x
    const dy = t.clientY - start.y
    if (Math.abs(dx) > SWIPE_THRESHOLD_PX && Math.abs(dx) > Math.abs(dy) * 1.5) {
      e.preventDefault()
      step(dx < 0 ? 1 : -1)
    }
  }

  const showSpread = isSpread(current)
  const displayPages = showSpread ? (rtl ? [current + 1, current] : [current, current + 1]) : [current]
  const vertical = railPos === 'bottom'
  const gradient = ACCENT_GRADIENT

  const pageUrl = useMemo(() => {
    const map = new Map<number, string>()
    for (const p of pages) map.set(p.index + 1, p.url)
    return map
  }, [pages])

  const pageIsVideo = useMemo(() => {
    const map = new Map<number, boolean>()
    for (const p of pages) map.set(p.index + 1, p.isVideo)
    return map
  }, [pages])

  if (!path) {
    return (
      <ViewerPlaceholder>作品一覧から作品を選んでください</ViewerPlaceholder>
    )
  }
  if (loading) {
    return <ViewerPlaceholder>{waitingForSave ? 'ページの変更を保存しています...' : '読み込み中...'}</ViewerPlaceholder>
  }
  if (error) {
    return (
      <ViewerPlaceholder
        onBack={() => navigate(-1)}
        onRetry={() => setReload((r) => ({ ...r, count: r.count + 1 }))}
      >
        読み込みに失敗しました: {error}
      </ViewerPlaceholder>
    )
  }
  const stagedFiles = hasStagedFiles()
  const editToggle = canAppend && pageCount > 0 && (
    <EditToggle
      editing={editing}
      disabled={editing ? pageEdit === 'saving' || editorReloading : stagedFiles}
      title={
        !editing && stagedFiles
          ? `${stagedWork && stagedWork.path !== path ? `「${stagedWork.title}」に` : ''}追加するファイルを保存するか取り消すと、編集できます`
          : 'ページを選んで、削除や並び替えをします'
      }
      autoFocus={editToggled}
      onToggle={toggleEditing}
    />
  )
  if (editing) {
    return (
      <div
        style={{
          display: 'flex',
          flexDirection: 'column',
          height: '100%',
          background: VIEWER_COLORS.bg,
          color: VIEWER_COLORS.text,
          fontFamily: 'sans-serif',
          overflow: 'hidden',
        }}
      >
        <ViewerHeader title={title} subtitle={authorNode} onBack={leave} compact={isMobile}>
          {editToggle}
        </ViewerHeader>
        <PageEditor
          key={`${editorKey}:${path}`}
          path={path}
          title={title}
          version={version}
          pages={pages}
          onSaved={reloadWork}
          onStale={() => {
            staleRef.current = true
          }}
          onClose={closeEditor}
          onReload={reloadEditor}
        />
      </div>
    )
  }
  // イラスト投稿はページ送りではなく、投稿元サイトのように
  // タイトル・概要文・画像一覧を並べたギャラリー表示にする。ページが無い作品
  // (音声だけの投稿等)も、本文と添付ファイルを見られるようこちらで表示する。
  if (isGallery) {
    return (
      <GalleryViewer
        path={path ?? ''}
        kind={kind}
        canAppend={canAppend}
        editToggle={editToggle}
        title={title}
        author={authorNode}
        description={description}
        publishedAt={publishedAt}
        tags={tags}
        pages={pages}
        onBack={leave}
      />
    )
  }

  return (
    // ズーム時のドラッグでのパン操作(下の拡大率>1のスクロール領域)や
    // ページ送りのクリック&ドラッグで、ブラウザ既定のテキスト範囲選択が
    // 発生してしまうため画面全体で無効化する。
    <div
      ref={rootRef}
      data-testid="page-viewer"
      {...dropHandlers}
      style={{
        position: 'relative',
        display: 'flex',
        flexDirection: vertical ? 'column' : 'row',
        height: '100%',
        background: VIEWER_COLORS.bg,
        color: VIEWER_COLORS.text,
        fontFamily: 'sans-serif',
        overflow: 'hidden',
        userSelect: 'none',
      }}
    >
      {dragging && <DropOverlay label={appendDropLabel(appendProgress)} />}
      {/* サムネイルレール */}
      {!controlsHidden && (
      <div
        style={{
          display: 'flex',
          flexDirection: vertical ? 'row' : 'column',
          gap: 10,
          padding: railCollapsed ? '12px 4px' : 12,
          overflow: 'auto',
          background: VIEWER_COLORS.panel,
          borderRight: vertical ? 'none' : `1px solid ${VIEWER_COLORS.divider}`,
          borderBottom: vertical ? `1px solid ${VIEWER_COLORS.divider}` : 'none',
          width: vertical ? '100%' : railCollapsed ? 34 : 108,
          height: vertical ? (railCollapsed ? 34 : 108) : '100%',
          flexShrink: 0,
          order: vertical ? 2 : 0,
          transition: 'width 0.18s ease, height 0.18s ease',
        }}
      >
        <button
          onClick={() => setRailCollapsed((c) => !c)}
          aria-label={railCollapsed ? 'サムネイルを開く' : 'サムネイルを閉じる'}
          style={{
            flexShrink: 0,
            width: vertical ? 22 : '100%',
            height: vertical ? '100%' : 22,
            // 折りたたみ時のレールは34pxしかないので、展開時だけ60pxの
            // 最小高さを適用する(でないと下サムネを閉じたときにこの
            // ボタンだけレールからはみ出してしまう)。
            minHeight: vertical ? (railCollapsed ? 22 : 60) : 22,
            minWidth: vertical ? 22 : 'auto',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            background: VIEWER_COLORS.surface,
            border: `1px solid ${VIEWER_COLORS.border}`,
            borderRadius: 5,
            color: VIEWER_COLORS.textMuted,
            cursor: 'pointer',
          }}
        >
          {vertical ? (
            railCollapsed ? (
              <ChevronRight size={13} style={{ transform: 'rotate(90deg)' }} />
            ) : (
              <ChevronLeft size={13} style={{ transform: 'rotate(90deg)' }} />
            )
          ) : railCollapsed ? (
            <ChevronRight size={13} />
          ) : (
            <ChevronLeft size={13} />
          )}
        </button>

        {!railCollapsed &&
          pages.map((p) => {
            const n = p.index + 1
            const active = displayPages.includes(n)
            return (
              <button
                key={n}
                ref={(el) => {
                  thumbRefs.current[n] = el
                }}
                onClick={() => goTo(n)}
                style={{
                  flexShrink: 0,
                  padding: active ? 2 : 0,
                  borderRadius: 6,
                  border: 'none',
                  cursor: 'pointer',
                  background: active ? gradient : 'transparent',
                  boxShadow: active ? `0 0 16px ${ACCENT_GLOW}` : 'none',
                  transition: 'box-shadow 0.2s ease',
                  position: 'relative',
                }}
                title={`Page ${n}`}
              >
                <div style={{ borderRadius: 4, overflow: 'hidden', background: VIEWER_COLORS.tile, position: 'relative' }}>
                  {p.isVideo ? (
                    <div
                      style={{
                        height: vertical ? 80 : 'auto',
                        width: vertical ? 'auto' : 84,
                        aspectRatio: vertical ? undefined : '3 / 4',
                        display: 'flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        opacity: active ? 1 : 0.7,
                      }}
                    >
                      <PlayCircle size={22} color={VIEWER_COLORS.textMuted} />
                    </div>
                  ) : (
                    <img
                      src={p.url}
                      alt={`Page ${n} thumbnail`}
                      style={{
                        height: vertical ? 80 : 'auto',
                        width: vertical ? 'auto' : 84,
                        display: 'block',
                        opacity: active ? 1 : 0.7,
                      }}
                    />
                  )}
                  <span style={pageBadgeStyle(active)}>{n}</span>
                </div>
              </button>
            )
          })}
      </div>
      )}

      {/* 読み込み領域 */}
      {/* flex:1の縦方向コンテナはデフォルトのmin-height:autoのままだと
          中身(ヘッダー+画像+スライダー)より縮まなくなり、下サムネ配置時に
          その分だけレール側が画面外へ押し出されて見えなくなる。
          minHeight:0で明示的に縮められるようにする。 */}
      <div style={{ flex: 1, display: 'flex', flexDirection: 'column', minWidth: 0, minHeight: 0 }}>
        {!controlsHidden && (
        <ViewerHeader title={title} subtitle={authorNode} onBack={leave} compact={isMobile}>
          <SegButton active={spreadMode === 'single'} onClick={() => setSpreadMode('single')} icon={<RectangleVertical size={14} />} label="単ページ" gradient={gradient} glow={ACCENT_GLOW} compact={isMobile} />
          <SegButton active={spreadMode === 'spread'} onClick={() => setSpreadMode('spread')} icon={<Columns2 size={14} />} label="見開き" gradient={gradient} glow={ACCENT_GLOW} compact={isMobile} />
          <SegButton active={spreadMode === 'auto'} onClick={() => setSpreadMode('auto')} icon={<Wand2 size={14} />} label="自動判定" gradient={gradient} glow={ACCENT_GLOW} compact={isMobile} />
          <SegButton
            active={coverAlone}
            onClick={() => setCoverAlone((v) => !v)}
            icon={<BookOpen size={14} />}
            label="表紙は単独"
            gradient={gradient}
            glow={ACCENT_GLOW}
            compact={isMobile}
          />
          <ToolbarDivider />
          <select
            value={rtl ? 'rtl' : 'ltr'}
            onChange={(e) => setRtl(e.target.value === 'rtl')}
            aria-label="ページ送りの方向"
            style={{
              background: VIEWER_COLORS.surface,
              color: VIEWER_COLORS.textMuted,
              border: `1px solid ${VIEWER_COLORS.border}`,
              borderRadius: 7,
              padding: '6px 8px',
              fontSize: 12,
              cursor: 'pointer',
            }}
          >
            <option value="rtl">右→左(漫画)</option>
            <option value="ltr">左→右</option>
          </select>
          <SegButton active={railPos === 'side'} onClick={() => setRailPos('side')} icon={<PanelLeft size={14} />} label="左サムネ" gradient={gradient} glow={ACCENT_GLOW} compact />
          <SegButton active={railPos === 'bottom'} onClick={() => setRailPos('bottom')} icon={<PanelBottom size={14} />} label="下サムネ" gradient={gradient} glow={ACCENT_GLOW} compact />
          <ToolbarDivider />
          <button onClick={zoomOut} disabled={zoom <= MIN_ZOOM} aria-label="縮小" style={iconButtonStyle(zoom <= MIN_ZOOM)}>
            <ZoomOut size={14} />
          </button>
          {!isMobile && <span style={{ fontSize: 11, color: VIEWER_COLORS.textMuted, minWidth: 34, textAlign: 'center' }}>{Math.round(zoom * 100)}%</span>}
          <button onClick={zoomIn} disabled={zoom >= MAX_ZOOM} aria-label="拡大" style={iconButtonStyle(zoom >= MAX_ZOOM)}>
            <ZoomIn size={14} />
          </button>
          <ToolbarDivider />
          <SegButton
            active={maximized}
            onClick={() => onMaximizedChange(!maximized)}
            icon={maximized ? <Shrink size={14} /> : <Expand size={14} />}
            label={maximized ? '最大化を解除' : '最大化'}
            gradient={gradient}
            glow={ACCENT_GLOW}
            compact
          />
          <button onClick={() => setControlsHidden(true)} aria-label="操作欄を隠す" title="操作欄を隠す" style={iconButtonStyle(false)}>
            <EyeOff size={14} />
          </button>
          <SegButton
            active={isFullscreen}
            onClick={toggleFullscreen}
            icon={isFullscreen ? <Minimize size={14} /> : <Maximize size={14} />}
            label={isFullscreen ? '全画面終了' : '全画面'}
            gradient={gradient}
            glow={ACCENT_GLOW}
            compact
          />
          {(description || publishedAt) && (
            <button onClick={() => setShowInfo(true)} aria-label="作品の概要を表示" title="概要" style={iconButtonStyle(false)}>
              <Info size={14} />
            </button>
          )}
          {editToggle}
          <button onClick={() => setShowHelp(true)} aria-label="キーボードショートカット一覧" title="キーボードショートカット" style={iconButtonStyle(false)}>
            <HelpCircle size={14} />
          </button>
        </ViewerHeader>
        )}
        <AppendFilesSection path={path} pageCount={pageCount} />

        <div
          style={{
            flex: 1,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            gap: 4,
            minHeight: 0,
            background: STAGE_BACKGROUND,
            overflow: 'hidden',
            position: 'relative',
          }}
        >
          {controlsHidden && (
            <button
              onClick={() => setControlsHidden(false)}
              aria-label="操作欄を表示"
              title="操作欄を表示"
              style={{ ...iconButtonStyle(false), position: 'absolute', top: 8, right: 8, zIndex: 2, padding: 10, opacity: 0.6 }}
            >
              <Eye size={16} />
            </button>
          )}
          <button onClick={() => step(-1)} aria-label="前へ" style={navButtonStyle('left')}>
            <ChevronLeft size={22} />
          </button>

          {/* 画像の左半分クリックでstep(-1)、右半分でstep(1)。拡大中はタップ/
              クリックでのページ送りを止め、代わりにスクロールでの
              パン(移動)に使わせる。 */}
          <div
            onClick={(e) => {
              if (zoom > 1) return
              const rect = e.currentTarget.getBoundingClientRect()
              const clickX = e.clientX - rect.left
              step(clickX < rect.width / 2 ? -1 : 1)
            }}
            onTouchStart={handleTouchStart}
            onTouchEnd={handleTouchEnd}
            style={{
              flex: 1,
              minWidth: 0,
              height: '100%',
              display: 'flex',
              alignItems: zoom > 1 ? 'flex-start' : 'center',
              justifyContent: zoom > 1 ? 'flex-start' : 'center',
              gap: 4,
              cursor: zoom > 1 ? 'default' : 'pointer',
              overflow: zoom > 1 ? 'auto' : 'hidden',
            }}
          >
            {displayPages.map((n) => {
              const url = pageUrl.get(n)
              if (!url) return null
              const isVideo = pageIsVideo.get(n) ?? false
              return (
                <div
                  key={n}
                  style={{
                    position: 'relative',
                    height: '100%',
                    // 最大化中は幅を使い切る(見開きは、間の4pxを除いて半分ずつ)。
                    maxWidth: maximized ? (showSpread ? 'calc(50% - 2px)' : '100%') : showSpread ? '48%' : '70%',
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    ...pageFrameStyle,
                    flexShrink: 0,
                  }}
                >
                  {isVideo ? (
                    <video
                      src={url}
                      controls
                      // クリックでのページ送り(親要素のonClick)と再生操作が
                      // 競合しないよう、動画側でのクリックは親に伝播させない。
                      onClick={(e) => e.stopPropagation()}
                      onEnded={() => {
                        if (n !== pageCount) return
                        completedAtRef.current = Math.floor(Date.now() / 1000)
                        setVideoEndedCount((count) => count + 1)
                      }}
                      style={{
                        display: 'block',
                        maxWidth: '100%',
                        maxHeight: '100%',
                        borderRadius: 4,
                      }}
                    />
                  ) : (
                    <img
                      src={url}
                      alt={`ページ ${n}`}
                      style={{
                        display: 'block',
                        maxWidth: '100%',
                        maxHeight: '100%',
                        objectFit: 'contain',
                        borderRadius: 4,
                        transform: zoom > 1 ? `scale(${zoom})` : undefined,
                        transformOrigin: 'center',
                        transition: 'transform 0.1s ease',
                      }}
                    />
                  )}
                </div>
              )
            })}
          </div>

          <button onClick={() => step(1)} aria-label="次へ" style={navButtonStyle('right')}>
            <ChevronRight size={22} />
          </button>
        </div>

        {!controlsHidden && (
        <div style={{ padding: '10px 16px 14px', borderTop: `1px solid ${VIEWER_COLORS.divider}`, flexShrink: 0 }}>
          <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 12, color: VIEWER_COLORS.textMuted, marginBottom: 6 }}>
            <span>
              {current}
              {showSpread ? `-${current + 1}` : ''} / {pageCount}
            </span>
            <span>{spreadMode === 'auto' ? '自動判定モード' : spreadMode === 'spread' ? '見開き固定' : '単ページ'}</span>
          </div>
          <GradientSlider value={current} max={pageCount} onChange={goTo} gradient={gradient} glow={ACCENT_GLOW} rtl={rtl} />
        </div>
        )}
      </div>
      {showHelp && <ShortcutsHelp onClose={() => setShowHelp(false)} />}
      {showInfo && (
        <WorkInfo
          path={path ?? ''}
          title={title}
          author={authorNode}
          description={description}
          publishedAt={publishedAt}
          onClose={() => setShowInfo(false)}
        />
      )}
    </div>
  )
}


function SegButton({
  active,
  onClick,
  icon,
  label,
  gradient,
  glow,
  compact,
}: {
  active: boolean
  onClick: () => void
  icon: ReactNode
  label: string
  gradient: string
  glow: string
  /** スマホ幅ではラベル文字を省き、アイコンのみのボタンにしてツールバーの折り返しを減らす。 */
  compact?: boolean
}) {
  return (
    <button
      onClick={onClick}
      title={compact ? label : undefined}
      aria-label={label}
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 5,
        padding: compact ? '6px 8px' : '6px 10px',
        fontSize: 12,
        borderRadius: 7,
        border: active ? '1px solid transparent' : `1px solid ${VIEWER_COLORS.border}`,
        background: active ? gradient : 'transparent',
        boxShadow: active ? `0 0 12px ${glow}` : 'none',
        color: active ? '#fff' : VIEWER_COLORS.textMuted,
        cursor: 'pointer',
        transition: 'box-shadow 0.2s ease',
      }}
    >
      {icon}
      {!compact && label}
    </button>
  )
}

function GradientSlider({
  value,
  max,
  onChange,
  gradient,
  glow,
  rtl,
}: {
  value: number
  max: number
  onChange: (n: number) => void
  gradient: string
  glow: string
  rtl: boolean
}) {
  const pct = max > 1 ? ((value - 1) / (max - 1)) * 100 : 0
  return (
    <div
      style={{
        position: 'relative',
        height: 20,
        display: 'flex',
        alignItems: 'center',
        transform: rtl ? 'scaleX(-1)' : 'none',
      }}
    >
      <div style={{ position: 'absolute', left: 0, right: 0, height: 4, borderRadius: 2, background: VIEWER_COLORS.divider }} />
      <div
        style={{
          position: 'absolute',
          left: 0,
          width: `${pct}%`,
          height: 4,
          borderRadius: 2,
          background: gradient,
          boxShadow: `0 0 10px ${glow}`,
        }}
      />
      <input
        type="range"
        min={1}
        max={Math.max(max, 1)}
        step={1}
        value={value}
        onChange={(e) => onChange(Number(e.target.value))}
        style={{
          position: 'relative',
          width: '100%',
          margin: 0,
          appearance: 'none',
          background: 'transparent',
          cursor: 'pointer',
        }}
        className="gradient-range"
      />
      <style>{`
        .gradient-range::-webkit-slider-thumb {
          appearance: none;
          width: 16px;
          height: 16px;
          border-radius: 50%;
          background: linear-gradient(135deg, ${ACCENT_FROM}, ${ACCENT_TO});
          box-shadow: 0 0 10px ${glow}, 0 0 0 2px ${VIEWER_COLORS.bg};
          cursor: pointer;
        }
        .gradient-range::-moz-range-thumb {
          width: 16px;
          height: 16px;
          border-radius: 50%;
          border: none;
          background: linear-gradient(135deg, ${ACCENT_FROM}, ${ACCENT_TO});
          box-shadow: 0 0 10px ${glow}, 0 0 0 2px ${VIEWER_COLORS.bg};
          cursor: pointer;
        }
      `}</style>
    </div>
  )
}


const SHORTCUTS: Array<[string, string]> = [
  ['← / →', 'ページ送り'],
  ['Space', '次のページ'],
  ['Home / End', '最初 / 最後のページ'],
  ['F', '全画面表示の切り替え'],
  ['M', '最大化(サイドバーを隠す)の切り替え'],
  ['H', '操作欄を隠す / 表示する'],
  ['+ / -', '拡大 / 縮小'],
  ['Esc', '戻る(ヘルプ・操作欄を隠した状態・最大化があれば、先に解除)'],
  ['?', 'このヘルプを開閉'],
]

function ShortcutsHelp({ onClose }: { onClose: () => void }) {
  return (
    <Modal onClose={onClose} width={360} ariaLabel="キーボードショートカット">
      <h3 style={{ margin: '0 0 12px', fontSize: 15 }}>キーボードショートカット</h3>
      <dl style={{ margin: 0, display: 'grid', gridTemplateColumns: 'auto 1fr', columnGap: 16, rowGap: 8, fontSize: 13 }}>
        {SHORTCUTS.map(([key, desc]) => (
          <div key={key} style={{ display: 'contents' }}>
            <dt style={{ fontFamily: 'monospace', color: 'var(--accent)' }}>{key}</dt>
            <dd style={{ margin: 0, color: 'var(--text-secondary)' }}>{desc}</dd>
          </div>
        ))}
      </dl>
    </Modal>
  )
}

function WorkInfo({
  path,
  title,
  author,
  description,
  publishedAt,
  onClose,
}: {
  path: string
  title: string
  author: ReactNode
  description: string | null
  publishedAt: string | null
  onClose: () => void
}) {
  return (
    <Modal onClose={onClose} width={420} ariaLabel="作品の概要">
      <h3 style={{ margin: '0 0 4px', fontSize: 15 }}>{title}</h3>
      {author && <div style={{ margin: '0 0 12px', fontSize: 13, color: 'var(--text-secondary)' }}>{author}</div>}
      {publishedAt && (
        <div style={{ margin: '0 0 12px', fontSize: 12, color: 'var(--text-tertiary)' }}>
          掲載 {formatPublishedAt(publishedAt)}
        </div>
      )}
      <p style={{ margin: 0, fontSize: 13, lineHeight: 1.6, color: 'var(--text-secondary)', whiteSpace: 'pre-wrap' }}>{description}</p>
      <div style={{ marginTop: 12, display: 'flex', flexDirection: 'column', gap: 12 }}>
        <AttachmentsSection path={path} />
        <ExternalLinksSection path={path} />
      </div>
    </Modal>
  )
}

