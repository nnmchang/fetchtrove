/** 0〜max のうち current までを塗りつぶす細い進捗バー。 */
export default function ProgressBar({
  current,
  total,
  color = 'var(--accent)',
  label,
  indeterminate = false,
  trackColor = 'var(--border)',
  height = 8,
}: {
  current: number
  total: number
  color?: string
  /** スクリーンリーダー向けの名前(例:「全体の進捗」)。省略時はvalueのみ読み上げられる。 */
  label?: string
  /** 合計がまだ分からない間、進捗率ではなく「処理中」を示す動くバーにする。 */
  indeterminate?: boolean
  /** 塗られていない部分の色(アプリのテーマに従わない画面向け)。 */
  trackColor?: string
  /** バーの太さ(px)。 */
  height?: number
}) {
  const pct = total > 0 ? Math.min(100, Math.max(0, (current / total) * 100)) : 0
  if (indeterminate) {
    return (
      <div
        role="progressbar"
        aria-label={label}
        aria-busy="true"
        style={{ height, borderRadius: 4, background: trackColor, overflow: 'hidden', position: 'relative' }}
      >
        <div className="progress-indeterminate" style={{ height: '100%', width: '35%', background: color, borderRadius: 4 }} />
      </div>
    )
  }
  return (
    <div
      role="progressbar"
      aria-label={label}
      aria-valuemin={0}
      aria-valuemax={total}
      aria-valuenow={current}
      style={{ height, borderRadius: 4, background: trackColor, overflow: 'hidden' }}
    >
      <div style={{ height: '100%', width: `${pct}%`, background: color, transition: 'width 0.15s ease' }} />
    </div>
  )
}
