import { GALLERY_TILE_MIN, VIEWER_COLORS } from '../viewer/viewerTheme'

// 作品のページ以外のもの(外部コンテンツ・添付ファイル)の枠の見た目。
// `ExternalLinksSection`と`AttachmentsSection`で揃える。

/** 配色。`app`はアプリのテーマ(ライト/ダーク)に従い、`viewer`はビューアの
 * 常にダークな配色(`viewerTheme`)に合わせる。 */
export const PALETTES = {
  app: {
    text: 'var(--text)',
    textSecondary: 'var(--text-secondary)',
    textTertiary: 'var(--text-tertiary)',
    textFaint: 'var(--text-faint)',
    border: 'var(--border)',
    divider: 'var(--border)',
    card: 'var(--surface-alt)',
    frame: 'var(--surface)',
    button: 'var(--surface)',
    tile: 'var(--border)',
    accent: 'var(--accent-strong)',
    danger: 'var(--danger)',
  },
  viewer: {
    text: VIEWER_COLORS.text,
    textSecondary: VIEWER_COLORS.textMuted,
    textTertiary: VIEWER_COLORS.textDim,
    textFaint: VIEWER_COLORS.textDim,
    border: VIEWER_COLORS.border,
    divider: VIEWER_COLORS.divider,
    card: VIEWER_COLORS.surface,
    frame: VIEWER_COLORS.panel,
    button: VIEWER_COLORS.panel,
    tile: VIEWER_COLORS.tile,
    accent: '#a78bfa',
    danger: '#f87171',
  },
} as const

/** 大きさ・余白。`app`は詳細パネル等の狭い場所向けに詰め、`viewer`はギャラリー
 * 表示の概要文の枠・画像一覧と揃える(リンクごとの区切りは内側の枠ではなく線にする)。 */
export const LAYOUT = {
  app: { padding: 10, gap: 6, title: 12, body: 11, host: 12, small: 10, tileMin: '72px', tileGap: 6, flatLinks: false },
  viewer: { padding: 16, gap: 10, title: 14, body: 12, host: 13, small: 11, tileMin: GALLERY_TILE_MIN, tileGap: 10, flatLinks: true },
} as const
