import { describe, expect, it } from 'vitest'
import { parseTaskUrls } from './bulkTaskUrls'

describe('parseTaskUrls', () => {
  it('takes one URL per line, ignoring blank lines and surrounding spaces', () => {
    expect(parseTaskUrls('https://a.example/1\n\n  http://b.example/2  \r\n')).toEqual({
      urls: ['https://a.example/1', 'http://b.example/2'],
      invalid: [],
      duplicates: 0,
    })
  })

  it('splits several URLs on the same line', () => {
    expect(parseTaskUrls('https://a.example/1 https://a.example/2\thttps://a.example/3').urls).toEqual([
      'https://a.example/1',
      'https://a.example/2',
      'https://a.example/3',
    ])
  })

  it('keeps only the first of duplicated URLs and counts the rest', () => {
    const parsed = parseTaskUrls('https://a.example/1\nhttps://a.example/2\nhttps://a.example/1\nhttps://a.example/1')
    expect(parsed.urls).toEqual(['https://a.example/1', 'https://a.example/2'])
    expect(parsed.duplicates).toBe(2)
  })

  it('reports tokens that are not http(s) URLs and skips comment lines', () => {
    const parsed = parseTaskUrls('# 新着\nhttps://a.example/1\nftp://a.example/x\na.example/no-scheme\nhttps://')
    expect(parsed.urls).toEqual(['https://a.example/1'])
    expect(parsed.invalid).toEqual(['ftp://a.example/x', 'a.example/no-scheme', 'https://'])
  })
})
