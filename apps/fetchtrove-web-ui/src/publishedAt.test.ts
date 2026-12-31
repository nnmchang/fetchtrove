import { describe, expect, it } from 'vitest'
import { formatPublishedAt } from './publishedAt'

describe('formatPublishedAt', () => {
  it('shows a date-only value as is, without shifting it by the time zone', () => {
    expect(formatPublishedAt('2024-01-31')).toBe('2024/01/31')
  })

  it('shows a date-time in the local time zone', () => {
    const local = new Date('2024-01-31T12:34:56Z')
    const pad = (n: number) => String(n).padStart(2, '0')
    const expected =
      `${local.getFullYear()}/${pad(local.getMonth() + 1)}/${pad(local.getDate())} ` +
      `${pad(local.getHours())}:${pad(local.getMinutes())}`
    expect(formatPublishedAt('2024-01-31T12:34:56Z')).toBe(expected)
    expect(formatPublishedAt('2024-01-31T21:34:56+09:00')).toBe(expected)
  })

  it('falls back to the raw value when it cannot be read', () => {
    expect(formatPublishedAt('不明')).toBe('不明')
  })
})
