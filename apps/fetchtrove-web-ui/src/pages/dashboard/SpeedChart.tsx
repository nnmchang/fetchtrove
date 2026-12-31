import { useEffect, useRef, useState, type PointerEvent } from 'react'
import { niceSpeedTicks, type SpeedPoint } from '../../dashboardStats'
import { formatSpeed } from '../../taskUtils'

const HEIGHT = 180
const MARGIN = { top: 10, right: 12, bottom: 22, left: 64 }
const LINE_COLOR = 'var(--accent)'

/** ダウンロード速度の推移(折れ線+薄い面)。`windowSecs`秒前から今までを
 * 横軸に取り、ホバーした位置の時刻と速度をツールチップで出す。 */
export default function SpeedChart({ points, now, windowSecs }: { points: SpeedPoint[]; now: number; windowSecs: number }) {
  const containerRef = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(600)
  const [hover, setHover] = useState<SpeedPoint | null>(null)

  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    const observer = new ResizeObserver(([entry]) => setWidth(Math.max(240, entry.contentRect.width)))
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  const plotW = width - MARGIN.left - MARGIN.right
  const plotH = HEIGHT - MARGIN.top - MARGIN.bottom
  const ticks = niceSpeedTicks(Math.max(0, ...points.map((p) => p.bps)))
  const yMax = ticks[ticks.length - 1]
  const startAt = now - windowSecs
  const x = (at: number) => MARGIN.left + ((at - startAt) / windowSecs) * plotW
  const y = (bps: number) => MARGIN.top + plotH - (bps / yMax) * plotH
  const baseline = y(0)

  const linePath = points.map((p, i) => `${i === 0 ? 'M' : 'L'}${x(p.at).toFixed(1)},${y(p.bps).toFixed(1)}`).join('')
  const areaPath =
    points.length > 0
      ? `${linePath}L${x(points[points.length - 1].at).toFixed(1)},${baseline}L${x(points[0].at).toFixed(1)},${baseline}Z`
      : ''
  const timeTicks = [windowSecs, windowSecs / 2, 0].map((ago) => ({
    at: now - ago,
    label: ago === 0 ? '今' : `${Math.round(ago / 60)}分前`,
  }))

  const onPointerMove = (e: PointerEvent<SVGRectElement>) => {
    if (points.length === 0) return
    const rect = e.currentTarget.getBoundingClientRect()
    const at = startAt + ((e.clientX - rect.left) / rect.width) * windowSecs
    let nearest = points[0]
    for (const p of points) if (Math.abs(p.at - at) < Math.abs(nearest.at - at)) nearest = p
    setHover(nearest)
  }

  const last = points[points.length - 1]
  const tooltipLeft = hover ? Math.min(Math.max(x(hover.at), MARGIN.left + 60), width - 70) : 0

  return (
    <div ref={containerRef} style={{ position: 'relative', width: '100%' }}>
      <svg width={width} height={HEIGHT} role="img" aria-label="直近10分間のダウンロード速度の推移" style={{ display: 'block' }}>
        {ticks.map((t) => (
          <g key={t}>
            <line
              x1={MARGIN.left}
              x2={width - MARGIN.right}
              y1={y(t)}
              y2={y(t)}
              stroke={t === 0 ? 'var(--border-strong)' : 'var(--border)'}
              strokeWidth={1}
              shapeRendering="crispEdges"
            />
            <text
              x={MARGIN.left - 8}
              y={y(t)}
              dy="0.32em"
              textAnchor="end"
              fontSize={11}
              fill="var(--text-tertiary)"
              style={{ fontVariantNumeric: 'tabular-nums' }}
            >
              {formatSpeed(t)}
            </text>
          </g>
        ))}
        {timeTicks.map((t, i) => (
          <text
            key={t.label}
            x={x(t.at)}
            y={HEIGHT - 6}
            textAnchor={i === 0 ? 'start' : i === timeTicks.length - 1 ? 'end' : 'middle'}
            fontSize={11}
            fill="var(--text-tertiary)"
          >
            {t.label}
          </text>
        ))}
        <path d={areaPath} fill={LINE_COLOR} fillOpacity={0.1} />
        <path d={linePath} fill="none" stroke={LINE_COLOR} strokeWidth={2} strokeLinejoin="round" strokeLinecap="round" />
        {last && !hover && (
          <circle cx={x(last.at)} cy={y(last.bps)} r={4} fill={LINE_COLOR} stroke="var(--surface)" strokeWidth={2} />
        )}
        {hover && (
          <g pointerEvents="none">
            <line x1={x(hover.at)} x2={x(hover.at)} y1={MARGIN.top} y2={baseline} stroke="var(--text-faint)" strokeWidth={1} />
            <circle cx={x(hover.at)} cy={y(hover.bps)} r={4} fill={LINE_COLOR} stroke="var(--surface)" strokeWidth={2} />
          </g>
        )}
        <rect
          x={MARGIN.left}
          y={MARGIN.top}
          width={Math.max(0, plotW)}
          height={plotH}
          fill="transparent"
          onPointerMove={onPointerMove}
          onPointerLeave={() => setHover(null)}
        />
      </svg>
      {hover && (
        <div
          role="tooltip"
          style={{
            position: 'absolute',
            top: 0,
            left: tooltipLeft,
            transform: 'translateX(-50%)',
            pointerEvents: 'none',
            padding: '4px 8px',
            borderRadius: 6,
            border: '1px solid var(--border-strong)',
            background: 'var(--surface)',
            fontSize: 12,
            whiteSpace: 'nowrap',
            boxShadow: '0 2px 8px rgba(0,0,0,0.12)',
          }}
        >
          <span style={{ color: 'var(--text-tertiary)' }}>{new Date(hover.at * 1000).toLocaleTimeString('ja-JP')}</span>{' '}
          <strong style={{ color: 'var(--text)' }}>{formatSpeed(hover.bps)}</strong>
        </div>
      )}
    </div>
  )
}
