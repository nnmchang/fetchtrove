import { useEffect, useRef, useState } from 'react'
import { formatBytes, formatDuration, niceSpeedTicks, PROXY_STATE_COLOR, PROXY_STATE_LABELS, proxyState, type ProxyState } from '../../dashboardStats'
import type { ProxyUsage } from '../../types'

const BAR_AREA_HEIGHT = 96
const STRIP_HEIGHT = 6
const STRIP_GAP = 4
const MARGIN = { top: 8, right: 4, bottom: 4, left: 56 }
const HEIGHT = MARGIN.top + BAR_AREA_HEIGHT + STRIP_GAP + STRIP_HEIGHT + MARGIN.bottom
const BAR_COLOR = 'var(--accent)'

const STATE_ORDER: ProxyState[] = ['active', 'idle', 'unused', 'benched']

/**
 * プロキシごとの直近1分の転送量(縦棒)と状態(棒の下の色帯)。大きなファイルは1回の
 * リクエストで長く受信し続けるため、リクエスト数ではなく転送量で使われ方を見せる。WebShareだと
 * 数十〜百件になるため、1件1行の一覧ではなく1件1本の棒に詰め、詳細はホバーで出す。
 * `proxies`は表示順に並べ替え済みで、直接の通信(`label`が`null`)を含まないこと。
 */
export default function ProxyUsageChart({ proxies, now }: { proxies: ProxyUsage[]; now: number }) {
  const containerRef = useRef<HTMLDivElement>(null)
  const [width, setWidth] = useState(600)
  const [hover, setHover] = useState<number | null>(null)

  useEffect(() => {
    const el = containerRef.current
    if (!el) return
    const observer = new ResizeObserver(([entry]) => setWidth(Math.max(200, entry.contentRect.width)))
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  const plotW = width - MARGIN.left - MARGIN.right
  const ticks = niceSpeedTicks(Math.max(0, ...proxies.map((p) => p.bytesLastMinute)))
  const yMax = ticks[ticks.length - 1]
  const baseline = MARGIN.top + BAR_AREA_HEIGHT
  const y = (n: number) => baseline - (n / yMax) * BAR_AREA_HEIGHT
  const slot = plotW / Math.max(1, proxies.length)
  // 棒の間は2px空けるが、件数が多く細くなりすぎる場合は詰める。
  const gap = slot >= 6 ? 2 : slot >= 3 ? 1 : 0
  const barW = Math.max(1, Math.min(slot - gap, 28))
  const barX = (i: number) => MARGIN.left + i * slot + (slot - barW) / 2

  const counts = STATE_ORDER.map((state) => ({ state, count: proxies.filter((p) => proxyState(p) === state).length }))
  const hovered = hover != null ? proxies[hover] : null
  const tooltipLeft = hover != null ? Math.min(Math.max(barX(hover) + barW / 2, 110), width - 110) : 0

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 8 }}>
      <div ref={containerRef} style={{ position: 'relative', width: '100%' }}>
        <svg
          width={width}
          height={HEIGHT}
          role="img"
          aria-label={`プロキシごとの直近1分の転送量(${proxies.length}件)`}
          style={{ display: 'block' }}
          onPointerLeave={() => setHover(null)}
        >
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
                x={MARGIN.left - 6}
                y={y(t)}
                dy="0.32em"
                textAnchor="end"
                fontSize={11}
                fill="var(--text-tertiary)"
                style={{ fontVariantNumeric: 'tabular-nums' }}
              >
                {formatBytes(t)}
              </text>
            </g>
          ))}
          {proxies.map((p, i) => {
            const h = baseline - y(p.bytesLastMinute)
            const dim = hover != null && hover !== i ? 0.4 : 1
            return (
              <g key={p.label ?? i} opacity={dim}>
                {h > 0 && (
                  <path d={barPath(barX(i), baseline, barW, h)} fill={BAR_COLOR} />
                )}
                <rect
                  x={barX(i)}
                  y={baseline + STRIP_GAP}
                  width={barW}
                  height={STRIP_HEIGHT}
                  rx={Math.min(2, barW / 2)}
                  fill={PROXY_STATE_COLOR[proxyState(p)]}
                />
                {/* 当たり判定は棒より広く、列全体にする。 */}
                <rect
                  x={MARGIN.left + i * slot}
                  y={MARGIN.top}
                  width={slot}
                  height={BAR_AREA_HEIGHT + STRIP_GAP + STRIP_HEIGHT}
                  fill="transparent"
                  onPointerEnter={() => setHover(i)}
                />
              </g>
            )
          })}
        </svg>
        {hovered && (
          <div
            role="tooltip"
            style={{
              position: 'absolute',
              bottom: HEIGHT - MARGIN.top + 4,
              left: tooltipLeft,
              transform: 'translateX(-50%)',
              pointerEvents: 'none',
              padding: '6px 10px',
              borderRadius: 6,
              border: '1px solid var(--border-strong)',
              background: 'var(--surface)',
              fontSize: 12,
              whiteSpace: 'nowrap',
              boxShadow: '0 2px 8px rgba(0,0,0,0.12)',
              display: 'flex',
              flexDirection: 'column',
              gap: 2,
              zIndex: 1,
            }}
          >
            <span style={{ fontFamily: 'monospace', color: 'var(--text)' }}>{hovered.label}</span>
            <span style={{ color: 'var(--text-secondary)' }}>
              {PROXY_STATE_LABELS[proxyState(hovered)]}
              {hovered.benchedSecs != null && ` 残り${formatDuration(hovered.benchedSecs)}`}
            </span>
            <span style={{ fontVariantNumeric: 'tabular-nums' }}>
              直近1分 <strong>{formatBytes(hovered.bytesLastMinute)}</strong>・{hovered.requestsLastMinute}件
            </span>
            <span style={{ fontVariantNumeric: 'tabular-nums', color: 'var(--text-secondary)' }}>
              累計 {formatBytes(hovered.bytesTotal)}・{hovered.requestsTotal}件
              {hovered.rateLimited > 0 && `・429 ${hovered.rateLimited}件`}
              {hovered.errors > 0 && `・失敗 ${hovered.errors}件`}
            </span>
            <span style={{ color: 'var(--text-tertiary)' }}>
              {hovered.lastUsed == null ? '一度も使っていません' : `最後の使用 ${formatDuration(Math.max(0, now - hovered.lastUsed))}前`}
            </span>
          </div>
        )}
      </div>
      <ul
        aria-label="プロキシの状態の内訳"
        style={{ listStyle: 'none', margin: 0, padding: 0, display: 'flex', flexWrap: 'wrap', gap: '4px 14px', fontSize: 12 }}
      >
        <li style={{ display: 'flex', alignItems: 'center', gap: 6, color: 'var(--text-secondary)' }}>
          <span style={{ width: 10, height: 10, borderRadius: 2, background: BAR_COLOR }} />
          棒: 直近1分の転送量
        </li>
        {counts.map(({ state, count }) => (
          <li
            key={state}
            style={{ display: 'flex', alignItems: 'center', gap: 6, color: count === 0 ? 'var(--text-tertiary)' : 'var(--text-secondary)' }}
          >
            <span style={{ width: 10, height: 4, borderRadius: 2, background: PROXY_STATE_COLOR[state] }} />
            {PROXY_STATE_LABELS[state]}
            <span style={{ fontVariantNumeric: 'tabular-nums', fontWeight: 600, color: count === 0 ? undefined : 'var(--text)' }}>
              {count}件
            </span>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** 上端だけ角を丸めた棒(底は基線に揃える)。 */
function barPath(x: number, baseline: number, w: number, h: number): string {
  const r = Math.min(4, w / 2, h)
  const top = baseline - h
  return `M${x},${baseline}V${top + r}Q${x},${top} ${x + r},${top}H${x + w - r}Q${x + w},${top} ${x + w},${top + r}V${baseline}Z`
}
