import { useEffect, useState } from 'react'

// index.cssの「iOSのフォーム要素自動拡大防止」用メディアクエリと
// 同じ768pxに揃えている。どちらかを変える場合はもう片方も合わせること
// (CSSのメディアクエリはJS側の値を参照できないため、手動で同期が必要)。
const MOBILE_QUERY = '(max-width: 768px)'

/** スマホ幅(縦持ち想定)かどうかを、ビューポート幅の変化に追随して返す。 */
export function useIsMobile(): boolean {
  const [isMobile, setIsMobile] = useState(() => window.matchMedia(MOBILE_QUERY).matches)

  useEffect(() => {
    const mql = window.matchMedia(MOBILE_QUERY)
    const onChange = () => setIsMobile(mql.matches)
    mql.addEventListener('change', onChange)
    return () => mql.removeEventListener('change', onChange)
  }, [])

  return isMobile
}
