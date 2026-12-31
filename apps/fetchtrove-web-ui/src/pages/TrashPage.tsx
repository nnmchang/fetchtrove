import { BookOpen, Image, RotateCcw, Trash2 } from 'lucide-react'
import { memo, useEffect, useMemo, useRef, useState, type CSSProperties, type KeyboardEvent } from 'react'
import BlockedUrlsPanel from '../components/BlockedUrlsPanel'
import { formatBytes } from '../externalLinkStatus'
import { pageContentStyle, smallButtonStyle } from '../styles'
import {
  emptyTrash,
  leaveTrash,
  loadTrash,
  openTrash,
  parentWorks,
  purgeItems,
  restoreItems,
  selectTrashItems,
  toggleTrashItem,
  trashItemLabel,
  useTrashState,
} from '../trashManager'
import type { TrashItem } from '../types'

const TABS = [
  { id: 'trash', label: 'ゴミ箱' },
  { id: 'blocked', label: '再収集のブロック' },
] as const
type TabId = (typeof TABS)[number]['id']

/** ゴミ箱(作品一覧と作品の詳細から削除した作品・ページ)と、再収集をブロックしているURL。 */
export default function TrashPage() {
  useEffect(() => {
    document.title = 'ゴミ箱 - FetchTrove'
  }, [])
  useEffect(() => {
    openTrash()
    return leaveTrash
  }, [])

  const { items, busy } = useTrashState()
  const [tab, setTab] = useState<TabId>('trash')
  const tabRefs = useRef(new Map<TabId, HTMLButtonElement | null>())
  const onTabKeyDown = (e: KeyboardEvent) => {
    if (e.key !== 'ArrowLeft' && e.key !== 'ArrowRight') return
    e.preventDefault()
    // タブは2つなので、どちらの向きでももう一方へ移る。
    const next = tab === 'trash' ? 'blocked' : 'trash'
    setTab(next)
    tabRefs.current.get(next)?.focus()
  }
  const emptyDisabled = busy || !items || items.length === 0

  return (
    <div
      data-testid="trash-page"
      style={{
        height: '100%',
        overflow: 'auto',
        background: 'var(--bg)',
        padding: 16,
        // キーボードで上へ戻るとき、移った先が上端に残る操作欄(`stickyStyle`)に隠れないようにする。
        scrollPaddingTop: 160,
      }}
    >
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', minHeight: 32 }}>
          <span style={iconBadgeStyle}>
            <Trash2 size={15} />
          </span>
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>ゴミ箱</h1>
          {tab === 'trash' && items && <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{items.length}件</span>}
          {tab === 'trash' && (
            <button
              onClick={() => {
                if (!emptyDisabled) void emptyTrash()
              }}
              aria-disabled={emptyDisabled}
              style={{ ...dangerButtonStyle, marginLeft: 'auto', opacity: emptyDisabled ? 0.6 : 1 }}
            >
              <Trash2 size={13} />
              ゴミ箱を空にする
            </button>
          )}
        </div>
        <div role="tablist" aria-label="表示する内容" onKeyDown={onTabKeyDown} style={tabListStyle}>
          {TABS.map(({ id, label }) => (
            <button
              key={id}
              ref={(el) => {
                tabRefs.current.set(id, el)
              }}
              role="tab"
              id={`trash-tab-${id}`}
              aria-selected={tab === id}
              aria-controls="trash-tabpanel"
              tabIndex={tab === id ? 0 : -1}
              onClick={() => setTab(id)}
              style={{
                padding: '8px 14px',
                fontSize: 13,
                border: 'none',
                background: 'transparent',
                cursor: 'pointer',
                color: tab === id ? 'var(--text)' : 'var(--text-tertiary)',
                fontWeight: tab === id ? 600 : 400,
                borderBottom: `2px solid ${tab === id ? 'var(--accent)' : 'transparent'}`,
                marginBottom: -1,
              }}
            >
              {label}
            </button>
          ))}
        </div>
        <div role="tabpanel" id="trash-tabpanel" aria-labelledby={`trash-tab-${tab}`} style={panelStyle}>
          {tab === 'trash' ? <TrashPanel /> : <BlockedUrlsPanel />}
        </div>
      </div>
    </div>
  )
}

function TrashPanel() {
  const { items, loadError, selected, busy, failures, message } = useTrashState()
  const parents = useMemo(() => parentWorks(items ?? []), [items])
  const targets = useMemo(() => (items ?? []).filter((i) => selected.has(i.id)), [items, selected])
  const parentSelected = (id: string) => selected.has(parents.get(id) ?? '')
  const waiting = targets.filter((i) => i.waitsForWork && !parentSelected(i.id))
  // 作品を完全に削除すると一緒に消える、選んでいないページ。
  const alsoPurged = (items ?? []).filter((i) => i.waitsForWork && !selected.has(i.id) && parentSelected(i.id))
  const purgeDisabled = busy || targets.length === 0
  const restoreDisabled = purgeDisabled || waiting.length > 0
  const allSelected = !!items && items.length > 0 && targets.length === items.length

  return (
    <>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        削除した作品とページです。復元するか、完全に削除するまで残ります。
      </div>
      {loadError && (
        <div role="alert" style={{ color: 'var(--danger)', fontSize: 13, overflowWrap: 'anywhere' }}>
          ゴミ箱を読み込めませんでした: {loadError}
          <button
            onClick={() => void loadTrash()}
            disabled={busy}
            style={{ ...smallButtonStyle, display: 'block', marginTop: 8 }}
          >
            もう一度読み込む
          </button>
        </div>
      )}
      {!items && !loadError && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}

      {/* 数百件あっても下の項目を選んですぐ操作できるよう、上端に残す。 */}
      <div style={stickyStyle}>
        {items && items.length > 0 && (
          <div style={selectionBarStyle}>
            <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13, cursor: 'pointer' }}>
              <input
                type="checkbox"
                checked={allSelected}
                disabled={busy}
                onChange={() => selectTrashItems(allSelected ? [] : items.map((i) => i.id))}
              />
              すべて選択
            </label>
            <span data-testid="trash-selection-count" style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
              {targets.length}件選択中
            </span>
            <span style={{ display: 'flex', flexWrap: 'wrap', gap: 6, marginLeft: 'auto' }}>
              {/* `disabled`にすると処理の後にフォーカスが外れるため、見た目だけ変えて処理側で防ぐ。 */}
              <button
                onClick={() => {
                  if (!restoreDisabled) restoreItems(targets)
                }}
                aria-disabled={restoreDisabled}
                aria-describedby={waiting.length > 0 ? 'trash-restore-reason' : undefined}
                style={{ ...restoreButtonStyle, opacity: restoreDisabled ? 0.6 : 1 }}
              >
                <RotateCcw size={13} />
                復元
              </button>
              <button
                onClick={() => {
                  if (!purgeDisabled) purgeItems(targets)
                }}
                aria-disabled={purgeDisabled}
                aria-describedby={alsoPurged.length > 0 ? 'trash-purge-note' : undefined}
                style={{ ...dangerButtonStyle, opacity: purgeDisabled ? 0.6 : 1 }}
              >
                <Trash2 size={13} />
                完全に削除
              </button>
            </span>
            {waiting.length > 0 && (
              <div id="trash-restore-reason" style={noteStyle}>
                作品もゴミ箱にあるページを{waiting.length}件選んでいます。先に作品を復元してください(作品も選べば、まとめて復元できます)。
              </div>
            )}
            {alsoPurged.length > 0 && (
              <div id="trash-purge-note" style={noteStyle}>
                選んだ作品から外したページ{alsoPurged.length}件も、完全に削除すると一緒に消えます。
              </div>
            )}
          </div>
        )}
        <div role="status" data-testid="trash-status" style={message ? messageStyle : undefined}>
          {message?.text}
          {message?.failure && <div style={{ color: 'var(--danger)' }}>{message.failure}</div>}
        </div>
      </div>

      {items?.length === 0 && (
        <div ref={message ? focusIfLost : undefined} tabIndex={-1} style={noticeStyle}>
          ゴミ箱は空です
        </div>
      )}
      {items && items.length > 0 && (
        <ul style={listStyle}>
          {items.map((item) => (
            <TrashRow
              key={item.id}
              item={item}
              checked={selected.has(item.id)}
              disabled={busy}
              withWork={item.waitsForWork && parentSelected(item.id)}
              failure={failures.get(item.id)}
            />
          ))}
        </ul>
      )}
    </>
  )
}

/** 操作した項目がすべて無くなり、押したボタンごと操作欄が消えたとき、代わりにフォーカスを受ける。 */
const focusIfLost = (el: HTMLElement | null) => {
  if (document.activeElement === document.body) el?.focus()
}

/** 数百件あっても、選択を変えるたびに全行を描き直さないようmemo化する。 */
const TrashRow = memo(function TrashRow({
  item,
  checked,
  disabled,
  withWork,
  failure,
}: {
  item: TrashItem
  checked: boolean
  disabled: boolean
  /** 作品を待つページで、その作品も選んでいるか。 */
  withWork: boolean
  failure: string | undefined
}) {
  const noteId = `trash-note-${item.id}`
  const hasNote = item.waitsForWork || failure !== undefined
  return (
    <li data-testid="trash-row" style={{ borderTop: '1px solid var(--border)', marginTop: -1 }}>
      <label style={{ ...rowStyle, cursor: disabled ? 'default' : 'pointer' }}>
        <input
          type="checkbox"
          aria-label={`${trashItemLabel(item)}を選択`}
          aria-describedby={hasNote ? noteId : undefined}
          checked={checked}
          disabled={disabled}
          onChange={() => toggleTrashItem(item.id)}
        />
        <TrashThumbnail item={item} />
        <span style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 4 }}>
          <span style={{ fontSize: 14, fontWeight: 600, overflowWrap: 'anywhere' }}>{trashItemLabel(item)}</span>
          <span style={{ fontSize: 12, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}>
            元の場所: {item.originalPath}
          </span>
          <span style={{ fontSize: 11, color: 'var(--text-tertiary)', overflowWrap: 'anywhere' }}>
            {[
              `削除日時: ${new Date(item.deletedAt * 1000).toLocaleString()}`,
              item.deletedBy !== null && `削除した人: ${item.deletedBy}`,
              formatBytes(item.bytes),
            ]
              .filter(Boolean)
              .join(' · ')}
          </span>
          {hasNote && (
            <span id={noteId} style={{ fontSize: 12, overflowWrap: 'anywhere' }}>
              {item.waitsForWork && (
                <span style={{ display: 'block', color: 'var(--text-secondary)' }}>
                  {withWork
                    ? '選択中の作品と一緒に復元できます'
                    : '作品もゴミ箱にあります。先に作品を復元してください'}
                </span>
              )}
              {failure !== undefined && <span style={{ display: 'block', color: 'var(--danger)' }}>{failure}</span>}
            </span>
          )}
        </span>
      </label>
    </li>
  )
})

/** サムネイル。無ければ(動画のページなど)、種類のアイコンを出す。 */
function TrashThumbnail({ item }: { item: TrashItem }) {
  const [failed, setFailed] = useState(false)
  const Icon = item.kind === 'work' ? BookOpen : Image
  return (
    <span style={thumbnailStyle}>
      {failed ? (
        <Icon size={20} data-testid={`trash-icon-${item.kind}`} />
      ) : (
        <img
          src={`/api/library/trash/thumbnail?id=${encodeURIComponent(item.id)}`}
          alt=""
          loading="lazy"
          decoding="async"
          onError={() => setFailed(true)}
          style={{ width: '100%', height: '100%', objectFit: 'cover' }}
        />
      )}
    </span>
  )
}

const iconBadgeStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: 26,
  height: 26,
  borderRadius: 7,
  background: 'var(--accent-soft-bg)',
  color: 'var(--accent-strong)',
  flexShrink: 0,
}

const tabListStyle: CSSProperties = {
  display: 'flex',
  gap: 4,
  borderBottom: '1px solid var(--border)',
}

const panelStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 12,
}

const restoreButtonStyle: CSSProperties = {
  ...smallButtonStyle,
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  background: 'var(--accent)',
  borderColor: 'var(--accent)',
  color: '#fff',
  fontWeight: 600,
}

const dangerButtonStyle: CSSProperties = {
  ...smallButtonStyle,
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  borderColor: 'var(--danger)',
  color: 'var(--danger)',
  fontWeight: 600,
}

const stickyStyle: CSSProperties = {
  position: 'sticky',
  // 画面の余白(16px)の分だけ上へずらし、操作欄の上に一覧が覗かないようにする。
  top: -16,
  zIndex: 1,
  display: 'flex',
  flexDirection: 'column',
  gap: 8,
  background: 'var(--bg)',
}

const selectionBarStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  gap: 10,
  flexWrap: 'wrap',
  padding: '8px 10px',
  borderRadius: 8,
  background: 'var(--accent-soft-bg)',
}

const noteStyle: CSSProperties = {
  flexBasis: '100%',
  fontSize: 12,
  color: 'var(--text-secondary)',
}

const messageStyle: CSSProperties = {
  fontSize: 12,
  whiteSpace: 'pre-line',
  overflowWrap: 'anywhere',
  maxHeight: 120,
  overflow: 'auto',
  color: 'var(--text-secondary)',
}

const noticeStyle: CSSProperties = {
  padding: 12,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  fontSize: 13,
  color: 'var(--text-secondary)',
}

const listStyle: CSSProperties = {
  listStyle: 'none',
  margin: 0,
  padding: 0,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  overflow: 'hidden',
}

const rowStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'flex-start',
  gap: 10,
  padding: '10px 12px',
}

const thumbnailStyle: CSSProperties = {
  width: 48,
  height: 64,
  flexShrink: 0,
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  borderRadius: 6,
  overflow: 'hidden',
  background: 'var(--surface-alt)',
  color: 'var(--text-tertiary)',
}
