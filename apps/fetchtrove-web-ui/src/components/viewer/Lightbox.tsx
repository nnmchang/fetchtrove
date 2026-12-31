import { ChevronLeft, ChevronRight, X } from 'lucide-react'
import { useEffect } from 'react'
import { VIEWER_COLORS, iconButtonStyle, navButtonStyle, pageFrameStyle } from './viewerTheme'

/**
 * 画像の拡大表示(ギャラリー表示と、外部コンテンツの枠で共通)。Escで閉じ、
 * ←/→で前後の画像へ。キー操作は下の画面(ページ送り・ギャラリーの「戻る」や、
 * 中に置かれたモーダルの「閉じる」)に伝えない。
 */
export default function Lightbox({
  images,
  index,
  onClose,
  onNavigate,
}: {
  images: { url: string }[]
  index: number
  onClose: () => void
  onNavigate: (index: number) => void
}) {
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') onClose()
      else if (e.key === 'ArrowRight') onNavigate(Math.min(index + 1, images.length - 1))
      else if (e.key === 'ArrowLeft') onNavigate(Math.max(index - 1, 0))
      else return
      e.preventDefault()
      e.stopPropagation()
    }
    // 他の画面のキー操作(バブリング側で登録されている)より先に受け取る。
    window.addEventListener('keydown', onKey, true)
    return () => window.removeEventListener('keydown', onKey, true)
  }, [index, images.length, onClose, onNavigate])

  const image = images[index]
  return (
    <div
      onClick={onClose}
      role="dialog"
      aria-label="画像の拡大表示"
      style={{
        position: 'fixed',
        inset: 0,
        background: 'rgba(8,7,12,0.94)',
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 12,
        zIndex: 1000,
      }}
    >
      <button
        onClick={onClose}
        aria-label="閉じる"
        style={{ ...iconButtonStyle(false), position: 'absolute', top: 12, right: 12 }}
      >
        <X size={16} />
      </button>
      {index > 0 && (
        <button
          onClick={(e) => {
            e.stopPropagation()
            onNavigate(index - 1)
          }}
          aria-label="前の画像"
          style={navButtonStyle('left', 'fixed')}
        >
          <ChevronLeft size={22} />
        </button>
      )}
      {index < images.length - 1 && (
        <button
          onClick={(e) => {
            e.stopPropagation()
            onNavigate(index + 1)
          }}
          aria-label="次の画像"
          style={navButtonStyle('right', 'fixed')}
        >
          <ChevronRight size={22} />
        </button>
      )}
      {/* 表示中の画像はページ送りビューアと同じアクセント色の枠で囲む。 */}
      <div onClick={(e) => e.stopPropagation()} style={{ ...pageFrameStyle, display: 'flex' }}>
        <img
          src={image.url}
          alt=""
          style={{ display: 'block', maxWidth: '88vw', maxHeight: 'calc(90vh - 40px)', objectFit: 'contain', borderRadius: 4 }}
        />
      </div>
      <span style={{ fontSize: 12, color: VIEWER_COLORS.textMuted }}>
        {index + 1} / {images.length}
      </span>
    </div>
  )
}
