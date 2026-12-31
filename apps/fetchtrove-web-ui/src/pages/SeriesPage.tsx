import { BookOpen, ChevronLeft, Layers } from 'lucide-react'
import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties, type ReactNode } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import * as api from '../api'
import { useAuthState } from '../authManager'
import { useLibraryState } from '../libraryManager'
import { pageCountLabel } from '../pageCountLabel'
import { readStatus } from '../readProgress'
import { seriesHref } from '../series'
import { smallButtonStyle } from '../styles'
import type { SeriesSummary, WorkEntry } from '../types'

/** シリーズの一覧と、開いたシリーズの作品(巻の順)。 */
export default function SeriesPage() {
  const lib = useLibraryState()
  const [params] = useSearchParams()
  const dir = params.get('dir') || lib.dir
  const name = params.get('name')

  useEffect(() => {
    document.title = `${name ?? 'シリーズ'} - FetchTrove`
  }, [name])

  // 開く先が変わったら、前の内容を残さず読み直す。
  return name === null ? <SeriesList key={dir} dir={dir} /> : <SeriesWorks key={`${dir}\n${name}`} dir={dir} name={name} />
}

/** `load`の結果。読み終えるまで`data`は`null`。 */
function useLoaded<T>(load: () => Promise<T>) {
  const [data, setData] = useState<T | null>(null)
  const [error, setError] = useState<string | null>(null)
  const loadRef = useRef(load)
  useEffect(() => {
    let left = false
    loadRef
      .current()
      .then((result) => !left && setData(result))
      .catch((e) => !left && setError((e as Error).message))
    return () => {
      left = true
    }
  }, [])
  return { data, error }
}

/** シリーズを開いて戻ったときに復元する、一覧のスクロール位置。 */
let listScrollTop = 0

function SeriesList({ dir }: { dir: string }) {
  const { user } = useAuthState()
  const { data: series, error } = useLoaded<SeriesSummary[]>(() => api.listSeries(dir))
  const scrollRef = useRef<HTMLDivElement>(null)
  useLayoutEffect(() => {
    if (series && scrollRef.current) scrollRef.current.scrollTop = listScrollTop
  }, [series])

  return (
    <div
      ref={scrollRef}
      onScroll={(e) => {
        if (series) listScrollTop = e.currentTarget.scrollTop
      }}
      style={pageStyle}
    >
      <div style={{ display: 'flex', alignItems: 'baseline', gap: 8 }}>
        <h1 style={headingStyle}>シリーズ</h1>
        {series && <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{series.length}件</span>}
      </div>
      <LoadState loading={!series} error={error} />
      {series?.length === 0 && (
        <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
          まだありません。
          {user?.permissions.includes('tasks') && (
            <>
              <Link to="/library" style={{ color: 'var(--accent)' }}>
                作品一覧
              </Link>の「編集」で作品を選び、「シリーズを設定」から作れます。
            </>
          )}
        </div>
      )}
      {series && series.length > 0 && (
        <ul aria-label="シリーズの一覧" style={gridStyle}>
          {series.map((s) => (
            <li key={s.name}>
              <Card to={seriesHref(dir, s.name)} thumbnailUrl={s.thumbnailUrl} badge={<><Layers size={12} />{s.count}</>} title={s.name}>
                {s.count}作品
              </Card>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

function SeriesWorks({ dir, name }: { dir: string; name: string }) {
  const { data: works, error } = useLoaded<WorkEntry[]>(() => api.listSeriesWorks(dir, name))
  return (
    <div style={pageStyle}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, minWidth: 0 }}>
        <Link
          to={seriesHref(dir)}
          style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 2, flexShrink: 0, textDecoration: 'none' }}
        >
          <ChevronLeft size={14} />
          シリーズ
        </Link>
        <h1 style={{ ...headingStyle, minWidth: 0, overflowWrap: 'anywhere' }}>{name}</h1>
        {works && <span style={{ fontSize: 12, color: 'var(--text-tertiary)', flexShrink: 0 }}>{works.length}作品</span>}
      </div>
      <LoadState loading={!works} error={error} />
      {works?.length === 0 && (
        <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>このシリーズの作品はありません。</div>
      )}
      {works && works.length > 0 && (
        <ul aria-label={`${name}の作品`} style={gridStyle}>
          {works.map((work) => (
            <li key={work.path}>
              <Card
                to={`/viewer?path=${encodeURIComponent(work.path)}`}
                thumbnailUrl={work.thumbnailUrl}
                badge={work.seriesNumber}
                title={work.title}
              >
                {readingLabel(work)}
              </Card>
            </li>
          ))}
        </ul>
      )}
    </div>
  )
}

function readingLabel(work: WorkEntry): string {
  const pages = work.kind === 'video' ? '動画' : pageCountLabel(work.pageCount)
  switch (readStatus(work)) {
    case 'done':
      return `${pages} · 読了`
    case 'reading':
      return `${pages} · ${work.lastReadPage}ページまで`
    default:
      return pages
  }
}

function LoadState({ loading, error }: { loading: boolean; error: string | null }) {
  if (error) return <div role="alert" style={{ fontSize: 13, color: 'var(--danger)' }}>{error}</div>
  if (!loading) return null
  return <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>
}

function Card({
  to,
  thumbnailUrl,
  badge,
  title,
  children,
}: {
  to: string
  thumbnailUrl: string | null
  /** 画像の左上に出す、巻か作品数。 */
  badge: ReactNode
  title: string
  children: ReactNode
}) {
  return (
    <Link to={to} style={cardStyle}>
      <div style={thumbnailStyle}>
        {thumbnailUrl ? (
          <img
            src={thumbnailUrl}
            alt=""
            loading="lazy"
            decoding="async"
            style={{ width: '100%', height: '100%', objectFit: 'cover' }}
          />
        ) : (
          <BookOpen size={32} color="var(--text-tertiary)" />
        )}
        {badge && <span style={badgeStyle}>{badge}</span>}
      </div>
      <div style={{ padding: 10 }}>
        <div style={titleStyle}>{title}</div>
        <div style={{ fontSize: 11, color: 'var(--text-tertiary)', marginTop: 2 }}>{children}</div>
      </div>
    </Link>
  )
}

const pageStyle: CSSProperties = {
  height: '100%',
  overflow: 'auto',
  boxSizing: 'border-box',
  padding: 16,
  display: 'flex',
  flexDirection: 'column',
  gap: 12,
}
const headingStyle: CSSProperties = { fontSize: 15, fontWeight: 600, margin: 0 }
const gridStyle: CSSProperties = {
  listStyle: 'none',
  margin: 0,
  padding: 0,
  display: 'grid',
  // スマホ幅でも3列並ぶようにする(作品一覧と同じ)。
  gridTemplateColumns: 'repeat(auto-fill, minmax(min(150px, calc((100% - 32px) / 3)), 1fr))',
  gap: 16,
}
const cardStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  height: '100%',
  boxSizing: 'border-box',
  border: '1px solid var(--border)',
  borderRadius: 8,
  overflow: 'hidden',
  background: 'var(--surface)',
  color: 'var(--text)',
  textDecoration: 'none',
}
const thumbnailStyle: CSSProperties = {
  position: 'relative',
  aspectRatio: '3 / 4',
  background: 'var(--surface-alt)',
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
}
const badgeStyle: CSSProperties = {
  position: 'absolute',
  top: 6,
  left: 6,
  maxWidth: 'calc(100% - 12px)',
  boxSizing: 'border-box',
  display: 'flex',
  alignItems: 'center',
  gap: 4,
  fontSize: 12,
  fontWeight: 600,
  color: '#fff',
  background: 'rgba(0, 0, 0, 0.65)',
  padding: '2px 8px',
  borderRadius: 10,
  overflow: 'hidden',
}
const titleStyle: CSSProperties = {
  fontSize: 13,
  fontWeight: 600,
  lineHeight: 1.3,
  display: '-webkit-box',
  WebkitLineClamp: 2,
  WebkitBoxOrient: 'vertical',
  overflow: 'hidden',
  overflowWrap: 'anywhere',
}
