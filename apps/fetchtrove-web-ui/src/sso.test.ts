import { expect, it } from 'vitest'
import { ssoErrorMessage, withoutSsoError } from './sso'

it('失敗の理由を文言にし、知らない理由でも何か出す', () => {
  expect(ssoErrorMessage('?q=a')).toBeNull()
  expect(ssoErrorMessage('?ssoError=not_linked')).toContain('連携されていません')
  expect(ssoErrorMessage('?ssoError=unknown')).toContain('認証に失敗しました')
})

it('戻り先のパスから失敗の理由だけを除く', () => {
  expect(withoutSsoError({ pathname: '/library', search: '?q=a%20b' })).toBe('/library?q=a%20b')
  expect(withoutSsoError({ pathname: '/', search: '?ssoError=failed' })).toBe('/')
  expect(withoutSsoError({ pathname: '/x', search: '?a=1&ssoError=failed' })).toBe('/x?a=1')
})
