// 「URLから一括登録」の入力欄(1行1URL)を、登録するURLの一覧に分解する。

export interface ParsedTaskUrls {
  /** 登録対象のURL(入力順・重複を除いたもの)。 */
  urls: string[]
  /** http(s)のURLとして読めなかった行(前後の空白を除いたもの)。 */
  invalid: string[]
  /** 入力内で2回目以降に現れたため除いたURLの件数。 */
  duplicates: number
}

/**
 * 改行・空白区切りでURLを取り出す。空行と`#`で始まる行(メモ用)は無視し、
 * 同じURLは最初の1つだけを残す。ブラウザのタブ一覧などから貼り付けた際に
 * 1行に複数並んでいても拾えるよう、行内の空白でも区切る。
 */
export function parseTaskUrls(text: string): ParsedTaskUrls {
  const urls: string[] = []
  const invalid: string[] = []
  const seen = new Set<string>()
  let duplicates = 0
  for (const line of text.split(/\r?\n/)) {
    const trimmed = line.trim()
    if (!trimmed || trimmed.startsWith('#')) continue
    for (const token of trimmed.split(/\s+/)) {
      if (!isHttpUrl(token)) {
        invalid.push(token)
        continue
      }
      if (seen.has(token)) {
        duplicates++
        continue
      }
      seen.add(token)
      urls.push(token)
    }
  }
  return { urls, invalid, duplicates }
}

function isHttpUrl(value: string): boolean {
  if (!/^https?:\/\//i.test(value)) return false
  try {
    new URL(value)
    return true
  } catch {
    return false
  }
}
