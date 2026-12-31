import { describe, expect, it } from 'vitest'
import {
  buildProxyUpdate,
  describeProxyStatus,
  describeWebshareStatus,
  formFromSettings,
  splitProxyLines,
  type ProxyForm,
} from './proxySettings'

const form = (overrides: Partial<ProxyForm> = {}): ProxyForm => ({
  urls: 'http://proxy.example:8080',
  username: '',
  password: '',
  noProxy: '',
  clearPassword: false,
  perProxyConcurrency: false,
  ...overrides,
})

describe('buildProxyUpdate', () => {
  it('sends null for blank fields, trims the others and sends one proxy per line', () => {
    expect(
      buildProxyUpdate(form({ urls: '  http://p:1  \n\n1.2.3.4:80:u:pw\n', username: ' ', noProxy: '' })),
    ).toEqual({
      urls: ['http://p:1', '1.2.3.4:80:u:pw'],
      username: null,
      noProxy: null,
      perProxyConcurrency: false,
    })
  })

  it('omits the password when it is left blank so the saved one is kept', () => {
    const update = buildProxyUpdate(form({ username: 'u', password: '' }))
    expect('password' in update).toBe(false)
  })

  it('sends a typed password as-is, without trimming', () => {
    expect(buildProxyUpdate(form({ username: 'u', password: ' pa ss ' })).password).toBe(' pa ss ')
  })

  it('sends an empty string to delete the saved password, even if one was typed', () => {
    expect(buildProxyUpdate(form({ username: 'u', password: 'ignored', clearPassword: true })).password).toBe('')
  })

  it('sends no proxies to turn the proxy off', () => {
    expect(buildProxyUpdate(form({ urls: '   \n ' })).urls).toEqual([])
  })

  it('sends whether concurrency is counted per proxy', () => {
    expect(buildProxyUpdate(form({ perProxyConcurrency: true })).perProxyConcurrency).toBe(true)
  })
})

describe('splitProxyLines', () => {
  it('keeps one proxy per non-empty line', () => {
    expect(splitProxyLines(' a \r\n\nb')).toEqual(['a', 'b'])
  })
})

describe('formFromSettings', () => {
  it('fills the form from the saved settings and never has a password', () => {
    expect(
      formFromSettings({
        urls: ['http://p:1', 'http://q:2'],
        username: 'u',
        hasPassword: true,
        noProxy: 'localhost',
        perProxyConcurrency: true,
      }),
    ).toEqual({
      urls: 'http://p:1\nhttp://q:2',
      username: 'u',
      password: '',
      noProxy: 'localhost',
      clearPassword: false,
      perProxyConcurrency: true,
    })
    expect(
      formFromSettings({ urls: [], username: null, hasPassword: false, noProxy: null, perProxyConcurrency: false }).urls,
    ).toBe('')
  })
})

describe('describeProxyStatus', () => {
  it('says which source the proxy comes from', () => {
    expect(describeProxyStatus(['http://p:1'], true)).toContain('画面で設定')
    expect(describeProxyStatus(['http://p:1'], false)).toContain('環境変数')
    expect(describeProxyStatus([], false)).toContain('使っていません')
  })

  it('says how many proxies are used in turn', () => {
    expect(describeProxyStatus(['http://p:1', 'http://q:2', 'http://r:3'], true)).toContain(
      '3件のプロキシを使い分けて通信しています: http://p:1 ほか2件',
    )
  })
})

describe('describeWebshareStatus', () => {
  it('says whether WebShare is used and how many proxies it gave', () => {
    expect(describeWebshareStatus(false, 0, null)).toContain('使っていません')
    expect(describeWebshareStatus(true, 10, null)).toContain('10 件')
  })
})
