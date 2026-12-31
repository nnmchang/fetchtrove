// 通常画面(スクレイプ/タスク/作品一覧)で共通して使うスタイル。
//
// CSSファイルではなくインラインstyle用のオブジェクトにしているのは、
// 既存のコンポーネントがすべてインラインstyleで書かれているため。
// 色は`index.css`のCSS変数(テーマ切り替え用)を参照する。

import type { CSSProperties } from 'react'

/** 枠線・角丸の共通トーン。 */
export const BORDER = '1px solid var(--border-strong)'
/** セクション区切り線(ヘッダー下や一覧の行間)。 */
export const DIVIDER = '1px solid var(--border)'

export const buttonStyle: CSSProperties = {
  padding: '7px 14px',
  borderRadius: 6,
  border: BORDER,
  background: 'var(--surface)',
  color: 'var(--text)',
  cursor: 'pointer',
  fontSize: 13,
}

/** ツールバー内に並べる小さめのボタン。 */
export const smallButtonStyle: CSSProperties = {
  ...buttonStyle,
  padding: '6px 10px',
  fontSize: 12,
}

export const inputStyle: CSSProperties = {
  padding: '7px 10px',
  borderRadius: 6,
  border: BORDER,
  background: 'var(--surface)',
  color: 'var(--text)',
}

export const selectStyle: CSSProperties = {
  padding: '6px 8px',
  borderRadius: 6,
  border: BORDER,
  background: 'var(--surface)',
  color: 'var(--text)',
}

/** タスク/設定/ホームなど文章・テーブル中心の画面で使う、コンテンツ幅の
 * 上限。ウルトラワイドモニターで行が間延びして読みにくくなるのを防ぐ。
 * 作品一覧(グリッド表示でサムネイル密度を優先する)には適用しない。 */
export const PAGE_MAX_WIDTH = 1200

export const pageContentStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 16,
  width: '100%',
  maxWidth: PAGE_MAX_WIDTH,
  margin: '0 auto',
}
