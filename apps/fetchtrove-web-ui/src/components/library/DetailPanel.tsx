import { Link } from 'react-router-dom'
import { useFileDrop } from '../../fileDrop'
import { setEntryRating, useLibraryState } from '../../libraryManager'
import { formatPublishedAt } from '../../publishedAt'
import { pageCountLabel } from '../../pageCountLabel'
import { readStatus } from '../../readProgress'
import { seriesHref } from '../../series'
import type { WorkEntry } from '../../types'
import { appendDropLabel, stageFiles, useWorkAppendState } from '../../workAppendManager'
import DropOverlay from '../ui/DropOverlay'
import StarRating from '../ui/StarRating'
import Thumbnail from '../ui/Thumbnail'
import AppendFilesSection from './AppendFilesSection'
import AttachmentsSection from './AttachmentsSection'
import CreatorLink from './CreatorLink'
import ExternalLinksSection from './ExternalLinksSection'
import TagPill from './TagPill'

/** 進捗状況に応じた「開く」ボタンの文言。 */
function openButtonLabel(entry: WorkEntry): string {
  switch (readStatus(entry)) {
    case 'done':
      return 'もう一度読む'
    case 'reading':
      return `続きから読む(${entry.lastReadPage} / ${entry.pageCount})`
    default:
      return 'ビューアを開く'
  }
}

/** デスクトップ表示時にこのパネルが占める横幅。`VirtualizedGrid`が列数を
 *  固定したままカードを縮小する際、一覧側に残る幅を計算するのに使う
 *  (パネルの開閉で列数が変わり、クリックした作品を見失うのを防ぐため)。 */
export const DETAIL_PANEL_WIDTH = 300

/**
 * カードクリックで選択した作品のメタデータを表示するパネル。
 * デスクトップでは一覧の右側に常設し、スマホ幅(`overlay`)では画面を
 * 覆うボトムシートとして表示する(300px固定幅だと一覧がほぼ隠れるため)。
 *
 * デスクトップでは`entry`が`null`(未選択)でも呼び出し側が常にマウント
 * する。選択のたびに一覧側の実描画幅(`VirtualizedGrid`の列数)が変わって
 * クリックした作品を見失う、という揺れを避けるため、パネル自体の領域は
 * 最初から確保しておき、中身だけをプレースホルダと切り替える。
 * `overlay`(スマホ)では呼び出し側が選択時にしかマウントしないため、
 * `entry`は実質常に非nullだが、型としては共通化している。
 */
export default function DetailPanel({
  entry,
  activeTags,
  onOpen,
  onClose,
  canAppend,
  onImportAsNew,
  overlay = false,
}: {
  entry: WorkEntry | null
  activeTags: string[]
  onOpen: (path: string) => void
  onClose: () => void
  /** ファイルをドロップして、作品にページ・添付ファイルを足せるか。 */
  canAppend: boolean
  onImportAsNew: (files: File[]) => void
  overlay?: boolean
}) {
  const { dir } = useLibraryState()
  const { savedRevision, progress: appendProgress } = useWorkAppendState()
  // 未選択のときは受けず、一覧へのドロップとして扱わせる。
  const { dragging, handlers: dropHandlers } = useFileDrop(canAppend && entry !== null, ({ files }) => {
    if (entry) stageFiles(entry, files)
  })
  const containerStyle = overlay
    ? {
        width: '100%',
        maxHeight: '85vh',
        borderRadius: '16px 16px 0 0',
        padding: '16px 16px calc(16px + env(safe-area-inset-bottom))',
        overflow: 'auto',
        display: 'flex',
        flexDirection: 'column' as const,
        gap: 10,
        background: 'var(--surface)',
      }
    : {
        width: DETAIL_PANEL_WIDTH,
        flexShrink: 0,
        borderLeft: '1px solid var(--border)',
        padding: 16,
        overflow: 'auto',
        display: 'flex',
        flexDirection: 'column' as const,
        gap: 10,
      }

  if (!entry) {
    // overlayは呼び出し側が選択時にしかマウントしないため、ここに来るのは
    // デスクトップの未選択状態のみ。
    return (
      <div style={containerStyle}>
        <div
          style={{
            flex: 1,
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            textAlign: 'center',
            color: 'var(--text-tertiary)',
            fontSize: 13,
            padding: 16,
          }}
        >
          作品を選択すると
          <br />
          詳細が表示されます
        </div>
      </div>
    )
  }

  const panel = (
    <section
      aria-label={`${entry.title}の詳細`}
      {...dropHandlers}
      onClick={overlay ? (e) => e.stopPropagation() : undefined}
      style={{ position: 'relative', display: 'flex', flexShrink: 0, ...(overlay ? { width: '100%' } : {}) }}
    >
      {dragging && <DropOverlay label={appendDropLabel(appendProgress)} />}
      <div style={containerStyle}>
      <div style={{ display: 'flex', justifyContent: 'flex-end' }}>
        <button
          onClick={onClose}
          aria-label="閉じる"
          style={{ border: 'none', background: 'transparent', cursor: 'pointer', fontSize: 18, lineHeight: 1, color: 'var(--text-tertiary)', padding: 0 }}
        >
          ×
        </button>
      </div>
      {overlay ? (
        // オーバーレイ(スマホ)では画面いっぱいの幅に対して`aspectRatio`の
        // サムネイルを縦に積むと縦長すぎてボタンまで届かなくなるため、
        // サムネイルは固定幅にしてテキストと横並びにする。
        <div style={{ display: 'flex', gap: 12 }}>
          <div
            style={{
              width: 88,
              aspectRatio: '3 / 4',
              background: 'var(--surface-alt)',
              borderRadius: 8,
              overflow: 'hidden',
              flexShrink: 0,
            }}
          >
            <Thumbnail thumbnailUrl={entry.thumbnailUrl} onOpen={() => onOpen(entry.path)} />
          </div>
          <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 6 }}>
            <div style={{ fontSize: 15, fontWeight: 600, lineHeight: 1.4 }}>{entry.title}</div>
            {entry.author && <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>{entry.author}</div>}
            <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {pageCountLabel(entry.pageCount)}
              {entry.publishedAt && ` · 掲載 ${formatPublishedAt(entry.publishedAt)}`}
            </div>
            <StarRating rating={entry.rating} onRate={(rating) => setEntryRating(entry.path, rating)} size={18} />
          </div>
        </div>
      ) : (
        <>
          <div
            style={{
              width: '100%',
              aspectRatio: '3 / 4',
              background: 'var(--surface-alt)',
              borderRadius: 8,
              overflow: 'hidden',
              flexShrink: 0,
            }}
          >
            <Thumbnail thumbnailUrl={entry.thumbnailUrl} onOpen={() => onOpen(entry.path)} />
          </div>
          <div style={{ fontSize: 15, fontWeight: 600, lineHeight: 1.4 }}>{entry.title}</div>
          {entry.author && <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>{entry.author}</div>}
          <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {pageCountLabel(entry.pageCount)}
              {entry.publishedAt && ` · 掲載 ${formatPublishedAt(entry.publishedAt)}`}
            </div>
          <StarRating rating={entry.rating} onRate={(rating) => setEntryRating(entry.path, rating)} size={20} />
        </>
      )}
      <AppendFilesSection path={entry.path} pageCount={entry.pageCount} onImportAsNew={onImportAsNew} />
      {entry.series && (
        <div style={{ fontSize: 13, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}>
          シリーズ: <Link to={seriesHref(dir, entry.series)} style={{ color: 'var(--accent)' }}>{entry.series}</Link>
          {entry.seriesNumber && `(巻: ${entry.seriesNumber})`}
        </div>
      )}
      {entry.creatorUrl && (
        <div>
          <CreatorLink url={entry.creatorUrl} />
        </div>
      )}
      {entry.tags.length > 0 && (
        <div style={{ display: 'flex', flexWrap: 'wrap', gap: 4 }}>
          {entry.tags.map((tag) => (
            <TagPill key={tag} tag={tag} activeTags={activeTags} />
          ))}
        </div>
      )}
      {entry.description && (
        <div style={{ fontSize: 12, color: 'var(--text-secondary)', lineHeight: 1.5, whiteSpace: 'pre-wrap' }}>
          {entry.description}
        </div>
      )}
      <AttachmentsSection key={`attachments:${savedRevision}:${entry.path}`} path={entry.path} />
      <ExternalLinksSection key={entry.path} path={entry.path} />
      <button
        onClick={() => onOpen(entry.path)}
        style={{
          marginTop: 'auto',
          padding: '10px 14px',
          borderRadius: 6,
          border: 'none',
          background: 'var(--accent)',
          color: '#fff',
          cursor: 'pointer',
          fontSize: 13,
          fontWeight: 600,
        }}
      >
        {openButtonLabel(entry)}
      </button>
      <div style={{ fontSize: 10, color: 'var(--text-faint)', wordBreak: 'break-all' }}>{entry.path}</div>
      </div>
    </section>
  )

  if (!overlay) return panel

  return (
    <div
      onClick={onClose}
      style={{
        position: 'fixed',
        inset: 0,
        background: 'var(--overlay)',
        display: 'flex',
        alignItems: 'flex-end',
        zIndex: 1000,
      }}
    >
      {panel}
    </div>
  )
}
