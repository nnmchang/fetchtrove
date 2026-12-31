import { describe, expect, it } from 'vitest'
import { formatBytes, isActive, statusText } from './externalLinkStatus'

describe('formatBytes', () => {
  it('uses one decimal below 10 and none above', () => {
    expect(formatBytes(512)).toBe('512 B')
    expect(formatBytes(1536)).toBe('1.5 KB')
    expect(formatBytes(20 * 1024 * 1024)).toBe('20 MB')
  })
})

describe('statusText', () => {
  const base = { status: null, receivedBytes: null, totalBytes: null } as const

  it('describes each status', () => {
    expect(statusText(base)).toBe('未ダウンロード')
    expect(statusText({ ...base, status: 'queued' })).toBe('順番待ち')
    expect(statusText({ ...base, status: 'running' })).toBe('リンクを解除中...')
    expect(statusText({ ...base, status: 'running', receivedBytes: 1024 })).toBe('ダウンロード中 1.0 KB')
    expect(statusText({ ...base, status: 'running', receivedBytes: 512, totalBytes: 2048 })).toBe(
      'ダウンロード中 512 B / 2.0 KB(25%)',
    )
    expect(statusText({ ...base, status: 'done', fileSize: 3 * 1024 * 1024 })).toBe('保存済み(3.0 MB)')
    expect(statusText({ ...base, status: 'done' })).toBe('保存済み')
    expect(statusText({ ...base, status: 'failed' })).toBe('失敗')
  })

  it('treats only queued and running as active', () => {
    expect(isActive({ status: 'queued' })).toBe(true)
    expect(isActive({ status: 'running' })).toBe(true)
    expect(isActive({ status: 'failed' })).toBe(false)
    expect(isActive({ status: null })).toBe(false)
  })
})
