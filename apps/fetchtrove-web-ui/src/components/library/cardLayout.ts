// カードの寸法(横幅・サムネイル高さ・1行の高さ)。行仮想化(react-window)で
// 使うため、サイズ設定ごとに固定値を持つ。5000件超のフォルダだと、遷移の
// たびに全件分のDOMを作り直すと再描画が重くなるので、画面に見えている行
// だけを描画する仕組みの都合上、動的なCSS任せにはできない。
//
// VirtualizedGrid(列数と行高の計算)と WorkCard(自身の寸法)の両方が
// 同じ値を参照する必要があるため、ここに切り出している。

import type { CardSize } from '../../types'

export interface CardLayout {
  /** 1カードが占める横方向のスロット幅(カード幅 + 列間gap)。 */
  slotWidth: number
  /** カード自体の横幅。 */
  cardWidth: number
  /** カード内のサムネイル領域の高さ。 */
  thumbnailHeight: number
  /** 1行の高さ(カード高 + 行間の余白16px)。 */
  rowHeight: number
  /** 行を中央寄せにするか。最低列数確保のためカードを縮小した(=画面が
   *  狭く、そのままだと列数が少なすぎて右側の余白ばかりが目立つ)場合だけ
   *  trueにする。デスクトップ等、余白がわずかしか出ない通常時は他の一覧
   *  画面(タスク/ユーザー管理等)と同じ左詰めにする。 */
  centerRows: boolean
}

/** カード間・行間の余白。`display:flex; gap`はアイテム間にのみ入り最後尾には
 *  付かないため、N列の実際の必要幅は`N*cardWidth + (N-1)*GAP`になる
 *  (`N*slotWidth`ではない = 1つ分GAPを多く見積もってしまう)。 */
export const GAP = 16
/** サムネイル下のテキスト領域(タイトル2行+作者+ページ数+★+タグ)の高さ。
 *  文字サイズはサイズ設定によらず一定なので、この分はどのサイズでも変わらない。 */
const TEXT_AREA_HEIGHT = 112
/** コンテナ幅がどれだけ狭くても最低限確保する列数。
 *  スマホ幅で「大」等を選ぶと1〜2列になり見た目の違和感が大きいため。 */
const MIN_COLUMNS = 3

/** `slotWidth`のカードが`containerWidth`に何列並ぶか([see] GAPのコメント参照)。 */
export function columnsForWidth(containerWidth: number, slotWidth: number): number {
  return Math.max(1, Math.floor((containerWidth + GAP) / slotWidth))
}

function layoutFor(cardWidth: number, thumbnailHeight: number, centerRows = false): CardLayout {
  return {
    slotWidth: cardWidth + GAP,
    cardWidth,
    thumbnailHeight,
    rowHeight: thumbnailHeight + TEXT_AREA_HEIGHT + GAP,
    centerRows,
  }
}

const LAYOUTS: Record<CardSize, CardLayout> = {
  small: layoutFor(110, 140),
  medium: layoutFor(150, 190),
  large: layoutFor(205, 260),
}

/** `columns`列を`containerWidth`にちょうど収めるよう、アスペクト比を保った
 *  ままカードを縮小する。縮小の必要が無ければ(=収まる幅の方が広ければ)
 *  基本レイアウトをそのまま返す(拡大はしない)。 */
export function shrinkToFit(base: CardLayout, columns: number, containerWidth: number, centerRows: boolean): CardLayout {
  const availableWidth = containerWidth - GAP * (columns - 1)
  const cardWidth = Math.floor(availableWidth / columns)
  if (cardWidth <= 0 || cardWidth >= base.cardWidth) return { ...base, centerRows }

  const scale = cardWidth / base.cardWidth
  return layoutFor(cardWidth, Math.round(base.thumbnailHeight * scale), centerRows)
}

/**
 * サイズ設定ごとの基本レイアウトを返す。`containerWidth`を渡した場合、
 * その幅では基本レイアウトのままだと列数が`MIN_COLUMNS`未満になってしまう
 * ときに限り、アスペクト比(サムネイル高さ/カード幅)を保ったままカードを
 * 縮小して`MIN_COLUMNS`列を確保する。
 */
export function getCardLayout(size: CardSize, containerWidth?: number): CardLayout {
  const base = LAYOUTS[size]
  if (!containerWidth) return base

  const naturalColumns = columnsForWidth(containerWidth, base.slotWidth)
  if (naturalColumns >= MIN_COLUMNS) return base

  return shrinkToFit(base, MIN_COLUMNS, containerWidth, true)
}

/**
 * 列数を`columns`に固定したまま、`containerWidth`ぴったりに収まるよう
 * カードを縮小する。詳細パネルの開閉でグリッドの表示幅が変わっても、
 * 列数(=どの作品がどの行に来るか)は変えたくない場合に使う
 * (パネル開閉のたびに行の並びが変わると、クリックした作品を見失うため)。
 */
export function layoutForColumns(size: CardSize, columns: number, containerWidth: number, centerRows: boolean): CardLayout {
  const base = LAYOUTS[size]
  return shrinkToFit(base, columns, containerWidth, centerRows)
}
