import { describe, expect, it } from 'vitest'
import {
  activeTagTexts,
  appendSearchTerm,
  applyCompletion,
  completionAt,
  completionSuggestions,
  mergeLegacyFilters,
  parseSearchQuery,
  removeSearchTerm,
  buildNameIndex,
  matchNames,
  toggleTagTerm,
} from './searchQuery'

const brief = (query: string) =>
  parseSearchQuery(query).map(({ field, text, negated, exact }) => ({ field, text, negated, exact }))

describe('parseSearchQuery', () => {
  it('何も付けない語はすべての項目から探す', () => {
    expect(brief('  魔法少女　まどか ')).toEqual([
      { field: 'any', text: '魔法少女', negated: false, exact: false },
      { field: 'any', text: 'まどか', negated: false, exact: false },
    ])
  })

  it('項目名は英語・日本語・別名のどれでもよく、全角のコロンも使える', () => {
    expect(brief('title:魔法 TAG:アニメ creator:山田 作者：田中 tags:y').map((t) => [t.field, t.text])).toEqual([
      ['title', '魔法'],
      ['tag', 'アニメ'],
      ['author', '山田'],
      ['author', '田中'],
      ['tag', 'y'],
    ])
  })

  it('引用符で空白を含められ、知らない項目名は語の一部になる', () => {
    expect(brief('tag:"Blue Archive" Re:ゼロ tag:“全角 引用”').map((t) => [t.field, t.text])).toEqual([
      ['tag', 'Blue Archive'],
      ['any', 'Re:ゼロ'],
      ['tag', '全角 引用'],
    ])
  })

  it('source: は取得元', () => {
    expect(brief('source:alpha -取得元:=example.com')).toEqual([
      { field: 'source', text: 'alpha', negated: false, exact: false },
      { field: 'source', text: 'example.com', negated: true, exact: true },
    ])
  })

  it('- で除き、= で値全体と一致させる', () => {
    expect(brief('-tag:R-18 tag:=フルカラー a-b')).toEqual([
      { field: 'tag', text: 'R-18', negated: true, exact: false },
      { field: 'tag', text: 'フルカラー', negated: false, exact: true },
      { field: 'any', text: 'a-b', negated: false, exact: false },
    ])
  })

  it('入力途中の空の語は無視する', () => {
    expect(brief('tag: - "" title:= -tag: has: is:')).toEqual([])
  })

  it('has: / is: は作品の状態で、知らない値は語の一部になる', () => {
    expect(brief('has:video -HAS：動画 has:"概要" is:漫画 has:foo')).toEqual([
      { field: 'has', text: '動画を含む', negated: false, exact: false },
      { field: 'has', text: '動画を含む', negated: true, exact: false },
      { field: 'has', text: '概要文がある', negated: false, exact: false },
      { field: 'is', text: '漫画', negated: false, exact: false },
      { field: 'any', text: 'has:foo', negated: false, exact: false },
    ])
  })

  it('語の範囲を返す', () => {
    const [a, b] = parseSearchQuery(' ab tag:"c d"')
    expect([a.start, a.end, b.start, b.end]).toEqual([1, 3, 4, 13])
  })
})

describe('語の足し引き', () => {
  it('語を取り除くと前後の空白を詰める', () => {
    const query = 'a tag:b  c'
    expect(removeSearchTerm(query, parseSearchQuery(query)[1])).toBe('a c')
    expect(removeSearchTerm(query, parseSearchQuery(query)[0])).toBe('tag:b  c')
  })

  it('空白を含む値は引用符で囲んで足す', () => {
    expect(appendSearchTerm('a', { field: 'tag', text: 'Blue Archive', negated: false, exact: false })).toBe(
      'a tag:"Blue Archive"',
    )
    expect(appendSearchTerm('', { field: 'author', text: 'x', negated: true, exact: true })).toBe('-author:=x')
  })

  it('タグのクリックで足し、もう一度で取り除く', () => {
    const added = toggleTagTerm('魔法', 'Blue Archive')
    expect(added).toBe('魔法 tag:"Blue Archive"')
    expect(activeTagTexts(added)).toEqual(['Blue Archive'])
    expect(toggleTagTerm(added, 'Blue Archive')).toBe('魔法')
  })

  it('以前のタグ欄・フォルダの絞り込みを検索語へ書き足す', () => {
    expect(mergeLegacyFilters('q', ['a', ' ', 'b c'], 'han')).toBe('q tag:a tag:"b c" author:han')
    expect(mergeLegacyFilters('', [])).toBe('')
  })
})

describe('タグの補完', () => {
  it('カーソル位置の tag: の語を見つける', () => {
    expect(completionAt('a -tag:=ma', 10)).toEqual({ field: 'tag', start: 2, end: 10, prefix: '-tag:=', partial: 'ma' })
    expect(completionAt('タグ："ブ', 5)).toEqual({ field: 'tag', start: 0, end: 5, prefix: 'タグ：', partial: 'ブ' })
    expect(completionAt('title:ma', 8)).toBeNull()
    expect(completionAt('tag:a b', 7)).toEqual({ field: 'any', start: 6, end: 7, prefix: '', partial: 'b' })
    expect(completionAt('tag:a ', 6)).toBeNull()
    expect(completionAt('"bl', 3)).toBeNull()
  })

  it('候補を選ぶと語を置き換え、続けて入力できるよう空白を足す', () => {
    const query = 'x tag:bl y'
    const completion = completionAt(query, 8)!
    expect(applyCompletion(query, completion, 'Blue Archive')).toEqual({
      query: 'x tag:"Blue Archive" y',
      caret: 21,
    })
  })

  it('候補は前方一致を先に、それぞれ作品の多い順で、全角・大文字小文字を区別せずに出す', () => {
    const index = buildNameIndex([
      { name: 'xab', count: 9 },
      { name: 'Abc', count: 1 },
      { name: 'ＡＢＤ', count: 5 },
      { name: 'ｚ', count: 3 },
    ])
    const names = (partial: string, limit?: number) => matchNames(index, partial, limit).map((n) => n.name)
    expect(names('AB')).toEqual(['ＡＢＤ', 'Abc', 'xab'])
    expect(names('', 2)).toEqual(['xab', 'ＡＢＤ'])
  })

  it('author: は作者名を作品の多い順に補完し、作品数を添える', () => {
    const authors = buildNameIndex([
      { name: '山田 太郎', count: 2 },
      { name: '山田花子', count: 7 },
    ])
    const completion = completionAt('作者:山田', 5)!
    expect(completion.field).toBe('author')
    expect(completionSuggestions(completion, { authors })).toEqual([
      { value: '山田花子', label: '山田花子', count: 7 },
      { value: '山田 太郎', label: '山田 太郎', count: 2 },
    ])
    expect(applyCompletion('作者:山田', completion, '山田 太郎').query).toBe('作者:"山田 太郎" ')
  })

  it('has: / is: の値を補完する', () => {
    const has = completionAt('-has:', 5)!
    expect(has).toEqual({ field: 'has', start: 0, end: 5, prefix: '-has:', partial: '' })
    expect(completionSuggestions(has, {}).map((s) => s.value)).toEqual(['video', 'description', 'link'])
    expect(completionSuggestions(completionAt('is:動', 4)!, {}).map((s) => s.value)).toEqual(['video'])
    expect(completionSuggestions(completionAt('is:video', 8)!, {})).toEqual([])
    expect(completionAt('has:=v', 6)).toBeNull()
    expect(applyCompletion('has:vi', completionAt('has:vi', 6)!, 'video')).toEqual({ query: 'has:video ', caret: 10 })
  })

  it('source: は取得元のホスト名・表示名から補完し、ホスト名を書き込む', () => {
    const sources = [
      { host: 'patrons.example', label: 'Patrons' },
      { host: 'comics.example', label: 'コミックの庭' },
    ]
    const completion = completionAt('-サイト:コミック', 7)!
    expect(completion.field).toBe('source')
    expect(completionSuggestions(completion, { sources })).toEqual([
      { value: 'comics.example', label: 'comics.example(コミックの庭)' },
    ])
    expect(applyCompletion('-サイト:コミック', completion, 'comics.example').query).toBe('-サイト:comics.example ')
    expect(completionSuggestions(completionAt('source:=PAT', 11)!, { sources }).map((s) => s.value)).toEqual([
      'patrons.example',
    ])
  })

  it('項目名の無い語では項目名を前方一致で補完し、値を続けて書けるよう空白を足さない', () => {
    const completion = completionAt('x -so', 5)!
    expect(completion).toEqual({ field: 'any', start: 2, end: 5, prefix: '-', partial: 'so' })
    expect(completionSuggestions(completion, {})).toEqual([
      { value: 'source:', label: 'source:', description: '取得元のURLに含む' },
    ])
    expect(applyCompletion('x -so', completion, 'source:')).toEqual({ query: 'x -source:', caret: 10 })
    // 書き込んだ後は、そのまま取得元の値の補完になる。
    expect(completionAt('x -source:', 10)?.field).toBe('source')
    // 日本語の別名でも出し、打った名前の形で書き込む。
    expect(completionSuggestions(completionAt('タ', 1)!, {}).map((s) => s.value)).toEqual(['タイトル:', 'タグ:'])
    expect(completionSuggestions(completionAt('si', 2)!, {}).map((s) => s.value)).toEqual(['site:'])
  })

  it('項目名の無い語では has:/is: の値・タグ・作者・取得元も語全体として補完する', () => {
    const sources = [{ host: 'patrons.example', label: 'Patrons' }]
    const tags = buildNameIndex([
      { name: 'blush', count: 1 },
      { name: 'Blue Archive', count: 4 },
      { name: 'pa', count: 2 },
    ])
    const authors = buildNameIndex([{ name: 'Blueberry', count: 3 }])
    expect(completionSuggestions(completionAt('vi', 2)!, {}).map((s) => s.value)).toEqual(['has:video', 'is:video'])
    expect(completionSuggestions(completionAt('bl', 2)!, { tags, authors }).map((s) => s.value)).toEqual([
      'tag:"Blue Archive"',
      'tag:blush',
      'author:Blueberry',
    ])
    expect(completionSuggestions(completionAt('pa', 2)!, { tags, sources }).map((s) => s.value)).toEqual([
      'tag:pa',
      'source:patrons.example',
    ])
    const query = '-bl y'
    expect(applyCompletion(query, completionAt(query, 3)!, 'tag:"Blue Archive"')).toEqual({
      query: '-tag:"Blue Archive" y',
      caret: 20,
    })
  })
})

