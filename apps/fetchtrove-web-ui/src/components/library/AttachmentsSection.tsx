import { Download, Paperclip } from 'lucide-react'
import { useEffect, useState } from 'react'
import { formatBytes } from '../../externalLinkStatus'
import * as api from '../../api'
import type { Attachments, ExternalMedia } from '../../types'
import Lightbox from '../viewer/Lightbox'
import { LAYOUT, PALETTES } from './externalContentTheme'
import { MediaGrid } from './ExternalLinksSection'

/** その場で再生できる音声ファイルの拡張子(サーバーが音声のContent-Typeで返すもの)。 */
const AUDIO_EXTENSIONS = /\.(mp3|m4a|aac|wav|ogg|oga|opus|flac)$/i

/**
 * 作品の添付ファイル(投稿に付いていたzip・mp3等。作品のページには入れず、作品の隣の
 * `<作品名>.files/`に置いている)。ファイルごとに保存でき、zipなら中の画像・動画・
 * テキストを展開せずにその場で表示する。添付ファイルが無い作品では何も表示しない。
 * 作品を切り替えたときに前の作品の表示が残らないよう、呼び出し側は`key`に作品の
 * パスを渡すこと。
 */
export default function AttachmentsSection({ path, tone = 'app' }: { path: string; tone?: keyof typeof PALETTES }) {
  const c = PALETTES[tone]
  const l = LAYOUT[tone]
  const [data, setData] = useState<Attachments | null>(null)
  // 拡大表示中の画像(`null`は非表示)。
  const [lightbox, setLightbox] = useState<{ images: ExternalMedia[]; index: number } | null>(null)

  useEffect(() => {
    let cancelled = false
    api
      .getAttachments(path)
      .then((next) => {
        if (!cancelled) setData(next)
      })
      .catch(() => {
        if (!cancelled) setData(null)
      })
    return () => {
      cancelled = true
    }
  }, [path])

  if (!data || data.files.length === 0) return null

  return (
    <section
      data-testid="attachments"
      aria-label="添付ファイル"
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: l.gap,
        padding: l.padding,
        borderRadius: 10,
        border: `1px solid ${c.divider}`,
        background: c.frame,
      }}
    >
      <div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: l.title, fontWeight: 600, color: c.text }}>
          <Paperclip size={l.title + 1} />
          添付ファイル({data.files.length}件)
        </div>
        <div style={{ marginTop: 2, fontSize: l.body, color: c.textTertiary }}>
          投稿に付いていたファイル。zipの中の画像・動画と音声はここで表示・再生します。
        </div>
      </div>
      {data.files.map((file) => (
        <div
          key={file.name}
          data-testid="attachment"
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 4,
            ...(l.flatLinks
              ? { paddingTop: l.gap, borderTop: `1px solid ${c.divider}` }
              : { padding: 8, borderRadius: 8, border: `1px solid ${c.border}`, background: c.card }),
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6, minWidth: 0 }}>
            <span
              title={file.name}
              style={{
                fontSize: l.host,
                fontWeight: 600,
                color: c.text,
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
              }}
            >
              {file.name}
            </span>
            <a
              href={file.fileUrl}
              download={file.name}
              style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: l.body, color: c.accent, flexShrink: 0 }}
            >
              <Download size={12} />
              保存({formatBytes(file.size)})
            </a>
          </div>
          {AUDIO_EXTENSIONS.test(file.name) && (
            <audio
              data-testid="attachment-audio"
              src={file.fileUrl}
              controls
              preload="metadata"
              // ビューアは常に暗い配色なので、再生欄もそれに合わせる(アプリ側は`index.css`の
              // `color-scheme`に従う)。
              style={{ width: '100%', colorScheme: tone === 'viewer' ? 'dark' : undefined }}
            />
          )}
          {file.media.length > 0 && (
            <MediaGrid media={file.media} tone={tone} onOpen={(images, index) => setLightbox({ images, index })} />
          )}
        </div>
      ))}
      {lightbox && (
        <Lightbox
          images={lightbox.images}
          index={lightbox.index}
          onClose={() => setLightbox(null)}
          onNavigate={(index) => setLightbox((l) => l && { ...l, index })}
        />
      )}
    </section>
  )
}
