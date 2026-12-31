// ページの編集(`PageEditor`)での、並び順の計算。ページは作品の中での名前で表す。
// 選択したページは、元の並び順を保ったまままとめて動く。

export type MoveTo = 'prev' | 'next' | 'first' | 'last'

export function removePages(order: string[], selected: Set<string>): string[] {
  return order.filter((name) => !selected.has(name))
}

/** 選択したページを1つずつ前へずらす。端のページと、それに続く選択中のページは止まる。 */
function shiftForward(order: string[], selected: Set<string>): string[] {
  const moved = [...order]
  for (let i = 1; i < moved.length; i++) {
    if (selected.has(moved[i]) && !selected.has(moved[i - 1])) {
      ;[moved[i - 1], moved[i]] = [moved[i], moved[i - 1]]
    }
  }
  return moved
}

export function movePages(order: string[], selected: Set<string>, to: MoveTo): string[] {
  if (to === 'prev') return shiftForward(order, selected)
  if (to === 'next') return shiftForward([...order].reverse(), selected).reverse()
  const moving = order.filter((name) => selected.has(name))
  const rest = removePages(order, selected)
  return to === 'first' ? [...moving, ...rest] : [...rest, ...moving]
}

/** `moving`をまとめて動かし、つかんだページ`grabbed`を`slot`番目(0始まり)のマスへ入れる。
 *  つかんだマスに戻したら、離れていたページも寄せずに元の並びを返す。 */
export function dropAt(order: string[], moving: Set<string>, grabbed: string, slot: number): string[] {
  if (order[slot] === grabbed) return order
  const block = order.filter((name) => moving.has(name))
  const rest = removePages(order, moving)
  const at = Math.min(Math.max(slot - block.indexOf(grabbed), 0), rest.length)
  return [...rest.slice(0, at), ...block, ...rest.slice(at)]
}

/** `order`で`from`から`to`までにあるページ(両端を含む)。`from`がもう無ければ`to`だけ。 */
export function pagesBetween(order: string[], from: string, to: string): string[] {
  const start = order.indexOf(from)
  const end = order.indexOf(to)
  if (start < 0) return [to]
  return order.slice(Math.min(start, end), Math.max(start, end) + 1)
}

export function isEdited(original: string[], order: string[]): boolean {
  return original.length !== order.length || original.some((name, i) => name !== order[i])
}
