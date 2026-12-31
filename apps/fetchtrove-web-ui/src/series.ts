// シリーズの設定(SeriesModal)とシリーズの画面(SeriesPage)で使う、画面に依らない処理。

import { DEFAULT_LIBRARY_URL_STATE } from './libraryUrl'

const titleCollator = new Intl.Collator('ja', { numeric: true })

/** 題名の自然順(数字は数として比べる)。 */
export function compareTitles(a: { title: string }, b: { title: string }): number {
  return titleCollator.compare(a.title, b.title)
}

/** 選んだ作品に今設定されているシリーズ名と、シリーズ名の欄の初期値。複数のシリーズが混ざって
 * いるときは、誤って1つにまとめないよう初期値を空にする。 */
export function currentSeries(works: { series: string | null }[]): { initial: string; names: string[] } {
  const names = [...new Set(works.flatMap((w) => (w.series ? [w.series] : [])))]
  return { initial: names.length === 1 ? names[0] : '', names }
}

/** 上から順に振った巻(パスごと)。設定できない作品は飛ばす。 */
export function numberFromTop(works: { path: string; error: string | null }[]): Record<string, string> {
  return Object.fromEntries(works.filter((w) => w.error === null).map((w, i) => [w.path, String(i + 1)]))
}

/** シリーズの画面へのリンク先。`name`を省くと、シリーズの一覧。 */
export function seriesHref(dir: string, name?: string): string {
  const params = new URLSearchParams()
  if (dir !== DEFAULT_LIBRARY_URL_STATE.dir) params.set('dir', dir)
  if (name !== undefined) params.set('name', name)
  const search = params.toString()
  return search ? `/library/series?${search}` : '/library/series'
}
