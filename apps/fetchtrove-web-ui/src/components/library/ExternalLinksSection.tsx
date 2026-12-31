import { CloudDownload, Download, FileText, PlayCircle, RotateCw } from 'lucide-react'
import { useEffect, useState } from 'react'
import { statusText } from '../../externalLinkStatus'
import { EXTERNAL_TEXT_MAX_BYTES } from '../../externalText'
import * as api from '../../api'
import ProgressBar from '../ui/ProgressBar'
import { useAuthState } from '../../authManager'
import type { ExternalLinks, ExternalMedia } from '../../types'
import Lightbox from '../viewer/Lightbox'
import { LAYOUT, PALETTES } from './externalContentTheme'

/** ダウンロード中の表示を更新する間隔(ミリ秒)。 */
const POLL_INTERVAL_MS = 2000

/**
 * 作品の本文にある Mega・Rapidgator 等へのリンクと、そのデブリッドサービス経由の
 * ダウンロード状況。タスク実行時にダウンロードされなかったものを、ここから個別に
 * ダウンロードできる。保存した画像・動画は作品のページには混ぜず、この「外部
 * コンテンツ」の枠の中にリンクごとに表示する。リンクが無い作品では何も表示しない。作品を切り替えたときに
 * 前の作品のエラー表示が残らないよう、呼び出し側は`key`に作品のパスを渡すこと。
 */
export default function ExternalLinksSection({ path, tone = 'app' }: { path: string; tone?: keyof typeof PALETTES }) {
  const c = PALETTES[tone]
  const l = LAYOUT[tone]
  const { user } = useAuthState()
  const canDownload = user?.permissions.includes('tasks') ?? false
  const [data, setData] = useState<ExternalLinks | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  // 拡大表示中の画像(`null`は非表示)。
  const [lightbox, setLightbox] = useState<{ images: ExternalMedia[]; index: number } | null>(null)

  useEffect(() => {
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const load = () =>
      api
        .getExternalLinks(path)
        .then((next) => {
          if (cancelled) return
          setData(next)
          if (next.links.some((l) => l.status === 'queued' || l.status === 'running')) {
            timer = setTimeout(load, POLL_INTERVAL_MS)
          }
        })
        .catch(() => {
          if (!cancelled) setData(null)
        })
    void load()
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [path, reloadKey])

  if (!data || data.links.length === 0) return null

  const start = async (url: string) => {
    setError(null)
    try {
      await api.downloadExternalLink(path, url)
    } catch (e) {
      setError((e as Error).message)
    }
    setReloadKey((k) => k + 1)
  }

  return (
    <section
      data-testid="external-links"
      aria-label="外部コンテンツ"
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
          <CloudDownload size={l.title + 1} />
          外部コンテンツ(リンク{data.links.length}件)
        </div>
        <div style={{ marginTop: 2, fontSize: l.body, color: c.textTertiary }}>
          作品の本文にあるリンク先(Mega等)から保存したもの。作品のページとは別に表示します。
        </div>
      </div>
      {!data.configured && (
        <div style={{ fontSize: l.body, color: c.textTertiary }}>
          デブリッドサービスが未設定のため、ダウンロードできません(設定画面の「デブリッドサービス」で設定できます)。
        </div>
      )}
      {data.links.map((link) => (
        <div
          key={link.url}
          data-testid="external-link"
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 4,
            ...(l.flatLinks
              ? { paddingTop: l.gap, borderTop: `1px solid ${c.divider}` }
              : { padding: 8, borderRadius: 8, border: `1px solid ${c.border}`, background: c.card }),
          }}
        >
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
            <span style={{ fontSize: l.host, fontWeight: 600, flexShrink: 0 }}>{link.host}</span>
            <a
              href={link.url}
              target="_blank"
              rel="noreferrer noopener"
              title={link.url}
              style={{ fontSize: l.body, color: c.textTertiary, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
            >
              {link.url}
            </a>
          </div>
          <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 6 }}>
            <span
              data-testid="external-link-status"
              style={{ fontSize: l.body, color: link.status === 'failed' ? c.danger : c.textSecondary }}
            >
              {statusText(link)}
            </span>
            {link.status === 'done' && link.fileUrl ? (
              <a
                href={link.fileUrl}
                // ファイル名はサーバーが付ける(フォルダのリンクはzipにまとめて返すため)。
                download
                title={link.fileName ?? undefined}
                style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: l.body, color: c.accent, flexShrink: 0 }}
              >
                <Download size={12} />
                ファイルを保存
              </a>
            ) : (
              canDownload &&
              data.configured &&
              link.status !== 'queued' &&
              link.status !== 'running' && (
                <button
                  onClick={() => void start(link.url)}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 4,
                    fontSize: l.body,
                    padding: '3px 8px',
                    borderRadius: 6,
                    border: `1px solid ${c.border}`,
                    background: c.button,
                    color: c.text,
                    cursor: 'pointer',
                    flexShrink: 0,
                  }}
                >
                  {link.status === 'failed' ? <RotateCw size={12} /> : <Download size={12} />}
                  {link.status === 'failed' ? '再試行' : 'ダウンロード'}
                </button>
              )
            )}
          </div>
          {link.status === 'running' && (
            <div data-testid="external-link-progress">
              {link.receivedBytes !== null && link.totalBytes ? (
                <ProgressBar
                  current={link.receivedBytes}
                  total={link.totalBytes}
                  color={c.accent}
                  trackColor={c.border}
                  label="外部ファイルのダウンロードの進捗"
                />
              ) : (
                // リンクの解除中や、全体の大きさが分からない間は動くバーにする。
                <ProgressBar
                  current={0}
                  total={0}
                  indeterminate
                  color={c.accent}
                  trackColor={c.border}
                  label="外部ファイルのダウンロードの進捗"
                />
              )}
            </div>
          )}
          {link.status === 'done' && link.fileName && (
            <div style={{ fontSize: l.small, color: c.textFaint, wordBreak: 'break-all' }}>{link.fileName}</div>
          )}
          {link.status === 'failed' && link.error && (
            <div style={{ fontSize: l.small, color: c.textTertiary, wordBreak: 'break-all' }}>{link.error}</div>
          )}
          {link.media.length > 0 && (
            <MediaGrid
              media={link.media}
              tone={tone}
              onOpen={(images, index) => setLightbox({ images, index })}
            />
          )}
        </div>
      ))}
      {error && <div style={{ fontSize: l.body, color: c.danger }}>{error}</div>}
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

/** 1つのリンクから保存した画像・動画・テキストの一覧。画像は押すと拡大表示し、
 * 動画はその場で再生する。テキストは画像・動画の後ろに中身をそのまま出す。 */
export function MediaGrid({
  media,
  tone,
  onOpen,
}: {
  media: ExternalMedia[]
  tone: keyof typeof PALETTES
  onOpen: (images: ExternalMedia[], index: number) => void
}) {
  const visual = media.filter((m) => !m.isText)
  const texts = media.filter((m) => m.isText)
  return (
    <>
      {visual.length > 0 && <VisualGrid media={visual} tone={tone} onOpen={onOpen} />}
      {texts.map((m) => (
        <TextFile key={m.url} file={m} tone={tone} />
      ))}
    </>
  )
}

/** 画像・動画のタイル一覧。 */
function VisualGrid({
  media,
  tone,
  onOpen,
}: {
  media: ExternalMedia[]
  tone: keyof typeof PALETTES
  onOpen: (images: ExternalMedia[], index: number) => void
}) {
  const c = PALETTES[tone]
  const l = LAYOUT[tone]
  const images = media.filter((m) => !m.isVideo)
  return (
    <div
      data-testid="external-media"
      style={{
        display: 'grid',
        gridTemplateColumns: `repeat(auto-fill, minmax(${l.tileMin}, 1fr))`,
        gap: l.tileGap,
        marginTop: 4,
      }}
    >
      {media.map((m) => (
        <div
          key={m.url}
          title={m.name}
          style={{ position: 'relative', aspectRatio: '1 / 1', background: c.tile, borderRadius: 4, overflow: 'hidden' }}
        >
          {m.isVideo ? (
            <>
              <video
                src={m.url}
                controls
                preload="metadata"
                style={{ width: '100%', height: '100%', objectFit: 'contain', display: 'block' }}
              />
              <PlayCircle
                size={14}
                color={c.textSecondary}
                style={{ position: 'absolute', top: 4, left: 4, pointerEvents: 'none' }}
              />
            </>
          ) : (
            <button
              onClick={() => onOpen(images, images.indexOf(m))}
              aria-label={`${m.name}を拡大表示`}
              style={{
                display: 'block',
                width: '100%',
                height: '100%',
                border: 'none',
                padding: 0,
                background: 'transparent',
                cursor: 'zoom-in',
              }}
            >
              <img
                src={m.url}
                alt=""
                loading="lazy"
                style={{ width: '100%', height: '100%', objectFit: 'cover', display: 'block' }}
              />
            </button>
          )}
        </div>
      ))}
    </div>
  )
}

/** テキストファイル1つの中身。長いものは枠の中でスクロールさせ、先頭
 * `EXTERNAL_TEXT_MAX_BYTES`までだけを読む。 */
function TextFile({ file, tone }: { file: ExternalMedia; tone: keyof typeof PALETTES }) {
  const c = PALETTES[tone]
  const l = LAYOUT[tone]
  const [content, setContent] = useState<{ text: string; truncated: boolean } | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let cancelled = false
    api
      .getExternalText(file.url)
      .then((next) => {
        if (!cancelled) setContent(next)
      })
      .catch((e) => {
        if (!cancelled) setError((e as Error).message)
      })
    return () => {
      cancelled = true
    }
  }, [file.url])

  return (
    <div
      data-testid="external-text"
      style={{ marginTop: 4, border: `1px solid ${c.divider}`, borderRadius: 6, background: c.card, overflow: 'hidden' }}
    >
      <div
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 6,
          padding: '6px 10px',
          fontSize: l.body,
          color: c.textSecondary,
          borderBottom: `1px solid ${c.divider}`,
          wordBreak: 'break-all',
        }}
      >
        <FileText size={l.body + 1} style={{ flexShrink: 0 }} />
        {file.name}
      </div>
      <pre
        style={{
          margin: 0,
          padding: '8px 10px',
          maxHeight: tone === 'viewer' ? 360 : 200,
          overflow: 'auto',
          fontSize: l.body,
          lineHeight: 1.6,
          color: error ? c.danger : c.text,
          whiteSpace: 'pre-wrap',
          wordBreak: 'break-word',
        }}
      >
        {error ? `読み込めませんでした: ${error}` : content === null ? '読み込み中...' : content.text}
      </pre>
      {content?.truncated && (
        <div style={{ padding: '0 10px 6px', fontSize: l.small, color: c.textTertiary }}>
          先頭の{EXTERNAL_TEXT_MAX_BYTES / 1024}KBだけを表示しています(全体は「ファイルを保存」から取得できます)。
        </div>
      )}
    </div>
  )
}
