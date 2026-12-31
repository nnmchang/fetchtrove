import { Star } from 'lucide-react'

const FILLED = '#f59e0b'
const EMPTY = '#d1d5db'

/**
 * ★1〜5のクリックで設定できるレーティング入力。既に選択中の星を再度クリック
 * すると未評価(0)に戻す。
 */
export default function StarRating({
  rating,
  onRate,
  size = 14,
}: {
  rating: number
  onRate: (rating: number) => void
  size?: number
}) {
  return (
    <div role="group" aria-label={`評価: ${rating > 0 ? `${rating}/5` : '未評価'}`} style={{ display: 'flex', gap: 1 }}>
      {[1, 2, 3, 4, 5].map((n) => (
        <button
          key={n}
          onClick={(e) => {
            // カードを開くクリックへ伝播させない。
            e.stopPropagation()
            onRate(rating === n ? 0 : n)
          }}
          title={`${n}`}
          aria-label={`${n}${n <= rating ? ' (選択中)' : ''}`}
          aria-pressed={n <= rating}
          style={{
            border: 'none',
            background: 'transparent',
            cursor: 'pointer',
            padding: 0,
            lineHeight: 0,
            color: n <= rating ? FILLED : EMPTY,
          }}
        >
          <Star size={size} fill={n <= rating ? FILLED : 'none'} strokeWidth={1.5} />
        </button>
      ))}
    </div>
  )
}
