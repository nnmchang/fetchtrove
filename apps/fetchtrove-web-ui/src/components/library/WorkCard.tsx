import { Check, Play } from 'lucide-react'
import { memo } from 'react'
import { setEntryRating } from '../../libraryManager'
import { pageCountLabel } from '../../pageCountLabel'
import { readProgressFraction, readStatus } from '../../readProgress'
import type { WorkEntry } from '../../types'
import StarRating from '../ui/StarRating'
import Thumbnail from '../ui/Thumbnail'
import type { CardLayout } from './cardLayout'
import TagPill from './TagPill'

/** カード内に表示するタグの最大数(はみ出すと行の高さが崩れるため)。 */
const MAX_VISIBLE_TAGS = 3

/**
 * 一覧グリッド1件分のカード。仮想スクロール中に毎フレーム再レンダリングされて
 * カクつかないよう memo 化している(props が同じなら再描画をスキップする)。
 */
const WorkCard = memo(function WorkCard({
  entry,
  onOpen,
  onSelect,
  activeTags,
  layout,
  selecting = false,
  checked = false,
  onToggleCheck,
}: {
  entry: WorkEntry
  onOpen: (path: string) => void
  onSelect: (path: string) => void
  activeTags: string[]
  layout: CardLayout
  /** 複数選択中か。選択中はカードのクリックで詳細を開かず、選択を切り替える。 */
  selecting?: boolean
  checked?: boolean
  onToggleCheck?: (path: string) => void
}) {
  const activate = () => (selecting ? onToggleCheck?.(entry.path) : onSelect(entry.path))
  // カードクリックは右側にメタデータを表示するだけにし、ビューアを開くのは
  // サムネイル中央のホバーアイコン経由に限定する。タグ部分は従来通り別途
  // クリックでタグ検索に追加/解除する。<button>の中に<button>をネストするのは
  // HTML的に不正(挙動が壊れる)なので、外側はrole="button"のdivにし、
  // キーボード操作(Enter/Space)も自前で処理する。
  return (
    <div
      role={selecting ? 'checkbox' : 'button'}
      aria-checked={selecting ? checked : undefined}
      aria-label={selecting ? entry.title : undefined}
      tabIndex={0}
      data-testid="work-card"
      onClick={activate}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          activate()
        }
      }}
      style={{
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'stretch',
        textAlign: 'left',
        width: layout.cardWidth,
        flexShrink: 0,
        height: layout.rowHeight - 16,
        // 選択した作品は枠を太く色付きにする(幅が変わらないよう、太くした分はoutlineで描く)。
        border: selecting && checked ? '1px solid var(--accent)' : '1px solid var(--border)',
        outline: selecting && checked ? '2px solid var(--accent)' : 'none',
        outlineOffset: -1,
        borderRadius: 8,
        overflow: 'hidden',
        background: 'var(--surface)',
        cursor: 'pointer',
        padding: 0,
      }}
    >
      <div style={{ height: layout.thumbnailHeight, flexShrink: 0, background: 'var(--surface-alt)', position: 'relative' }}>
        <Thumbnail thumbnailUrl={entry.thumbnailUrl} onOpen={selecting ? undefined : () => onOpen(entry.path)} />
        {entry.kind === 'video' && <VideoBadge offset={selecting} />}
        <ReadStatusBadge entry={entry} />
        {selecting && <SelectionMark checked={checked} />}
      </div>
      <div style={{ padding: 10, overflow: 'hidden' }}>
        <div
          style={{
            fontSize: 13,
            fontWeight: 600,
            lineHeight: 1.3,
            display: '-webkit-box',
            WebkitLineClamp: 2,
            WebkitBoxOrient: 'vertical',
            overflow: 'hidden',
          }}
        >
          {entry.title}
        </div>
        {entry.author && <div style={{ fontSize: 11, color: 'var(--text-tertiary)', marginTop: 2 }}>{entry.author}</div>}
        <div style={{ fontSize: 11, color: 'var(--text-tertiary)', marginTop: 2 }}>
          {entry.kind === 'video' ? '動画' : pageCountLabel(entry.pageCount)}
        </div>
        <div style={{ marginTop: 2 }}>
          <StarRating rating={entry.rating} onRate={(rating) => setEntryRating(entry.path, rating)} size={12} />
        </div>
        {entry.tags.length > 0 && (
          <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4, marginTop: 6, overflow: 'hidden', maxHeight: 20 }}>
            {entry.tags.slice(0, MAX_VISIBLE_TAGS).map((tag) => (
              <TagPill key={tag} tag={tag} activeTags={activeTags} />
            ))}
          </div>
        )}
      </div>
    </div>
  )
})

/** サムネイル左上の、動画作品であることを示す再生マーク。 */
function VideoBadge({ offset }: { offset: boolean }) {
  return (
    <span
      aria-label="動画"
      title="動画"
      style={{
        position: 'absolute',
        top: 6,
        // 選択中は左上に選択マークが出るため、その右へずらす。
        left: offset ? 36 : 6,
        width: 24,
        height: 24,
        borderRadius: 12,
        background: 'rgba(0, 0, 0, 0.6)',
        color: '#fff',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        pointerEvents: 'none',
      }}
    >
      <Play size={12} fill="currentColor" />
    </span>
  )
}

/** 選択中のカードやページの左上に出す、選ばれているかどうかの印。 */
export function SelectionMark({ checked }: { checked: boolean }) {
  return (
    <span
      aria-hidden
      style={{
        position: 'absolute',
        top: 6,
        left: 6,
        width: 24,
        height: 24,
        borderRadius: 6,
        border: checked ? '2px solid var(--accent)' : '2px solid #fff',
        background: checked ? 'var(--accent)' : 'rgba(0, 0, 0, 0.35)',
        color: '#fff',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        boxSizing: 'border-box',
        pointerEvents: 'none',
      }}
    >
      {checked && <Check size={16} strokeWidth={3} />}
    </span>
  )
}

/** サムネイル右下の「読了」バッジ、または左下の進捗バー(読書中のみ)。
 * 未読の作品には何も出さない。 */
function ReadStatusBadge({ entry }: { entry: WorkEntry }) {
  const status = readStatus(entry)
  if (status === 'unread') return null
  if (status === 'done') {
    return (
      <span
        style={{
          position: 'absolute',
          top: 6,
          right: 6,
          fontSize: 10,
          fontWeight: 600,
          color: '#fff',
          background: 'var(--success)',
          padding: '2px 6px',
          borderRadius: 10,
        }}
      >
        読了
      </span>
    )
  }
  const fraction = readProgressFraction(entry)
  return (
    <div
      title={`${entry.lastReadPage} / ${entry.pageCount}ページ`}
      style={{
        position: 'absolute',
        left: 0,
        right: 0,
        bottom: 0,
        height: 4,
        background: 'rgba(0,0,0,0.35)',
      }}
    >
      <div style={{ height: '100%', width: `${fraction * 100}%`, background: 'var(--accent)' }} />
    </div>
  )
}

export default WorkCard
