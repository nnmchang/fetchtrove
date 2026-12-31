import { describe, expect, it } from 'vitest'
import { decodeText } from './externalText'

describe('decodeText', () => {
  it('reads UTF-8, dropping the BOM', () => {
    const utf8 = new TextEncoder().encode('パスワード: abc')
    expect(decodeText(utf8)).toBe('パスワード: abc')
    expect(decodeText(new Uint8Array([0xef, 0xbb, 0xbf, ...utf8]))).toBe('パスワード: abc')
  })

  it('does not mistake UTF-8 cut in the middle of a character for another encoding', () => {
    const utf8 = new TextEncoder().encode('あい')
    expect(decodeText(utf8.slice(0, 4))).toBe('あ')
  })

  it('falls back to Shift_JIS', () => {
    // 「日本語」のShift_JIS
    expect(decodeText(new Uint8Array([0x93, 0xfa, 0x96, 0x7b, 0x8c, 0xea]))).toBe('日本語')
  })

  it('follows a UTF-16 BOM', () => {
    expect(decodeText(new Uint8Array([0xff, 0xfe, 0x42, 0x30]))).toBe('あ')
  })
})
