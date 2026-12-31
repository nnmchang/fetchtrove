import { CheckCircle2, CircleDashed, Clock, PlayCircle, XCircle, type LucideIcon } from 'lucide-react'
import { useState } from 'react'
import { TASK_STATE_LABELS, TASK_STATE_ORDER, type TaskState } from '../../dashboardStats'

const SIZE = 160
const OUTER = 76
const INNER = 52

/** 状態ごとの色とアイコン。状態色は色だけで意味を伝えないよう、凡例では
 * 必ずアイコン+ラベル+件数と組にする。 */
const TASK_STATE_STYLE: Record<TaskState, { color: string; icon: LucideIcon }> = {
  running: { color: 'var(--info)', icon: PlayCircle },
  queued: { color: 'var(--warning)', icon: Clock },
  failed: { color: 'var(--danger)', icon: XCircle },
  succeeded: { color: 'var(--success)', icon: CheckCircle2 },
  never: { color: 'var(--text-faint)', icon: CircleDashed },
}

function arcPath(start: number, end: number): string {
  // 1周ぶん(1状態だけ)のときはSVGの円弧が始点=終点で描けないため、わずかに欠かす。
  const sweep = Math.min(end - start, Math.PI * 2 - 1e-4)
  const stop = start + sweep
  const large = sweep > Math.PI ? 1 : 0
  const pt = (r: number, a: number) => `${(SIZE / 2 + r * Math.sin(a)).toFixed(2)},${(SIZE / 2 - r * Math.cos(a)).toFixed(2)}`
  return [
    `M${pt(OUTER, start)}`,
    `A${OUTER},${OUTER} 0 ${large} 1 ${pt(OUTER, stop)}`,
    `L${pt(INNER, stop)}`,
    `A${INNER},${INNER} 0 ${large} 0 ${pt(INNER, start)}`,
    'Z',
  ].join('')
}

/** タスクの状態の内訳(ドーナツ+凡例)。中央に総数を出す。 */
export default function StatusDonut({ counts }: { counts: Record<TaskState, number> }) {
  const [focused, setHover] = useState<TaskState | null>(null)
  const total = TASK_STATE_ORDER.reduce((sum, s) => sum + counts[s], 0)

  let angle = 0
  const segments = TASK_STATE_ORDER.filter((s) => counts[s] > 0).map((state) => {
    const start = angle
    angle += (counts[state] / total) * Math.PI * 2
    return { state, d: arcPath(start, angle) }
  })

  return (
    <div style={{ display: 'flex', flexWrap: 'wrap', alignItems: 'center', gap: 20 }}>
      <svg width={SIZE} height={SIZE} role="img" aria-label="タスクの状態の内訳" style={{ flexShrink: 0 }}>
        {total === 0 ? (
          <circle cx={SIZE / 2} cy={SIZE / 2} r={(OUTER + INNER) / 2} fill="none" stroke="var(--border)" strokeWidth={OUTER - INNER} />
        ) : (
          segments.map(({ state, d }) => (
            <path
              key={state}
              d={d}
              fill={TASK_STATE_STYLE[state].color}
              stroke="var(--surface)"
              strokeWidth={segments.length > 1 ? 2 : 0}
              strokeLinejoin="round"
              opacity={focused && focused !== state ? 0.35 : 1}
              onPointerEnter={() => setHover(state)}
              onPointerLeave={() => setHover(null)}
            >
              <title>{`${TASK_STATE_LABELS[state]}: ${counts[state]}件`}</title>
            </path>
          ))
        )}
        <text x={SIZE / 2} y={SIZE / 2 - 4} textAnchor="middle" fontSize={26} fontWeight={600} fill="var(--text)">
          {focused ? counts[focused] : total}
        </text>
        <text x={SIZE / 2} y={SIZE / 2 + 16} textAnchor="middle" fontSize={11} fill="var(--text-tertiary)">
          {focused ? TASK_STATE_LABELS[focused] : 'タスク'}
        </text>
      </svg>
      <ul style={{ listStyle: 'none', margin: 0, padding: 0, display: 'flex', flexDirection: 'column', gap: 6, minWidth: 180, flex: 1 }}>
        {TASK_STATE_ORDER.map((state) => {
          const { color, icon: Icon } = TASK_STATE_STYLE[state]
          const pct = total > 0 ? Math.round((counts[state] / total) * 100) : 0
          return (
            <li
              key={state}
              onPointerEnter={() => counts[state] > 0 && setHover(state)}
              onPointerLeave={() => setHover(null)}
              style={{
                display: 'flex',
                alignItems: 'center',
                gap: 8,
                fontSize: 13,
                padding: '2px 4px',
                borderRadius: 4,
                background: focused === state ? 'var(--surface-alt)' : undefined,
                color: counts[state] === 0 ? 'var(--text-tertiary)' : 'var(--text)',
              }}
            >
              <span style={{ width: 10, height: 10, borderRadius: 3, background: color, flexShrink: 0 }} />
              <Icon size={14} style={{ color: 'var(--text-secondary)', flexShrink: 0 }} />
              <span style={{ flex: 1 }}>{TASK_STATE_LABELS[state]}</span>
              <span style={{ fontVariantNumeric: 'tabular-nums', fontWeight: 600 }}>{counts[state]}件</span>
              <span style={{ fontVariantNumeric: 'tabular-nums', color: 'var(--text-tertiary)', width: 40, textAlign: 'right' }}>
                {pct}%
              </span>
            </li>
          )
        })}
      </ul>
    </div>
  )
}
