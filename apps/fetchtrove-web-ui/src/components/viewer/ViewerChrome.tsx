import { ChevronLeft, Pencil } from 'lucide-react'
import type { ReactNode } from 'react'
import { ACCENT_FROM, STAGE_BACKGROUND, VIEWER_COLORS, surfaceButtonStyle } from './viewerTheme'

/**
 * ビューア系画面の上部ヘッダー。左に「戻る」と作品タイトル、右に画面ごとの
 * 操作ボタン(`children`)を並べる。ページ送りビューアとギャラリーで
 * 同じ位置・同じ見た目になるよう、ヘッダーは必ずこれを使う。
 */
export function ViewerHeader({
  title,
  subtitle,
  onBack,
  compact,
  children,
}: {
  title: string
  /** タイトル横に小さく出す補足(作者名など)。 */
  subtitle?: ReactNode
  onBack: () => void
  /** スマホ幅では「戻る」の文字とタイトルを省き、操作ボタンの折り返しを減らす。 */
  compact?: boolean
  children?: ReactNode
}) {
  return (
    <div
      style={{
        display: 'flex',
        alignItems: 'center',
        gap: 8,
        padding: '10px 14px',
        borderBottom: `1px solid ${VIEWER_COLORS.divider}`,
        background: VIEWER_COLORS.bg,
        fontSize: 13,
        flexWrap: 'wrap',
        flexShrink: 0,
      }}
    >
      <button onClick={onBack} title="戻る" aria-label="戻る" style={surfaceButtonStyle(compact)}>
        <ChevronLeft size={14} />
        {!compact && '戻る'}
      </button>
      {/* 操作ボタンが多くても1行に収まるよう、タイトル側を省略表示で縮める
          (ただし読めなくなるほどは縮めず、足りなければ操作ボタン側を折り返す)。
          スマホ幅ではタイトルを出さず(本文側に出す)、「戻る」と操作ボタンを
          同じ折り返しの流れに並べてヘッダーの行数を減らす。 */}
      {!compact && (
        <div
          style={{
            flex: 1,
            minWidth: 120,
            display: 'flex',
            alignItems: 'baseline',
            gap: 8,
            marginLeft: 4,
            overflow: 'hidden',
          }}
        >
          <span
            title={title}
            style={{
              color: VIEWER_COLORS.text,
              fontWeight: 600,
              overflow: 'hidden',
              textOverflow: 'ellipsis',
              whiteSpace: 'nowrap',
            }}
          >
            {title}
          </span>
          {subtitle && (
            <span
              style={{
                color: VIEWER_COLORS.textDim,
                fontSize: 12,
                overflow: 'hidden',
                textOverflow: 'ellipsis',
                whiteSpace: 'nowrap',
                flexShrink: 1000,
              }}
            >
              {subtitle}
            </span>
          )}
        </div>
      )}
      {children && (
        <div style={compact ? { display: 'contents' } : { display: 'flex', gap: 6, alignItems: 'center', flexWrap: 'wrap' }}>
          {children}
        </div>
      )}
    </div>
  )
}

/** ヘッダーに置く、ページの編集のON/OFF。 */
export function EditToggle({
  editing,
  disabled,
  title,
  autoFocus,
  onToggle,
}: {
  editing: boolean
  disabled: boolean
  title: string
  /** 切り替えると画面ごと入れ替わるため、続けて操作できるようフォーカスを戻す。 */
  autoFocus: boolean
  onToggle: () => void
}) {
  return (
    <button
      onClick={onToggle}
      aria-pressed={editing}
      disabled={disabled}
      title={title}
      autoFocus={autoFocus}
      style={{
        ...surfaceButtonStyle(),
        opacity: disabled ? 0.5 : 1,
        cursor: disabled ? 'not-allowed' : 'pointer',
        ...(editing && { background: '#322b4d', borderColor: ACCENT_FROM, color: '#c4b5fd' }),
      }}
    >
      <Pencil size={13} />
      編集
    </button>
  )
}

/** ヘッダー内の操作ボタンをグループごとに区切る縦線。 */
export function ToolbarDivider() {
  return <span aria-hidden style={{ width: 1, height: 20, background: VIEWER_COLORS.divider, margin: '0 2px' }} />
}

/** 作品の読み込み中・エラー時など、ビューア本体を出せないときの表示。 */
export function ViewerPlaceholder({
  children,
  onBack,
  onRetry,
}: {
  children: ReactNode
  onBack?: () => void
  onRetry?: () => void
}) {
  return (
    <div
      style={{
        height: '100%',
        display: 'flex',
        flexDirection: 'column',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 16,
        background: STAGE_BACKGROUND,
        color: VIEWER_COLORS.textMuted,
      }}
    >
      {children}
      {onRetry && (
        <button onClick={onRetry} style={{ ...surfaceButtonStyle(), padding: '6px 12px' }}>
          読み直す
        </button>
      )}
      {onBack && (
        <button onClick={onBack} style={{ ...surfaceButtonStyle(), padding: '6px 12px' }}>
          <ChevronLeft size={14} />
          戻る
        </button>
      )}
    </div>
  )
}
