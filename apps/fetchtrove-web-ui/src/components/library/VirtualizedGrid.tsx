import { Fragment, memo, useEffect, useMemo, useRef, type ReactElement, type ReactNode } from 'react'
import { List, useListCallbackRef, type RowComponentProps } from 'react-window'
import type { CardSize } from '../../types'
import { columnsForWidth, getCardLayout, layoutForColumns, type CardLayout } from './cardLayout'

/** 下記コンテナのpadding('16px 16px 0')のうち、横方向の合計。カード幅の
 *  計算で使う利用可能幅から差し引く必要があるため定数化しておく。 */
const GRID_HORIZONTAL_PADDING = 32

/**
 * OS/ブラウザの縦スクロールバーの実幅(px)。件数が少なくスクロール不要な
 * ときはスクロールバーが出ず、件数が増えて出た瞬間にその分だけ使える幅が
 * 減ってカードがはみ出す、という「行数依存で列レイアウトが変わる」事態を
 * 避けるため、常にこの幅を確保して(=`overflowY: 'scroll'`で常時表示させて)
 * 計算する。初回呼び出し時に一時DOM要素で実測し、以後はキャッシュする
 * (Windows/Chromeのクラシックスクロールバーは既定で約17pxだが、OS設定や
 * オーバーレイスクロールバー環境では0になり得るため決め打ちにしない)。
 */
let cachedScrollbarWidth: number | null = null
function getScrollbarWidth(): number {
  if (cachedScrollbarWidth !== null) return cachedScrollbarWidth
  const outer = document.createElement('div')
  outer.style.cssText = 'position:absolute; top:-9999px; width:100px; height:100px; overflow:scroll;'
  const inner = document.createElement('div')
  inner.style.cssText = 'width:100%; height:100%;'
  outer.appendChild(inner)
  document.body.appendChild(outer)
  cachedScrollbarWidth = outer.offsetWidth - inner.offsetWidth
  document.body.removeChild(outer)
  return cachedScrollbarWidth
}

/**
 * 件数の多いフォルダ(数千件)でも画面に見えている行だけをDOMに描画する
 * 仮想スクロールのグリッド。react-window の `List` を行単位で使い、
 * 1行の中に(コンテナ幅から計算した列数ぶんの)カードを並べる。
 * カード(作品・作者のフォルダ)の描画は`renderItem`に任せる。
 */
/** スクロール位置がこの残り高さ(px)以内になったら次ページの取得を
 *  要求する。数行分の余裕を持たせ、ユーザーが実際に末尾へ到達する前に
 *  先読みしておく。 */
const NEAR_END_THRESHOLD_PX = 800

export default function VirtualizedGrid<T>({
  items,
  itemKey,
  renderItem,
  onNearEnd,
  cardSize,
  fullWidth,
  reservedWidth,
  getScrollTop,
  setScrollTop,
}: {
  items: T[]
  itemKey: (item: T) => string
  /** カード1枚。仮想スクロール中の再描画を抑えるため、呼び出し側で`useCallback`して
   *  参照を安定させること(行の`memo`が効かなくなる)。 */
  renderItem: (item: T, layout: CardLayout) => ReactNode
  /** スクロールが取得済み範囲の終端に近づくたび(初回マウント時、画面が
   *  大きく1ページ分では埋まらない場合も含む)に呼ばれる。呼び出し側
   *  (`libraryManager.loadMore`)は既に全件取得済み/取得中なら何もしない
   *  ため、ここでは呼びすぎを気にせず素朴に呼んでよい。 */
  onNearEnd: () => void
  cardSize: CardSize
  /** 詳細パネルの有無に左右されない、一覧+パネルを含む領域全体の幅
   *  (呼び出し元がResizeObserverで測る)。列数はこの幅だけを基準に決め、
   *  パネル開閉による実際の描画幅の変化には影響させない。 */
  fullWidth: number
  /** 詳細パネルなど、実際の描画幅から差し引く分(パネル表示中は
   *  `DETAIL_PANEL_WIDTH`、非表示なら0)。ここも呼び出し元の状態から
   *  算術的に決め、パネル開閉のたびに別途DOM幅を測り直すことはしない
   *  (測り直しはタイミング次第で更新が遅れることがあるため、パネル幅が
   *  固定値であることを利用して確実に計算する)。 */
  reservedWidth: number
  /** 前回のスクロール位置(マウント時に一度だけ読む)と、その保存先。 */
  getScrollTop: () => number
  setScrollTop: (scrollTop: number) => void
}) {
  // `fullWidth`/`reservedWidth`は呼び出し元(LibraryPage)がpaddingの無い
  // 領域(一覧+パネルの合計)を基準に測っているため、実際にカードが
  // 並ぶ内側の幅は、このコンポーネント自身が持つ左右padding(下記JSXの
  // `padding: '16px 16px 0'`)と、縦スクロールバーの幅を差し引く必要が
  // ある。ここを忘れると、計算上のカード幅が実際に使える幅より広くなり、
  // 行の右端が隣接する詳細パネルにはみ出したり、横スクロールが出たりする。
  const reservedForChrome = GRID_HORIZONTAL_PADDING + getScrollbarWidth()
  const usableFullWidth = Math.max(0, fullWidth - reservedForChrome)
  const renderWidth = Math.max(0, fullWidth - reservedWidth - reservedForChrome)

  // 列数は「パネルが無いものとした全体幅」だけを基準に決め、パネルの
  // 開閉で変わる実際の描画幅(renderWidth)には影響させない。
  const fullLayout = useMemo(() => getCardLayout(cardSize, usableFullWidth || undefined), [cardSize, usableFullWidth])
  const columns = columnsForWidth(usableFullWidth, fullLayout.slotWidth)
  const layout = useMemo(
    () => (renderWidth ? layoutForColumns(cardSize, columns, renderWidth, fullLayout.centerRows) : fullLayout),
    [cardSize, columns, renderWidth, fullLayout],
  )
  const rows = useMemo(() => {
    const chunks: T[][] = []
    for (let i = 0; i < items.length; i += columns) {
      chunks.push(items.slice(i, i + columns))
    }
    return chunks
  }, [items, columns])

  // マウント時に前回のスクロール位置を復元し、以後はスクロールのたびに
  // 保存する(ビューアからEscapeで戻ってきたときに位置が失われないよう)。
  // 以前は`container.querySelector('[role="list"]')`でreact-windowの内部
  // DOMを直接探し、見つかるまで50msポーリングしていた(内部のrole属性や
  // DOM構造が変わると無言でスクロール復元だけが効かなくなる、エラーの
  // 出ない壊れ方をしていた)。`useListCallbackRef`はrefが実際にDOM要素へ
  // 実体化されたタイミングでReactの状態更新として通知してくれるため、
  // ポーリングもDOM探索も不要になる。
  const [listApi, listRef] = useListCallbackRef()
  const restoredRef = useRef(false)
  useEffect(() => {
    const el = listApi?.element
    if (!el) return

    if (!restoredRef.current) {
      el.scrollTop = getScrollTop()
      restoredRef.current = true
    }
    const checkNearEnd = () => {
      if (el.scrollHeight - (el.scrollTop + el.clientHeight) <= NEAR_END_THRESHOLD_PX) onNearEnd()
    }
    const onScroll = () => {
      setScrollTop(el.scrollTop)
      checkNearEnd()
    }
    el.addEventListener('scroll', onScroll, { passive: true })
    // 初回マウント時、または取得済みページ数/画面サイズの都合でスクロール
    // バーが出ないほど短い一覧になった場合でも、次ページの要求が止まって
    // しまわないようここでも確認する(`rows.length`が変わるたびに再実行)。
    checkNearEnd()
    return () => el.removeEventListener('scroll', onScroll)
  }, [listApi, rows.length, onNearEnd, getScrollTop, setScrollTop])

  return (
    <div style={{ flex: 1, minHeight: 0, padding: `0 ${GRID_HORIZONTAL_PADDING / 2}px`, paddingTop: 16 }}>
      {renderWidth > 0 && (
        <List
          listRef={listRef}
          rowComponent={GridRow}
          rowCount={rows.length}
          rowHeight={layout.rowHeight}
          rowProps={{ rows, itemKey, renderItem, layout } as RowProps<unknown>}
          overscanCount={2}
          // 常時 `scroll` にして縦スクロールバーの有無で使える幅が変わら
          // ないようにする(`auto`だと行数が少ない/フィルタで絞られた
          // 直後だけスクロールバーが消え、その分カードが広がって計算と
          // ズレる)。
          style={{ height: '100%', width: '100%', overflowY: 'scroll' }}
        />
      )}
    </div>
  )
}

type RowProps<T> = {
  rows: T[][]
  itemKey: (item: T) => string
  renderItem: (item: T, layout: CardLayout) => ReactNode
  layout: CardLayout
}

// スクロール中は react-window が画面内の行を毎フレーム呼び出せる状態に
// するため、props(index/style/rows/itemKey/renderItem/layout)が変わらない行は
// 再描画をスキップできるよう memo 化する。itemKey/renderItem は呼び出し側で
// useCallback 済み、rows/style は該当行が可視範囲に留まっている限り同一参照に
// なるので、実際にスクロールで新しく見える行やタグ検索・サイズ設定の変更が
// あった行以外は再レンダリングされなくなる。
const GridRow = memo(function GridRow({ index, style, rows, itemKey, renderItem, layout }: RowComponentProps<RowProps<unknown>>) {
  const items = rows[index]
  return (
    <div
      style={{
        ...style,
        display: 'flex',
        gap: 16,
        paddingBottom: 16,
        boxSizing: 'border-box',
        justifyContent: layout.centerRows ? 'center' : 'flex-start',
      }}
    >
      {items.map((item) => (
        <Fragment key={itemKey(item)}>{renderItem(item, layout)}</Fragment>
      ))}
    </div>
  )
}) as (props: RowComponentProps<RowProps<unknown>>) => ReactElement | null
