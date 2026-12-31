import { RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { getLogs } from '../api'
import { selectStyle, smallButtonStyle } from '../styles'

const LINE_OPTIONS = [200, 500, 1000, 2000, 5000]
const AUTO_REFRESH_INTERVAL_MS = 5000

export default function LogsPage() {
  const [lines, setLines] = useState<string[]>([])
  const [lineCount, setLineCount] = useState(500)
  const [autoRefresh, setAutoRefresh] = useState(false)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const scrollRef = useRef<HTMLDivElement>(null)

  useEffect(() => {
    document.title = 'ログ - FetchTrove'
  }, [])

  const load = useCallback(() => {
    getLogs(lineCount)
      .then((rows) => {
        setLines(rows)
        setError(null)
      })
      .catch((e) => setError((e as Error).message))
      .finally(() => setLoading(false))
  }, [lineCount])

  useEffect(load, [load])

  useEffect(() => {
    if (!autoRefresh) return
    const id = setInterval(load, AUTO_REFRESH_INTERVAL_MS)
    return () => clearInterval(id)
  }, [autoRefresh, load])

  // 新しい行が届いたら末尾(最新のログ)までスクロールする。
  useEffect(() => {
    const el = scrollRef.current
    if (el) el.scrollTop = el.scrollHeight
  }, [lines])

  return (
    <div
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 12,
        height: '100%',
        overflow: 'hidden',
        background: 'var(--bg)',
        padding: 16,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 10, flexWrap: 'wrap' }}>
        <div style={{ fontSize: 15, fontWeight: 600 }}>ログ</div>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, marginLeft: 'auto', flexWrap: 'wrap' }}>
          <select value={lineCount} onChange={(e) => setLineCount(Number(e.target.value))} style={selectStyle}>
            {LINE_OPTIONS.map((n) => (
              <option key={n} value={n}>
                末尾{n}行
              </option>
            ))}
          </select>
          <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13, color: 'var(--text-secondary)' }}>
            <input type="checkbox" checked={autoRefresh} onChange={(e) => setAutoRefresh(e.target.checked)} />
            自動更新
          </label>
          <button onClick={load} style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
            <RefreshCw size={13} />
            更新
          </button>
        </div>
      </div>

      {error && <div style={{ color: 'var(--danger)' }}>{error}</div>}
      {loading && !error && <div style={{ color: 'var(--text-tertiary)' }}>読み込み中...</div>}

      {!loading && !error && (
        <div
          ref={scrollRef}
          style={{
            flex: 1,
            minHeight: 0,
            overflow: 'auto',
            background: '#1a1a1f',
            color: '#d4d4d8',
            borderRadius: 8,
            padding: 12,
          }}
        >
          {lines.length === 0 ? (
            <div style={{ color: '#888' }}>ログはまだありません。</div>
          ) : (
            <pre
              style={{
                margin: 0,
                fontFamily: 'ui-monospace, SFMono-Regular, Menlo, Consolas, monospace',
                fontSize: 12,
                lineHeight: 1.6,
                whiteSpace: 'pre-wrap',
                wordBreak: 'break-all',
              }}
            >
              {lines.join('\n')}
            </pre>
          )}
        </div>
      )}
    </div>
  )
}
