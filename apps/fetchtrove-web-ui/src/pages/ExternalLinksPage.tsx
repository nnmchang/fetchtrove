import { CloudDownload, Download, RotateCw } from 'lucide-react'
import { useEffect, useMemo, useState, type CSSProperties } from 'react'
import { Link } from 'react-router-dom'
import * as api from '../api'
import { useAuthState } from '../authManager'
import { isActive, statusText } from '../externalLinkStatus'
import { buttonStyle, inputStyle, pageContentStyle, selectStyle, smallButtonStyle } from '../styles'
import type { PendingExternalLink, PendingExternalLinks } from '../types'

/** 順番待ち・ダウンロード中のものがある間、状況を取り直す間隔(ミリ秒)。 */
const POLL_INTERVAL_MS = 2000

/** 作品ごとにまとめた未ダウンロードのリンク(一覧の並び=作品のタイトル順のまま)。 */
function groupByWork(links: PendingExternalLink[]): { path: string; title: string; links: PendingExternalLink[] }[] {
  const groups = new Map<string, { path: string; title: string; links: PendingExternalLink[] }>()
  for (const link of links) {
    const group = groups.get(link.path) ?? { path: link.path, title: link.title, links: [] }
    group.links.push(link)
    groups.set(link.path, group)
  }
  return [...groups.values()]
}

/**
 * ライブラリ全体の、まだダウンロードしていない外部リンク(Mega等)の一覧。
 * 作品ごとに詳細を開かなくても、ここで選んでまとめてダウンロードできる。
 * ダウンロードを終えたリンクは一覧から消える(保存したものは作品の詳細で見る)。
 */
export default function ExternalLinksPage() {
  useEffect(() => {
    document.title = '外部リンク - FetchTrove'
  }, [])

  const { user } = useAuthState()
  const canDownload = user?.permissions.includes('tasks') ?? false
  const [data, setData] = useState<PendingExternalLinks | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [reloadKey, setReloadKey] = useState(0)
  const [query, setQuery] = useState('')
  const [host, setHost] = useState('')
  const [selected, setSelected] = useState<Set<string>>(new Set())
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    let cancelled = false
    let timer: ReturnType<typeof setTimeout> | undefined
    const load = () =>
      api
        .getPendingExternalLinks()
        .then((next) => {
          if (cancelled) return
          setData(next)
          setLoadError(null)
          if (next.links.some(isActive)) timer = setTimeout(load, POLL_INTERVAL_MS)
        })
        .catch((e) => {
          if (!cancelled) setLoadError((e as Error).message)
        })
    void load()
    return () => {
      cancelled = true
      clearTimeout(timer)
    }
  }, [reloadKey])

  const links = useMemo(() => data?.links ?? [], [data])
  const hosts = useMemo(() => [...new Set(links.map((l) => l.host))].sort(), [links])
  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    return links.filter(
      (l) =>
        (!host || l.host === host) && (!q || l.title.toLowerCase().includes(q) || l.url.toLowerCase().includes(q)),
    )
  }, [links, query, host])
  const groups = useMemo(() => groupByWork(filtered), [filtered])

  const enabled = canDownload && (data?.configured ?? false)
  // 選べるのは、絞り込みで見えている、順番待ち・ダウンロード中でないもの。
  const selectable = filtered.filter((l) => !isActive(l))
  const selectedLinks = selectable.filter((l) => selected.has(l.url))
  const allSelected = selectable.length > 0 && selectedLinks.length === selectable.length

  const toggle = (url: string) =>
    setSelected((current) => {
      const next = new Set(current)
      if (next.has(url)) next.delete(url)
      else next.add(url)
      return next
    })

  const start = async (targets: PendingExternalLink[]) => {
    if (targets.length === 0) return
    setSubmitting(true)
    setMessage(null)
    try {
      const { queued, skipped } = await api.downloadExternalLinks(targets.map(({ path, url }) => ({ path, url })))
      setMessage({
        text: `${queued}件をダウンロード待ちに追加しました${skipped > 0 ? `(${skipped}件は既にダウンロード中・済み)` : ''}。`,
        error: false,
      })
      setSelected((current) => {
        const next = new Set(current)
        for (const t of targets) next.delete(t.url)
        return next
      })
    } catch (e) {
      setMessage({ text: (e as Error).message, error: true })
    }
    setSubmitting(false)
    setReloadKey((k) => k + 1)
  }

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <span style={iconBadgeStyle}>
            <CloudDownload size={15} />
          </span>
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>未ダウンロードの外部リンク</h1>
          {data && (
            <span data-testid="pending-count" style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {links.length}件
            </span>
          )}
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          作品の本文にあるリンク先(Mega等)のうち、まだ保存していないものです。作品一覧の索引から集めるため、新しく保存した作品が出ない場合は「一覧の更新」を行ってください。保存し終えたリンクは一覧から消え、作品の詳細で見られます。
        </div>

        {data && !data.configured && (
          <div data-testid="debrid-not-configured" style={{ ...noticeStyle, color: 'var(--text-secondary)' }}>
            デブリッドサービスが未設定のため、ダウンロードできません(<Link to="/settings">設定画面</Link>の「デブリッドサービス」で設定できます)。
          </div>
        )}
        {loadError && <div style={{ color: 'var(--danger)', fontSize: 13 }}>{loadError}</div>}

        {!data && !loadError && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}

        {data && links.length === 0 && (
          <div data-testid="pending-empty" style={{ ...noticeStyle, color: 'var(--text-tertiary)' }}>
            未ダウンロードの外部リンクはありません。
          </div>
        )}

        {links.length > 0 && (
          <>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
              <input
                aria-label="作品名・URLで絞り込み"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                placeholder="作品名・URLで絞り込み"
                style={{ ...inputStyle, flex: 1, minWidth: 160 }}
              />
              <select
                aria-label="サービスで絞り込み"
                value={host}
                onChange={(e) => setHost(e.target.value)}
                style={{ ...selectStyle, minWidth: 0, maxWidth: 200 }}
              >
                <option value="">すべてのサービス</option>
                {hosts.map((h) => (
                  <option key={h} value={h}>
                    {h}
                  </option>
                ))}
              </select>
            </div>

            {enabled && (
              <div style={{ display: 'flex', gap: 10, flexWrap: 'wrap', alignItems: 'center' }}>
                <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13, cursor: 'pointer' }}>
                  <input
                    type="checkbox"
                    checked={allSelected}
                    disabled={selectable.length === 0}
                    onChange={() =>
                      setSelected((current) => {
                        const next = new Set(current)
                        for (const l of selectable) {
                          if (allSelected) next.delete(l.url)
                          else next.add(l.url)
                        }
                        return next
                      })
                    }
                  />
                  表示中をすべて選択
                </label>
                <button
                  onClick={() => void start(selectedLinks)}
                  disabled={selectedLinks.length === 0 || submitting}
                  style={{
                    ...buttonStyle,
                    display: 'flex',
                    alignItems: 'center',
                    gap: 6,
                    background: 'var(--accent)',
                    borderColor: 'var(--accent)',
                    color: '#fff',
                    fontWeight: 600,
                    opacity: selectedLinks.length === 0 || submitting ? 0.6 : 1,
                  }}
                >
                  <Download size={14} />
                  選択した{selectedLinks.length}件をダウンロード
                </button>
              </div>
            )}
            {message && (
              <div
                role="status"
                style={{ fontSize: 13, color: message.error ? 'var(--danger)' : 'var(--text-secondary)' }}
              >
                {message.text}
              </div>
            )}

            {groups.length === 0 && (
              <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>条件に合うリンクはありません。</div>
            )}
            <div style={{ display: 'flex', flexDirection: 'column', gap: 10 }}>
              {groups.map((group) => (
                <section key={group.path} data-testid="pending-work" aria-label={group.title} style={cardStyle}>
                  <Link
                    to={`/viewer?path=${encodeURIComponent(group.path)}`}
                    style={{ fontSize: 13, fontWeight: 600, color: 'var(--text)', overflowWrap: 'anywhere' }}
                  >
                    {group.title}
                  </Link>
                  {group.links.map((link) => (
                    <LinkRow
                      key={link.url}
                      link={link}
                      enabled={enabled}
                      checked={selected.has(link.url)}
                      onToggle={() => toggle(link.url)}
                      onDownload={() => void start([link])}
                      busy={submitting}
                    />
                  ))}
                </section>
              ))}
            </div>
          </>
        )}
      </div>
    </div>
  )
}

function LinkRow({
  link,
  enabled,
  checked,
  onToggle,
  onDownload,
  busy,
}: {
  link: PendingExternalLink
  enabled: boolean
  checked: boolean
  onToggle: () => void
  onDownload: () => void
  busy: boolean
}) {
  const active = isActive(link)
  return (
    <div
      data-testid="pending-link"
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 8,
        paddingTop: 8,
        borderTop: '1px solid var(--border)',
        flexWrap: 'wrap',
      }}
    >
      {enabled && (
        <input
          type="checkbox"
          aria-label={`${link.url}を選択`}
          checked={checked && !active}
          disabled={active}
          onChange={onToggle}
        />
      )}
      <div style={{ display: 'flex', flexDirection: 'column', gap: 2, flex: 1, minWidth: 0 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6, minWidth: 0 }}>
          <span style={{ fontSize: 12, fontWeight: 600, flexShrink: 0 }}>{link.host}</span>
          <a
            href={link.url}
            target="_blank"
            rel="noreferrer noopener"
            title={link.url}
            style={{
              fontSize: 12,
              color: 'var(--text-tertiary)',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {link.url}
          </a>
        </div>
        <span
          data-testid="pending-link-status"
          title={link.error ?? undefined}
          style={{ fontSize: 12, color: link.status === 'failed' ? 'var(--danger)' : 'var(--text-secondary)' }}
        >
          {statusText(link)}
          {link.status === 'failed' && link.error ? `: ${link.error}` : ''}
        </span>
      </div>
      {enabled && !active && (
        <button
          onClick={onDownload}
          disabled={busy}
          style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 4, flexShrink: 0 }}
        >
          {link.status === 'failed' ? <RotateCw size={12} /> : <Download size={12} />}
          {link.status === 'failed' ? '再試行' : 'ダウンロード'}
        </button>
      )}
    </div>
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

const cardStyle: CSSProperties = {
  padding: 12,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 8,
}

const noticeStyle: CSSProperties = {
  padding: 12,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  fontSize: 13,
}
