import { useLayoutEffect, useRef, type RefObject } from 'react'

const DURATION_MS = 200

/** `grid`の左上から見た位置。スクロールしても変わらない。 */
function positionsIn(grid: HTMLElement) {
  const origin = grid.getBoundingClientRect()
  return new Map(
    [...grid.children].map((el) => {
      const { left, top } = el.getBoundingClientRect()
      return [el, { left: left - origin.left, top: top - origin.top }]
    }),
  )
}

/**
 * `order`が変わったとき、`grid`の子を前の位置から新しい位置へ滑らせる。返す関数を、並びを
 * 変える直前に呼ぶ(動いている途中なら、その見た目の位置から続ける)。`beforePlay`は、新しい
 * 位置が決まってから動かし始めるまでの間に呼ぶ(スクロール・フォーカス用)。
 */
export function useReorderAnimation(
  gridRef: RefObject<HTMLElement | null>,
  order: string[],
  beforePlay: () => void,
): () => void {
  const fromRef = useRef<ReturnType<typeof positionsIn> | null>(null)
  const runningRef = useRef<Animation[]>([])
  const beforePlayRef = useRef(beforePlay)
  useLayoutEffect(() => {
    beforePlayRef.current = beforePlay
  })

  useLayoutEffect(() => {
    const from = fromRef.current
    fromRef.current = null
    // 動いている途中の位置で、スクロール先や新しい位置を求めないように止める。
    if (from) {
      for (const animation of runningRef.current) animation.cancel()
      runningRef.current = []
    }
    beforePlayRef.current()

    const grid = gridRef.current
    const view = grid?.parentElement
    if (!from || !grid || !view || window.matchMedia('(prefers-reduced-motion: reduce)').matches) return
    const origin = grid.getBoundingClientRect().top
    const { top, bottom } = view.getBoundingClientRect()
    const moves = [...positionsIn(grid)].flatMap(([el, to]) => {
      const old = from.get(el)
      if (!old) return []
      const x = old.left - to.left
      const y = old.top - to.top
      if (Math.abs(x) < 1 && Math.abs(y) < 1) return []
      const visible = [old.top, to.top].some((t) => origin + t < bottom && origin + t + el.clientHeight > top)
      return visible ? [{ el, x, y }] : []
    })
    runningRef.current = moves.map(({ el, x, y }) =>
      el.animate([{ transform: `translate(${x}px, ${y}px)` }, { transform: 'none' }], {
        duration: DURATION_MS,
        easing: 'ease-out',
      }),
    )
  }, [gridRef, order])

  return () => {
    if (gridRef.current) fromRef.current = positionsIn(gridRef.current)
  }
}
