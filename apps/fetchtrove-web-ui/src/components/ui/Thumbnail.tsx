import { BookOpen } from 'lucide-react'
import { useState } from 'react'

/**
 * サムネイル画像。マウスオーバーで中央に「ビューアを開く」アイコンを表示する。
 * 表示サイズは親要素が決める(カード一覧では固定高、詳細パネルではアスペクト比)。
 */
export default function Thumbnail({
  thumbnailUrl,
  onOpen,
}: {
  thumbnailUrl: string | null
  /** 省略すると「ビューアを開く」アイコンを出さない(作品一覧の複数選択中など)。 */
  onOpen?: () => void
}) {
  const [hovering, setHovering] = useState(false)
  // サムネイルを作れない作品(動画だけの作品など)では、サーバーが404を返す。
  const [failedUrl, setFailedUrl] = useState<string | null>(null)
  return (
    <div
      onMouseEnter={() => setHovering(true)}
      onMouseLeave={() => setHovering(false)}
      style={{
        width: '100%',
        height: '100%',
        position: 'relative',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
      }}
    >
      {thumbnailUrl && thumbnailUrl !== failedUrl ? (
        <img
          src={thumbnailUrl}
          alt=""
          loading="lazy"
          decoding="async"
          onError={() => setFailedUrl(thumbnailUrl)}
          style={{ width: '100%', height: '100%', objectFit: 'cover' }}
        />
      ) : (
        <span style={{ color: 'var(--text-tertiary)', fontSize: 12 }}>no image</span>
      )}
      {hovering && onOpen && (
        <button
          onClick={(e) => {
            // 親(カードのonClick/詳細パネル)へ伝播させず、ビューアを直接開く。
            e.stopPropagation()
            onOpen()
          }}
          title="ビューアを開く"
          style={{
            position: 'absolute',
            top: '50%',
            left: '50%',
            transform: 'translate(-50%, -50%)',
            width: 44,
            height: 44,
            borderRadius: '50%',
            border: 'none',
            background: 'rgba(0, 0, 0, 0.6)',
            color: '#fff',
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            cursor: 'pointer',
          }}
        >
          <BookOpen size={20} />
        </button>
      )}
    </div>
  )
}
