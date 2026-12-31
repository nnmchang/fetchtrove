// 作品一覧の検索語の書き方(`title:xxx`・`tag:xxx`・`author:xxx`・`-`で除く・
// `=`で値全体と一致・`"`で囲んで空白を含める・`has:video`/`is:manga`で作品の状態)。実際の検索はサーバーが行う
// (`crates/fetchtrove/src/library/query_syntax.rs`)。ここでは検索条件を
// チップで表示したり、タグをクリックして条件に足し引きしたりするために、
// 同じ規則で解析する。書き方を変えるときは両方を揃えること。

export type SearchField = 'any' | 'title' | 'tag' | 'author' | 'source' | 'has' | 'is'

export interface SearchTerm {
  field: SearchField
  /**
   * 探す文字列(囲みの`"`は除いたもの)。空にはならない。`has:`・`is:`の語では、
   * 値の表示名(`動画を含む`等。[`FLAG_VALUES`]の`label`)。
   */
  text: string
  /** `true`ならこの語に一致する作品を除く。 */
  negated: boolean
  /** `true`なら部分一致ではなく値全体との一致。 */
  exact: boolean
  /** 検索語の中でこの語が占める範囲(`start`以上`end`未満)。チップの×で消すため。 */
  start: number
  end: number
}

export const FIELD_LABELS: Record<SearchField, string> = {
  any: 'キーワード',
  title: 'タイトル',
  tag: 'タグ',
  author: '作者',
  source: '取得元',
  has: '状態',
  is: '種別',
}

/** `has:`・`is:`に書ける値。 */
export interface FlagValue {
  /** 補完で書き込む値。 */
  value: string
  /** チップ・候補に出す説明。 */
  label: string
  /** 書ける値(小文字。`value`を含む)。 */
  aliases: string[]
}

export const FLAG_VALUES: Record<'has' | 'is', FlagValue[]> = {
  has: [
    { value: 'video', label: '動画を含む', aliases: ['video', 'videos', '動画'] },
    { value: 'description', label: '概要文がある', aliases: ['description', 'desc', '概要', '概要文'] },
    { value: 'link', label: '外部リンクがある', aliases: ['link', 'links', 'リンク', '外部リンク'] },
  ],
  is: [
    { value: 'manga', label: '漫画', aliases: ['manga', '漫画', 'マンガ'] },
    { value: 'illustration', label: 'イラスト', aliases: ['illustration', 'illust', 'イラスト'] },
    { value: 'video', label: '動画', aliases: ['video', '動画'] },
  ],
}


const FIELD_NAMES: Record<string, Exclude<SearchField, 'any'>> = {
  title: 'title',
  タイトル: 'title',
  tag: 'tag',
  tags: 'tag',
  タグ: 'tag',
  author: 'author',
  creator: 'author',
  作者: 'author',
  クリエイター: 'author',
  source: 'source',
  site: 'source',
  取得元: 'source',
  サイト: 'source',
}

const isFlagField = (name: string): name is 'has' | 'is' => name === 'has' || name === 'is'

const QUOTES = /["＂“”]/gu
const isQuote = (c: string) => c === '"' || c === '＂' || c === '“' || c === '”'
const isColon = (c: string) => c === ':' || c === '：'
const withoutQuotes = (text: string) => text.replace(QUOTES, '')
const isSpace = (c: string) => /\s/u.test(c)

/** 空白(引用符の中を除く)で区切った語と、その範囲。引用符は残したまま返す。 */
function splitWords(text: string): { word: string; start: number; end: number }[] {
  const words: { word: string; start: number; end: number }[] = []
  let start: number | null = null
  let quoted = false
  let i = 0
  for (const c of text) {
    if (isSpace(c) && !quoted) {
      if (start !== null) {
        words.push({ word: text.slice(start, i), start, end: i })
        start = null
      }
    } else {
      if (start === null) start = i
      if (isQuote(c)) quoted = !quoted
    }
    i += c.length
  }
  if (start !== null) words.push({ word: text.slice(start), start, end: text.length })
  return words
}

/** 1語を解析する。中身が空(`tag:`・`-`だけ等。入力の途中)なら`null`。 */
function parseWord(word: string): Omit<SearchTerm, 'start' | 'end'> | null {
  let rest = word
  let negated = false
  if (rest.startsWith('-') || rest.startsWith('－')) {
    negated = true
    rest = rest.slice(1)
  }
  const colon = /[:：]/u.exec(rest)
  const flagField = colon ? rest.slice(0, colon.index).toLowerCase() : ''
  if (colon && isFlagField(flagField)) {
    const value = withoutQuotes(rest.slice(colon.index + 1)).trim()
    if (!value) return null
    const flag = FLAG_VALUES[flagField].find((v) => v.aliases.includes(value.toLowerCase()))
    if (flag) return { field: flagField, text: flag.label, negated, exact: false }
  }
  let field: SearchField = 'any'
  let exact = false
  // 区切りの記号はどれも1文字(UTF-16で1単位)なので、位置はそのまま使える。
  const stop = /[:："＂“”]/u.exec(rest)
  if (stop && isColon(stop[0])) {
    const named = FIELD_NAMES[rest.slice(0, stop.index).toLowerCase()]
    if (named) {
      field = named
      rest = rest.slice(stop.index + 1)
      if (rest.startsWith('=') || rest.startsWith('＝')) {
        exact = true
        rest = rest.slice(1)
      }
    }
  }
  const text = withoutQuotes(rest).trim()
  if (!text) return null
  return { field, text, negated, exact }
}

/** 検索語を語ごとに分けて解析する。 */
export function parseSearchQuery(query: string): SearchTerm[] {
  const terms: SearchTerm[] = []
  for (const { word, start, end } of splitWords(query)) {
    const term = parseWord(word)
    if (term) terms.push({ ...term, start, end })
  }
  return terms
}

/** 値を検索語に書くときの形(空白・引用符・コロンを含むなら`"`で囲む)。 */
function formatValue(text: string, field: SearchField): string {
  const value = withoutQuotes(text)
  const needsQuote = /[\s:：]/u.test(value) || (field === 'any' && /^[-－]/.test(value))
  return needsQuote ? `"${value}"` : value
}

/** 1語を検索語に書く形にする。 */
export function formatSearchTerm(term: Pick<SearchTerm, 'field' | 'text' | 'negated' | 'exact'>): string {
  const field = term.field === 'any' ? '' : `${term.field}:${term.exact ? '=' : ''}`
  return `${term.negated ? '-' : ''}${field}${formatValue(term.text, term.field)}`
}

/** 検索語から`term`の語を取り除く。 */
export function removeSearchTerm(query: string, term: Pick<SearchTerm, 'start' | 'end'>): string {
  const before = query.slice(0, term.start).trimEnd()
  const after = query.slice(term.end).trimStart()
  return before && after ? `${before} ${after}` : before || after
}

/** 検索語の末尾に1語足す。 */
export function appendSearchTerm(
  query: string,
  term: Pick<SearchTerm, 'field' | 'text' | 'negated' | 'exact'>,
): string {
  const head = query.trim()
  const added = formatSearchTerm(term)
  return head ? `${head} ${added}` : added
}

/** 絞り込みに使っている(除くのではない)タグの語。 */
export function activeTagTexts(query: string): string[] {
  return parseSearchQuery(query)
    .filter((term) => term.field === 'tag' && !term.negated)
    .map((term) => term.text)
}

/**
 * タグの絞り込みを切り替える。そのタグちょうどの`tag:`の語があれば取り除き、
 * 無ければ足す(作品カードのタグをクリックしたとき)。
 */
export function toggleTagTerm(query: string, tag: string): string {
  const existing = parseSearchQuery(query).find((term) => term.field === 'tag' && !term.negated && term.text === tag)
  if (existing) return removeSearchTerm(query, existing)
  return appendSearchTerm(query, { field: 'tag', text: tag, negated: false, exact: false })
}

/**
 * 以前の別々の欄(タグ検索・フォルダの作者名での絞り込み)の値を、検索語に書き足す
 * (以前のURL・保存済みのお気に入りを開いたとき)。
 */
export function mergeLegacyFilters(query: string, tags: readonly string[], author = ''): string {
  let merged = query
  for (const tag of tags) {
    if (tag.trim()) merged = appendSearchTerm(merged, { field: 'tag', text: tag.trim(), negated: false, exact: false })
  }
  if (author.trim()) {
    merged = appendSearchTerm(merged, { field: 'author', text: author.trim(), negated: false, exact: false })
  }
  return merged
}

/**
 * 入力中の語(候補を出して補完するため)。`tag:`・`author:`・`source:`・`has:`・`is:`の語なら
 * その値を、項目名の無い語(`any`)なら項目名(`so`→`source:`)や`tag:〜`等の語全体を補完する。
 */
export interface Completion {
  /** 補完する項目。`any`は項目名の無い語。 */
  field: 'tag' | 'author' | 'source' | 'has' | 'is' | 'any'
  /** 置き換える範囲。 */
  start: number
  end: number
  /** `-tag:=`のような、値の前の部分(補完しても残す)。 */
  prefix: string
  /** 入力途中の値。 */
  partial: string
}

/**
 * カーソル位置`caret`にある語が`tag:`・`author:`・`source:`・`has:`・`is:`で始まっていれば
 * その語の情報を、項目名の無い語ならそれを`any`として返す。
 */
export function completionAt(query: string, caret: number): Completion | null {
  let start = caret
  while (start > 0 && !isSpace(query[start - 1])) start--
  let end = caret
  while (end < query.length && !isSpace(query[end])) end++
  const match = /^([-－]?)(tags?|タグ|author|creator|作者|クリエイター|source|site|取得元|サイト|has|is)([:：])([=＝]?)["＂“”]?([^"＂“”]*)$/iu.exec(
    query.slice(start, caret),
  )
  if (!match) {
    // 項目名の無い書きかけの語(`-`の後も含む)。引用符・コロン・`=`を含む語は対象外。
    const bare = /^([-－]?)([^-－:：=＝"＂“”][^:："＂“”]*)$/u.exec(query.slice(start, caret))
    if (!bare) return null
    return { field: 'any', start, end, prefix: bare[1], partial: bare[2] }
  }
  const [, minus, name, colon, equals, partial] = match
  const lower = name.toLowerCase()
  const field = isFlagField(lower) ? lower : (FIELD_NAMES[lower] as 'tag' | 'author' | 'source')
  if (isFlagField(field) && equals) return null
  return { field, start, end, prefix: `${minus}${name}${colon}${equals}`, partial }
}

/**
 * 補完の候補`value`を選んだ後の検索語と、カーソルを置く位置。項目名の無い語(`any`)では
 * `value`は語全体(書く形に整えたもの)で、`source:`のように項目名だけなら続けて値を
 * 入力できるよう空白を足さない。
 */
export function applyCompletion(query: string, completion: Completion, value: string): { query: string; caret: number } {
  const body = completion.field === 'any' ? value : formatValue(value, completion.field)
  const inserted = `${completion.prefix}${body}${completion.field === 'any' && isColon(value.slice(-1)) ? '' : ' '}`
  const after = query.slice(completion.end).trimStart()
  const next = `${query.slice(0, completion.start)}${inserted}${after}`
  return { query: next, caret: completion.start + inserted.length }
}

/** 大文字・小文字や全角・半角の違いを無視して比べるための正規化。 */
export const normalizeForSearch = (text: string) => text.normalize('NFKC').toLowerCase()

/** 補完の候補にするタグ・作者1件分([`buildNameIndex`]で作る)。 */
export interface IndexedName {
  name: string
  /** その名前を持つ作品の数。 */
  count: number
  /** [`normalizeForSearch`]済みの`name`(入力のたびに正規化し直さないため)。 */
  normalized: string
}

/** タグ・作者の一覧を、補完で引ける形(正規化済み・作品の多い順)にする。 */
export function buildNameIndex(list: readonly { name: string; count: number }[]): IndexedName[] {
  return list
    .map(({ name, count }) => ({ name, count, normalized: normalizeForSearch(name) }))
    .sort((a, b) => b.count - a.count)
}

/**
 * `partial`を含むタグ・作者(前方一致を先に、それぞれ作品の多い順)。`index`は
 * [`buildNameIndex`]の結果(作品の多い順)であること。
 */
export function matchNames(index: readonly IndexedName[], partial: string, limit = 8): IndexedName[] {
  const needle = normalizeForSearch(partial.trim())
  const prefixed: IndexedName[] = []
  const contained: IndexedName[] = []
  for (const item of index) {
    if (item.normalized.startsWith(needle)) prefixed.push(item)
    else if (contained.length < limit && item.normalized.includes(needle)) contained.push(item)
    if (prefixed.length >= limit) break
  }
  return [...prefixed, ...contained].slice(0, limit)
}

/** 補完の候補1件分。 */
export interface Suggestion {
  /** 書き込む値。 */
  value: string
  /** 候補に出す文字列。 */
  label: string
  /** 候補の横に薄く出す説明(`タグ`・`取得元`等)。 */
  description?: string
  /** その候補に一致する作品の数(タグ・作者)。 */
  count?: number
}

/** 項目名の補完候補(書ける名前。先頭が正式名)と、その説明。 */
const FIELD_KEYWORDS: { names: string[]; description: string }[] = [
  { names: ['title', 'タイトル'], description: 'タイトルに含む' },
  { names: ['tag', 'tags', 'タグ'], description: 'タグに含む' },
  { names: ['author', 'creator', '作者', 'クリエイター'], description: '作者に含む' },
  { names: ['source', 'site', '取得元', 'サイト'], description: '取得元のURLに含む' },
  { names: ['has'], description: '状態(動画・概要文・外部リンク)' },
  { names: ['is'], description: '種別(漫画・イラスト・動画)' },
]

/**
 * 項目名の無い語の補完候補。項目名(前方一致)、`has:`・`is:`の値、タグ、作者、取得元の順に、
 * 語全体(`tag:"Blue Archive"`等)を書き込む候補として出す。
 */
function keywordSuggestions(
  partial: string,
  tags: readonly IndexedName[],
  authors: readonly IndexedName[],
  sources: readonly { host: string; label: string }[],
  limit = 10,
): Suggestion[] {
  const needle = normalizeForSearch(partial.trim())
  if (!needle) return []
  const suggestions: Suggestion[] = []
  for (const { names, description } of FIELD_KEYWORDS) {
    // 正式名・別名のうち、最初に前方一致したもの(`タ`なら`タイトル:`・`タグ:`)を書き込む。
    const name = names.find((n) => normalizeForSearch(n).startsWith(needle))
    if (name) suggestions.push({ value: `${name}:`, label: `${name}:`, description })
  }
  for (const field of ['has', 'is'] as const) {
    for (const flag of FLAG_VALUES[field]) {
      if (flag.aliases.some((alias) => normalizeForSearch(alias).startsWith(needle))) {
        suggestions.push({ value: `${field}:${flag.value}`, label: `${field}:${flag.value}`, description: flag.label })
      }
    }
  }
  for (const tag of matchNames(tags, partial, 5)) {
    const value = formatSearchTerm({ field: 'tag', text: tag.name, negated: false, exact: false })
    suggestions.push({ value, label: tag.name, description: 'タグ', count: tag.count })
  }
  for (const author of matchNames(authors, partial, 3)) {
    const value = formatSearchTerm({ field: 'author', text: author.name, negated: false, exact: false })
    suggestions.push({ value, label: author.name, description: '作者', count: author.count })
  }
  const matchedSources = sources.filter(
    (source) => normalizeForSearch(source.host).includes(needle) || normalizeForSearch(source.label).includes(needle),
  )
  for (const source of matchedSources.slice(0, 3)) {
    suggestions.push({
      value: `source:${source.host}`,
      label: source.label === source.host ? source.host : `${source.host}(${source.label})`,
      description: '取得元',
    })
  }
  return suggestions.slice(0, limit)
}

/**
 * `completion`の語の補完候補。入力し終えた値そのものは出さない(Enterでそのまま
 * 検索できるように)。
 */
export function completionSuggestions(
  completion: Completion,
  facets: {
    tags?: readonly IndexedName[]
    authors?: readonly IndexedName[]
    sources?: readonly { host: string; label: string }[]
  },
): Suggestion[] {
  const { tags = [], authors = [], sources = [] } = facets
  const partial = completion.partial
  if (completion.field === 'any') return keywordSuggestions(partial, tags, authors, sources)
  if (completion.field === 'source') {
    // ホスト名・表示名のどちらで打っても出し、ホスト名を書き込む。
    const needle = normalizeForSearch(partial.trim())
    return sources
      .filter(
        (source) =>
          source.host !== partial &&
          (normalizeForSearch(source.host).includes(needle) || normalizeForSearch(source.label).includes(needle)),
      )
      .slice(0, 8)
      .map((source) => ({
        value: source.host,
        label: source.label === source.host ? source.host : `${source.host}(${source.label})`,
      }))
  }
  if (completion.field === 'tag' || completion.field === 'author') {
    return matchNames(completion.field === 'tag' ? tags : authors, partial)
      .filter((item) => item.name !== partial)
      .map((item) => ({ value: item.name, label: item.name, count: item.count }))
  }
  const needle = normalizeForSearch(partial.trim())
  return FLAG_VALUES[completion.field]
    .filter((flag) => flag.value !== partial && flag.aliases.some((alias) => normalizeForSearch(alias).includes(needle)))
    .map((flag) => ({ value: flag.value, label: `${flag.value}(${flag.label})` }))
}
