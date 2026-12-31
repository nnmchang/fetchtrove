/** 取得元での掲載日時(`WorkEntry.publishedAt`/`WorkDetail.publishedAt`)を表示用にする。
 *
 * サーバーからは`2024-01-31T12:34:56+09:00`のようなタイムゾーン付きの日時か、
 * `2024-01-31`のような日付だけが届く。日時は閲覧している端末のタイムゾーンで
 * 表示する。日付だけのものを`new Date()`に渡すとUTCの0時として読まれ、
 * 西半球では前日に表示されてしまうため、そのまま並べ替えるだけにする。 */
export function formatPublishedAt(publishedAt: string): string {
  const dateOnly = /^(\d{4})-(\d{2})-(\d{2})$/.exec(publishedAt)
  if (dateOnly) return `${dateOnly[1]}/${dateOnly[2]}/${dateOnly[3]}`
  const date = new Date(publishedAt)
  if (Number.isNaN(date.getTime())) return publishedAt
  const pad = (n: number) => String(n).padStart(2, '0')
  return (
    `${date.getFullYear()}/${pad(date.getMonth() + 1)}/${pad(date.getDate())} ` +
    `${pad(date.getHours())}:${pad(date.getMinutes())}`
  )
}
