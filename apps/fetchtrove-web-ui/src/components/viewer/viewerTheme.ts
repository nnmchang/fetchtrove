// ビューア系画面(ページ送りの`ViewerPage`とイラスト向けの`GalleryViewer`)で
// 共通して使う配色・スタイル。
//
// 通常画面は`index.css`のCSS変数でライト/ダークを切り替えるが、ビューアは
// 作品の画像を主役にするため、テーマ設定に関わらず常に暗い配色で表示する。
// 画面ごとに色がずれないよう、ビューア内の色はすべてここから参照する。

import type { CSSProperties } from 'react'

export const ACCENT_FROM = '#8b5cf6'
export const ACCENT_TO = '#ec4899'
export const ACCENT_GLOW = 'rgba(139,92,246,0.45)'
export const ACCENT_GRADIENT = `linear-gradient(135deg, ${ACCENT_FROM}, ${ACCENT_TO})`

export const VIEWER_COLORS = {
  /** 画面全体(ヘッダー・フッター)の背景。 */
  bg: '#0d0b12',
  /** サムネイルレール等のパネル背景。 */
  panel: '#14111c',
  /** ボタン等の面。 */
  surface: '#1c1828',
  /** サムネイル・画像タイルの下地(読み込み前に見える色)。 */
  tile: '#0a0810',
  /** 区切り線。 */
  divider: '#241f30',
  /** ボタン等の枠線。 */
  border: '#2e2840',
  text: '#e8e3f0',
  textMuted: '#a79bc2',
  textDim: '#8b8496',
  textDisabled: '#4f4a5c',
  /** 削除・失敗。 */
  danger: '#f87171',
} as const

/** 画像を表示する領域(ステージ)の背景。中央をアクセント色でほんのり照らす。 */
/** ギャラリー表示の画像タイルの最小幅。モバイル幅では2列を保ちつつ、広い画面では
 * 小さくなりすぎないよう、画面幅に応じて140〜200pxで可変にする(外部コンテンツの
 * 枠のタイルも同じ大きさに揃える)。 */
export const GALLERY_TILE_MIN = 'clamp(140px, 20vw, 200px)'

export const STAGE_BACKGROUND = 'radial-gradient(ellipse at 50% 40%, rgba(139,92,246,0.10), transparent 60%), #08070c'

/** ヘッダーの「戻る」等、ラベル付きの面ボタン。 */
export function surfaceButtonStyle(compact = false): CSSProperties {
  return {
    display: 'flex',
    alignItems: 'center',
    gap: 4,
    padding: compact ? '6px 8px' : '6px 10px',
    fontSize: 12,
    borderRadius: 7,
    border: `1px solid ${VIEWER_COLORS.border}`,
    background: VIEWER_COLORS.surface,
    color: VIEWER_COLORS.textMuted,
    cursor: 'pointer',
    flexShrink: 0,
  }
}

/** アイコンのみの小さなボタン。 */
export function iconButtonStyle(disabled: boolean): CSSProperties {
  return {
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    padding: '6px 8px',
    borderRadius: 7,
    border: `1px solid ${VIEWER_COLORS.border}`,
    background: VIEWER_COLORS.surface,
    color: disabled ? VIEWER_COLORS.textDisabled : VIEWER_COLORS.textMuted,
    cursor: disabled ? 'not-allowed' : 'pointer',
  }
}

/** 画像の左右に重ねる丸い前へ/次へボタン。 */
export function navButtonStyle(side: 'left' | 'right', position: 'absolute' | 'fixed' = 'absolute'): CSSProperties {
  return {
    position,
    [side]: 8,
    top: '50%',
    transform: 'translateY(-50%)',
    background: 'rgba(20,17,28,0.7)',
    border: `1px solid ${VIEWER_COLORS.border}`,
    borderRadius: '50%',
    width: 38,
    height: 38,
    display: 'flex',
    alignItems: 'center',
    justifyContent: 'center',
    color: VIEWER_COLORS.text,
    cursor: 'pointer',
    zIndex: 2,
  }
}

/** 表示中の画像を囲むアクセント色の枠。 */
export const pageFrameStyle: CSSProperties = {
  borderRadius: 6,
  padding: 2,
  background: ACCENT_GRADIENT,
  boxShadow: `0 8px 40px ${ACCENT_GLOW}`,
}

/** サムネイル隅のページ番号バッジ。 */
export function pageBadgeStyle(active: boolean): CSSProperties {
  return {
    position: 'absolute',
    bottom: 2,
    right: 4,
    fontSize: 10,
    color: active ? '#fff' : VIEWER_COLORS.textDim,
    background: 'rgba(0,0,0,0.55)',
    padding: '0 3px',
    borderRadius: 2,
  }
}
