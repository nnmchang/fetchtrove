import { PlayCircle } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { useFileDrop } from '../../fileDrop'
import { appendDropLabel, stageFiles, useWorkAppendState } from '../../workAppendManager'
import AppendFilesSection from '../library/AppendFilesSection'
import AttachmentsSection from '../library/AttachmentsSection'
import ExternalLinksSection from '../library/ExternalLinksSection'
import { formatPublishedAt } from '../../publishedAt'
import type { WorkKind, WorkPageRef } from '../../types'
import { useIsMobile } from '../../useIsMobile'
import DropOverlay from '../ui/DropOverlay'
import Lightbox from './Lightbox'
import { ViewerHeader } from './ViewerChrome'
import {
  ACCENT_GLOW,
  ACCENT_GRADIENT,
  GALLERY_TILE_MIN,
  STAGE_BACKGROUND,
  VIEWER_COLORS,
  pageBadgeStyle,
} from './viewerTheme'

/**
 * イラスト投稿向けの表示。漫画のようなページ送りではなく、
 * 投稿元サイトのように「タイトル・概要文・画像一覧」を縦に並べる
 * ギャラリー形式にする(`ViewerPage`が`kind === 'illustration'`かページが無い
 * ときだけこれを描画し、それ以外は既存のページ送りビューアのまま)。
 *
 * ヘッダー・配色・ボタン類はページ送りビューアと共通(`ViewerChrome`/
 * `viewerTheme`)にして、作品の種類によって見た目が変わりすぎないようにする。
 */
export default function GalleryViewer({
  path,
  kind,
  canAppend,
  editToggle,
  title,
  author,
  description,
  publishedAt,
  tags,
  pages,
  onBack,
}: {
  /** 作品のパス(外部リンクの取得に使う)。 */
  path: string
  kind: WorkKind
  /** ファイルをドロップして、ページ・添付ファイルを足せるか。 */
  canAppend: boolean
  /** ヘッダーに置く「編集」。編集できなければ`null`。 */
  editToggle: ReactNode
  title: string
  /** 作者名(`AuthorLink`)。無ければ`null`。 */
  author: ReactNode
  description: string | null
  /** 取得元での掲載日時。無ければ`null`。 */
  publishedAt: string | null
  tags: string[]
  pages: WorkPageRef[]
  onBack: () => void
}) {
  const isMobile = useIsMobile()
  // ライトボックスで表示中の画像のindex(`imagePages`上の位置。`null`は非表示)。
  // 動画ページはグリッド内でそのまま再生できるので対象に含めない。
  const [lightboxAt, setLightboxAt] = useState<number | null>(null)
  const { savedRevision, progress } = useWorkAppendState()
  const { dragging, handlers: dropHandlers } = useFileDrop(canAppend, ({ files }) => stageFiles({ path, kind, title }, files))
  const imagePages = pages.filter((p) => !p.isVideo)

  // キー操作はページ送りビューアに合わせる(Escで戻る。ライトボックス
  // 表示中のキー操作は`Lightbox`が受け取り、ここまで来ない)。
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onBack()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [onBack])

  return (
    <div
      data-testid="gallery-viewer"
      {...dropHandlers}
      style={{
        position: 'relative',
        display: 'flex',
        flexDirection: 'column',
        height: '100%',
        background: VIEWER_COLORS.bg,
        color: VIEWER_COLORS.text,
        fontFamily: 'sans-serif',
        overflow: 'hidden',
      }}
    >
      <ViewerHeader title={title} subtitle={author} onBack={onBack} compact={isMobile}>
        {pages.length > 0 && (
          <span style={{ fontSize: 12, color: VIEWER_COLORS.textMuted, marginLeft: 'auto' }}>{pages.length}枚</span>
        )}
        {editToggle}
      </ViewerHeader>
      {dragging && <DropOverlay label={appendDropLabel(progress)} />}
      {/* 下までスクロールしていても見えるよう、一覧の外に置く。 */}
      <AppendFilesSection path={path} pageCount={pages.length} />

      <div style={{ flex: 1, minHeight: 0, overflow: 'auto', background: STAGE_BACKGROUND }}>
        <div style={{ maxWidth: 1200, margin: '0 auto', padding: isMobile ? '16px 12px 40px' : '24px 24px 48px' }}>
          {/* スマホ幅ではヘッダーにタイトルが出ないため、本文側に出す。 */}
          {isMobile && (
            <div style={{ marginBottom: 12 }}>
              <h1 style={{ fontSize: 17, fontWeight: 700, margin: '0 0 2px' }}>{title}</h1>
              {author && <div style={{ fontSize: 13, color: VIEWER_COLORS.textDim }}>{author}</div>}
            </div>
          )}

          {(tags.length > 0 || description || publishedAt) && (
            // 枠は画像グリッド・外部コンテンツの枠と同じ幅にして左右の端を揃え、
            // 概要文の行だけを読みやすい長さに絞る。
            <div
              style={{
                marginBottom: 20,
                background: VIEWER_COLORS.panel,
                border: `1px solid ${VIEWER_COLORS.divider}`,
                borderRadius: 10,
                padding: 16,
                display: 'flex',
                flexDirection: 'column',
                gap: 12,
              }}
            >
              {publishedAt && (
                <div style={{ fontSize: 12, color: VIEWER_COLORS.textMuted }}>掲載 {formatPublishedAt(publishedAt)}</div>
              )}
              {tags.length > 0 && (
                <div style={{ display: 'flex', flexWrap: 'wrap', gap: 6 }}>
                  {tags.map((tag) => (
                    <span
                      key={tag}
                      style={{
                        fontSize: 11,
                        color: VIEWER_COLORS.textMuted,
                        background: VIEWER_COLORS.surface,
                        border: `1px solid ${VIEWER_COLORS.border}`,
                        padding: '2px 8px',
                        borderRadius: 10,
                      }}
                    >
                      {tag}
                    </span>
                  ))}
                </div>
              )}
              {description && (
                <div style={{ maxWidth: 760, fontSize: 14, lineHeight: 1.7, color: VIEWER_COLORS.text, whiteSpace: 'pre-wrap' }}>
                  {description}
                </div>
              )}
            </div>
          )}

          {pages.length > 0 && (
            <div
              style={{
                display: 'grid',
                gridTemplateColumns: `repeat(auto-fill, minmax(${GALLERY_TILE_MIN}, 1fr))`,
                gap: 10,
              }}
            >
              {pages.map((page) => (
                <GalleryTile
                  key={page.index}
                  page={page}
                  onOpen={() => setLightboxAt(imagePages.indexOf(page))}
                />
              ))}
            </div>
          )}

          {/* 添付ファイル(zipの中身等)と外部リンクから保存したものは作品の画像に混ぜず、
              一覧の後ろに別枠で出す。 */}
          <div style={{ marginTop: pages.length > 0 ? 20 : 0, display: 'flex', flexDirection: 'column', gap: 20 }}>
            <AttachmentsSection key={`attachments:${savedRevision}:${path}`} path={path} tone="viewer" />
            <ExternalLinksSection key={path} path={path} tone="viewer" />
          </div>
        </div>
      </div>

      {lightboxAt !== null && (
        <Lightbox images={imagePages} index={lightboxAt} onClose={() => setLightboxAt(null)} onNavigate={setLightboxAt} />
      )}
    </div>
  )
}

/** 画像一覧の1タイル。見た目はページ送りビューアのサムネイルレールに揃える
 *  (角丸・下地色・右下のページ番号、ホバーでアクセント色の枠)。 */
function GalleryTile({ page, onOpen }: { page: WorkPageRef; onOpen: () => void }) {
  const [hover, setHover] = useState(false)
  const n = page.index + 1
  return (
    <div
      onMouseEnter={() => setHover(true)}
      onMouseLeave={() => setHover(false)}
      style={{
        padding: 2,
        borderRadius: 6,
        background: hover ? ACCENT_GRADIENT : 'transparent',
        boxShadow: hover ? `0 0 16px ${ACCENT_GLOW}` : 'none',
        transition: 'box-shadow 0.2s ease',
      }}
    >
      <div
        style={{
          position: 'relative',
          aspectRatio: '1 / 1',
          background: VIEWER_COLORS.tile,
          borderRadius: 4,
          overflow: 'hidden',
        }}
      >
        {page.isVideo ? (
          <video src={page.url} controls style={{ width: '100%', height: '100%', objectFit: 'contain', display: 'block' }} />
        ) : (
          <button
            onClick={onOpen}
            aria-label={`${n}枚目を拡大表示`}
            style={{ display: 'block', width: '100%', height: '100%', border: 'none', padding: 0, background: 'transparent', cursor: 'zoom-in' }}
          >
            <img
              src={page.url}
              alt=""
              loading="lazy"
              style={{ width: '100%', height: '100%', objectFit: 'cover', display: 'block', opacity: hover ? 1 : 0.9 }}
            />
          </button>
        )}
        {page.isVideo && (
          <PlayCircle
            size={18}
            color={VIEWER_COLORS.textMuted}
            style={{ position: 'absolute', top: 6, left: 6, pointerEvents: 'none' }}
          />
        )}
        <span style={{ ...pageBadgeStyle(hover), pointerEvents: 'none' }}>{n}</span>
      </div>
    </div>
  )
}
