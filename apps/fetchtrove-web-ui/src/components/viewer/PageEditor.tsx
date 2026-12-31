import { Play } from 'lucide-react'
import { memo, useEffect, useRef, useState, type CSSProperties, type DragEvent, type KeyboardEvent, type MouseEvent } from 'react'
import { dropAt, isEdited, movePages, pagesBetween, removePages, type MoveTo } from '../../pageEdit'
import { isStaleWork, leavePageEdit, savePageEdit } from '../../pageEditSave'
import type { WorkPageRef } from '../../types'
import { setPageEditDirty } from '../../workAppendManager'
import { SelectionMark } from '../library/WorkCard'
import { useReorderAnimation } from './useReorderAnimation'
import { ACCENT_FROM, GALLERY_TILE_MIN, STAGE_BACKGROUND, VIEWER_COLORS, pageBadgeStyle, surfaceButtonStyle } from './viewerTheme'

const MOVES: [MoveTo, string][] = [
  ['prev', '前へ'],
  ['next', '後へ'],
  ['first', '先頭へ'],
  ['last', '末尾へ'],
]

const pageNameAt = (target: EventTarget) =>
  target instanceof Element ? (target.closest<HTMLElement>('[data-page]')?.dataset.page ?? null) : null

/** ポインターのあるマスの番号。マスの間なら-1。アニメーション中のタイルに惑わされないよう、
 *  見た目ではなくレイアウト上の位置で調べる。 */
function slotAt(grid: HTMLElement, clientX: number, clientY: number): number {
  const { left, top } = grid.getBoundingClientRect()
  const x = clientX - left
  const y = clientY - top
  return [...grid.children].findIndex(
    (el) =>
      el instanceof HTMLElement &&
      x >= el.offsetLeft &&
      x < el.offsetLeft + el.offsetWidth &&
      y >= el.offsetTop &&
      y < el.offsetTop + el.offsetHeight,
  )
}

/**
 * 作品のページを選んで、削除・並び替えをする画面。変更は手元に溜め、保存を押したときに
 * まとめて送る。読み順の設定によらず、左上から番号順に並べる。
 */
export default function PageEditor({
  path,
  title,
  version,
  pages,
  onSaved,
  onStale,
  onClose,
  onReload,
}: {
  path: string
  title: string
  version: string
  pages: WorkPageRef[]
  onSaved: () => void
  /** 作品が、読み込んだ後に変わっていた。 */
  onStale: () => void
  /** 変更を捨てて編集を終える。 */
  onClose: () => void
  /** 作品を読み直し、新しい内容でこの画面を作り直す。読み直せなければ例外を投げる。 */
  onReload: () => Promise<void>
}) {
  // 編集の途中で親が作品を読み直しても、版と並びの組が変わらないよう、始めたときのものを使う。
  const [base] = useState(() => ({
    version,
    names: pages.map((p) => p.name),
    byName: new Map(pages.map((p) => [p.name, p])),
  }))
  const [order, setOrder] = useState(base.names)
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState<'saving' | 'reloading' | null>(null)
  const [error, setError] = useState<{ message: string; stale: boolean } | null>(null)
  const [moveMessage, setMoveMessage] = useState('')
  /** ドラッグ中に見せる、離したときの並び。 */
  const [preview, setPreview] = useState<{ order: string[]; moving: Set<string> } | null>(null)

  const gridRef = useRef<HTMLDivElement>(null)
  /** ドラッグしているページ。ファイルなど、他のもののドラッグなら`null`。 */
  const draggingRef = useRef<{ grabbed: string; moving: Set<string>; order: string[] } | null>(null)
  /** 最後に選択を切り替えたページ(Shift+クリックの起点)。 */
  const anchorRef = useRef<string | null>(null)
  /** 次の描画の後に、見える位置へ出す(`focus`ならフォーカスもする)ページ。 */
  const revealRef = useRef<{ name: string; focus: boolean } | null>(null)
  const mountedRef = useRef(false)

  const edited = isEdited(base.names, order)
  const allSelected = selected.size === order.length

  useEffect(() => {
    mountedRef.current = true
    return () => {
      mountedRef.current = false
      leavePageEdit()
    }
  }, [])

  useEffect(() => {
    setPageEditDirty(edited, busy === 'saving')
    return () => setPageEditDirty(false)
  }, [edited, busy])

  const shown = preview?.order ?? order
  const captureTiles = useReorderAnimation(gridRef, shown, () => {
    const reveal = revealRef.current
    revealRef.current = null
    if (!reveal) return
    const tile = [...(gridRef.current?.children ?? [])].find((el) => pageNameAt(el) === reveal.name)
    tile?.scrollIntoView({ block: 'nearest' })
    if (reveal.focus && tile instanceof HTMLElement) tile.focus({ preventScroll: true })
  })

  const toggle = (name: string, range: boolean) => {
    if (busy) return
    const next = new Set(selected)
    if (range && anchorRef.current) {
      for (const n of pagesBetween(order, anchorRef.current, name)) next.add(n)
    } else if (!next.delete(name)) {
      next.add(name)
    }
    anchorRef.current = name
    setSelected(next)
  }

  const applyMove = (next: string[], moving: Set<string>) => {
    if (!isEdited(order, next)) return
    const first = next.findIndex((name) => moving.has(name))
    setOrder(next)
    setMoveMessage(`${moving.size}件を移動しました。先頭は${first + 1}ページ目です`)
  }

  const moveSelected = (to: MoveTo) => {
    const next = movePages(order, selected, to)
    if (!isEdited(order, next)) return
    revealRef.current = { name: next.find((name) => selected.has(name))!, focus: false }
    captureTiles()
    applyMove(next, selected)
  }

  const deleteSelected = () => {
    captureTiles()
    const rest = removePages(order, selected)
    // 押したボタンが無効になるため、消えたページの位置にあるページへフォーカスを移す。
    const at = Math.min(order.findIndex((name) => selected.has(name)), rest.length - 1)
    revealRef.current = { name: rest[at], focus: true }
    anchorRef.current = null
    setOrder(rest)
    setSelected(new Set())
    setMoveMessage('')
  }

  const save = async () => {
    setBusy('saving')
    setError(null)
    try {
      await savePageEdit({ path, title, version: base.version, expected: base.names, order })
      if (mountedRef.current) onSaved()
    } catch (e) {
      if (!mountedRef.current) return
      const stale = isStaleWork(e)
      if (stale) onStale()
      const message = stale
        ? '作品の内容が変わっています。読み直してから、もう一度編集してください(今の変更は破棄されます)。'
        : (e as Error).message
      setError({ message, stale })
      setBusy(null)
    }
  }

  const reload = async () => {
    setBusy('reloading')
    try {
      await onReload()
    } catch (e) {
      setError({ message: `読み直せませんでした: ${(e as Error).message}`, stale: true })
      setBusy(null)
    }
  }

  const onDragStart = (e: DragEvent) => {
    const name = pageNameAt(e.target)
    if (!name || busy) return
    draggingRef.current = { grabbed: name, moving: selected.has(name) ? selected : new Set([name]), order }
    e.dataTransfer.effectAllowed = 'move'
    // Firefoxは、データが無いとドラッグを始めない。
    e.dataTransfer.setData('application/x-fetchtrove-page', name)
  }
  const showPreview = (next: string[]) => {
    const drag = draggingRef.current
    if (!drag || (preview && !isEdited(drag.order, next))) return
    captureTiles()
    drag.order = next
    setPreview({ order: next, moving: drag.moving })
  }
  const onDragOver = (e: DragEvent<HTMLElement>) => {
    const drag = draggingRef.current
    if (!drag) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'move'
    const slot = slotAt(e.currentTarget, e.clientX, e.clientY)
    // タイルの間では、直前の並びのままにする。
    if (slot >= 0) showPreview(dropAt(order, drag.moving, drag.grabbed, slot))
  }
  const onDragLeave = (e: DragEvent<HTMLElement>) => {
    // Safariは`relatedTarget`を付けないため、位置でも調べる。一覧はスクロールで枠の外へはみ出す。
    const grid = e.currentTarget.getBoundingClientRect()
    const view = e.currentTarget.parentElement!.getBoundingClientRect()
    const inside =
      e.relatedTarget instanceof Node
        ? e.currentTarget.contains(e.relatedTarget)
        : e.clientX > grid.left &&
          e.clientX < grid.right &&
          e.clientY > Math.max(grid.top, view.top) &&
          e.clientY < Math.min(grid.bottom, view.bottom)
    if (!inside) showPreview(order)
  }
  const endDrag = () => {
    if (!draggingRef.current) return
    captureTiles()
    draggingRef.current = null
    setPreview(null)
  }
  const onDrop = (e: DragEvent) => {
    const drag = draggingRef.current
    if (!drag) return
    e.preventDefault()
    applyMove(drag.order, drag.moving)
    endDrag()
  }

  const noneSelected = selected.size === 0
  return (
    <section
      aria-label="ページの編集"
      aria-busy={busy !== null}
      style={{ flex: 1, minHeight: 0, display: 'flex', flexDirection: 'column' }}
    >
      <div
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          alignItems: 'center',
          gap: 6,
          padding: '8px 14px',
          borderBottom: `1px solid ${VIEWER_COLORS.divider}`,
          background: VIEWER_COLORS.panel,
          fontSize: 12,
          flexShrink: 0,
        }}
      >
        <span role="status" style={{ color: VIEWER_COLORS.text, marginRight: 6 }}>
          {order.length}ページ / {selected.size}件を選択中
        </span>
        <EditButton onClick={deleteSelected} disabled={busy !== null || noneSelected || allSelected} color={VIEWER_COLORS.danger}>
          選択を削除
        </EditButton>
        {MOVES.map(([to, label]) => (
          <EditButton
            key={to}
            onClick={() => moveSelected(to)}
            disabled={busy !== null || noneSelected}
          >
            {label}
          </EditButton>
        ))}
        <span style={{ display: 'flex', gap: 6, marginLeft: 'auto' }}>
          <EditButton onClick={onClose} disabled={busy !== null}>
            取消
          </EditButton>
          <EditButton onClick={() => void save()} disabled={busy !== null || !edited} primary>
            {busy === 'saving' ? '保存中...' : '保存'}
          </EditButton>
        </span>
        <span role="status" style={visuallyHidden}>
          {moveMessage}
        </span>
        {allSelected && (
          <div style={{ flexBasis: '100%', color: VIEWER_COLORS.textMuted }}>
            作品ごと削除するには、作品一覧から削除してください
          </div>
        )}
        {error && (
          <div style={{ flexBasis: '100%', display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 8 }}>
            <span role="alert" style={{ color: VIEWER_COLORS.danger, overflowWrap: 'anywhere', minWidth: 0 }}>
              {error.message}
            </span>
            {error.stale && (
              <EditButton onClick={() => void reload()} disabled={busy !== null}>
                読み直す
              </EditButton>
            )}
          </div>
        )}
      </div>

      <div style={{ flex: 1, minHeight: 0, overflow: 'auto', background: STAGE_BACKGROUND }}>
        <div
          ref={gridRef}
          role="group"
          aria-label="ページ一覧"
          onClick={(e: MouseEvent) => {
            const name = pageNameAt(e.target)
            if (name) toggle(name, e.shiftKey)
          }}
          onKeyDown={(e: KeyboardEvent) => {
            const name = pageNameAt(e.target)
            if (!name || (e.key !== ' ' && e.key !== 'Enter')) return
            e.preventDefault()
            if (!e.repeat) toggle(name, e.shiftKey)
          }}
          onDragStart={onDragStart}
          // よけたタイルが下に来た直後は`dragenter`だけが届く。受け付けないと、そこで離しても落とせない。
          onDragEnter={onDragOver}
          onDragOver={onDragOver}
          onDragLeave={onDragLeave}
          onDrop={onDrop}
          onDragEnd={endDrag}
          style={{
            // タイルの`offsetLeft`・`offsetTop`の基準にする。
            position: 'relative',
            maxWidth: 1200,
            margin: '0 auto',
            padding: 14,
            display: 'grid',
            gridTemplateColumns: `repeat(auto-fill, minmax(min(${GALLERY_TILE_MIN}, 100%), 1fr))`,
            gap: 10,
            WebkitUserSelect: 'none',
            userSelect: 'none',
          }}
        >
          {shown.map((name, index) => {
            const page = base.byName.get(name)
            return (
              page && (
                <PageTile
                  key={name}
                  page={page}
                  n={index + 1}
                  checked={selected.has(name)}
                  disabled={busy !== null}
                  lifted={preview?.moving.has(name) ?? false}
                />
              )
            )
          })}
        </div>
      </div>
    </section>
  )
}

/** 1ページ分のタイル。操作は親のグリッドがまとめて受ける(数百ページでも、変わったタイル
 *  だけを描き直せるように)。 */
const PageTile = memo(function PageTile({
  page,
  n,
  checked,
  disabled,
  lifted,
}: {
  page: WorkPageRef
  /** 今の並びでのページ番号。 */
  n: number
  checked: boolean
  disabled: boolean
  /** ドラッグしているページ。離したときに入る位置に、薄く見せる。 */
  lifted: boolean
}) {
  const mediaStyle: CSSProperties = { width: '100%', height: '100%', objectFit: 'contain', display: 'block' }
  return (
    <div
      role="checkbox"
      aria-checked={checked}
      aria-disabled={disabled}
      aria-label={`${n}ページ目${page.isVideo ? '(動画)' : ''}`}
      tabIndex={0}
      draggable={!disabled}
      data-page={page.name}
      style={{
        position: 'relative',
        aspectRatio: '1 / 1',
        borderRadius: 6,
        background: VIEWER_COLORS.tile,
        boxShadow: checked ? `0 0 0 3px ${ACCENT_FROM}` : `0 0 0 1px ${VIEWER_COLORS.border}`,
        outlineOffset: 4,
        scrollMargin: 14,
        cursor: disabled ? 'default' : 'pointer',
        opacity: lifted ? 0.4 : disabled ? 0.6 : 1,
      }}
    >
      {page.isVideo ? (
        <video src={page.url} preload="metadata" muted playsInline tabIndex={-1} style={{ ...mediaStyle, pointerEvents: 'none' }} />
      ) : (
        <img src={page.url} alt="" loading="lazy" decoding="async" draggable={false} style={mediaStyle} />
      )}
      {page.isVideo && (
        <span
          aria-hidden
          style={{
            position: 'absolute',
            inset: 0,
            margin: 'auto',
            width: 36,
            height: 36,
            borderRadius: 18,
            background: 'rgba(0, 0, 0, 0.6)',
            color: '#fff',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            pointerEvents: 'none',
          }}
        >
          <Play size={16} fill="currentColor" />
        </span>
      )}
      <SelectionMark checked={checked} />
      <span style={{ ...pageBadgeStyle(true), fontSize: 12, pointerEvents: 'none' }}>{n}</span>
    </div>
  )
})

function EditButton({
  onClick,
  disabled,
  primary,
  color,
  children,
}: {
  onClick: () => void
  disabled: boolean
  primary?: boolean
  /** 文字と枠の色(省略すると通常のボタンの色)。 */
  color?: string
  children: string
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      disabled={disabled}
      style={{
        ...surfaceButtonStyle(),
        minHeight: 32,
        color: VIEWER_COLORS.text,
        ...(color && { color, borderColor: color }),
        ...(primary && { background: ACCENT_FROM, borderColor: ACCENT_FROM, color: '#fff', fontWeight: 600 }),
        opacity: disabled ? 0.45 : 1,
        cursor: disabled ? 'not-allowed' : 'pointer',
      }}
    >
      {children}
    </button>
  )
}

const visuallyHidden: CSSProperties = {
  position: 'absolute',
  width: 1,
  height: 1,
  overflow: 'hidden',
  clipPath: 'inset(50%)',
  whiteSpace: 'nowrap',
}
