import { expect, test } from '@playwright/test'
import { createHash, createSign, generateKeyPairSync } from 'node:crypto'
import http from 'node:http'
import type { AddressInfo } from 'node:net'
import { BOOTSTRAP_ADMIN_PASSWORD } from './paths'

// Authentikの代わりに、認証画面を開くとすぐに許可して戻る認証サーバーを立てる。
// SSOの設定はサーバー全体のものなので、1つのテストで通し、最後に無効へ戻す。
// ほかのテストのログインとセッションを共有しないよう、未ログインから始める。
test.use({ storageState: { cookies: [], origins: [] } })

const CLIENT_SECRET = 'e2e-client-secret'
// Authentikの既定と同じく、公開鍵で確かめるRS256で署名する。
const keys = generateKeyPairSync('rsa', { modulusLength: 2048 })
let server: http.Server
let issuer: string

test.beforeAll(async () => {
  const requests = new Map<string, { nonce: string; challenge: string }>()
  server = http.createServer((req, res) => {
    const url = new URL(req.url ?? '/', issuer)
    const json = (body: unknown) => {
      res.setHeader('content-type', 'application/json')
      res.end(JSON.stringify(body))
    }
    if (url.pathname.endsWith('/openid-configuration')) {
      return json({
        issuer,
        authorization_endpoint: new URL('../authorize/', issuer),
        token_endpoint: new URL('../token/', issuer),
        jwks_uri: new URL('jwks/', issuer),
        response_types_supported: ['code'],
        subject_types_supported: ['public'],
        id_token_signing_alg_values_supported: ['RS256'],
      })
    }
    if (url.pathname.endsWith('/jwks/')) return json({ keys: [{ ...keys.publicKey.export({ format: 'jwk' }), kid: 'k1', use: 'sig', alg: 'RS256' }] })
    if (url.pathname.endsWith('/authorize/')) {
      const param = (name: string) => url.searchParams.get(name) ?? ''
      requests.set('code', { nonce: param('nonce'), challenge: param('code_challenge') })
      const back = new URL(param('redirect_uri'))
      back.search = new URLSearchParams({ code: 'code', state: param('state') }).toString()
      res.writeHead(302, { location: back.href })
      return res.end()
    }
    let body = ''
    req.on('data', (chunk) => (body += chunk))
    req.on('end', () => {
      const form = new URLSearchParams(body)
      const request = requests.get(form.get('code') ?? '')
      const challenge = createHash('sha256').update(form.get('code_verifier') ?? '').digest('base64url')
      if (challenge !== request?.challenge) {
        res.statusCode = 400
        return json({ error: 'invalid_grant' })
      }
      const now = Math.floor(Date.now() / 1000)
      const claims = {
        iss: issuer, aud: 'e2e', sub: 'e2e-subject', iat: now, exp: now + 300, nonce: request.nonce,
        preferred_username: 'alice-sso',
      }
      const part = (value: unknown) => Buffer.from(JSON.stringify(value)).toString('base64url')
      const signed = `${part({ alg: 'RS256', typ: 'JWT', kid: 'k1' })}.${part(claims)}`
      const signature = createSign('RSA-SHA256').update(signed).sign(keys.privateKey, 'base64url')
      json({ access_token: 'at', token_type: 'Bearer', id_token: `${signed}.${signature}` })
    })
  })
  await new Promise<void>((resolve) => server.listen(0, '127.0.0.1', resolve))
  issuer = `http://127.0.0.1:${(server.address() as AddressInfo).port}/application/o/fetchtrove/`
})

test.afterAll(() => {
  server.closeAllConnections()
  server.close()
})

test('管理者がSSOを設定し、自分のアカウントと連携して、SSOでログインできる', async ({ page }) => {
  await page.goto('/')
  await page.getByLabel('ユーザー名').fill('admin')
  await page.getByLabel('パスワード').fill(BOOTSTRAP_ADMIN_PASSWORD)
  await page.getByRole('button', { name: 'ログイン', exact: true }).click()
  await expect(page.getByRole('navigation')).toBeVisible()

  try {
    await page.goto('/settings')
    const settings = page.getByTestId('sso-settings-card')
    await expect(settings).toContainText('/api/auth/sso/callback')
    await expect(page.getByTestId('account-sso-card')).toHaveCount(0)
    await settings.getByLabel('SSOを有効にする').check()
    await settings.getByLabel(/発行者/).fill(issuer)
    await settings.getByLabel('クライアントID').fill('e2e')
    await settings.getByLabel('クライアントシークレット').fill(CLIENT_SECRET)
    await settings.getByRole('button', { name: '保存' }).click()
    await expect(settings.getByText('保存しました。')).toBeVisible()

    // 連携する前は、認証できても入れず、理由が出る。
    await page.context().clearCookies({ name: 'csid' })
    await page.goto('/library')
    await page.getByRole('button', { name: 'Authentikで続ける' }).click()
    await expect(page.getByRole('alert')).toContainText('まだ連携されていません')
    await page.getByLabel('ユーザー名').fill('admin')
    await page.getByLabel('パスワード').fill(BOOTSTRAP_ADMIN_PASSWORD)
    await page.getByRole('button', { name: 'ログイン', exact: true }).click()
    await expect(page.getByRole('navigation')).toBeVisible()

    await page.goto('/settings')
    const account = page.getByTestId('account-sso-card')
    await account.getByRole('button', { name: '連携する' }).click()
    await expect(account).toContainText('「alice-sso」と連携済み')

    // ログイン後は、開こうとしていた画面に戻る。
    await page.context().clearCookies({ name: 'csid' })
    await page.goto('/library/series')
    await page.getByRole('button', { name: 'Authentikで続ける' }).click()
    await expect(page.getByRole('navigation')).toBeVisible()
    await expect(page).toHaveURL(/\/library\/series$/)
  } finally {
    // SSOで入れなかったときも戻せるよう、管理者としてログインし直してから戻す。
    const api = page.request
    await api.post('/api/auth/login', { data: { username: 'admin', password: BOOTSTRAP_ADMIN_PASSWORD } })
    await api.delete('/api/account/sso')
    await api.put('/api/admin/sso', {
      data: { enabled: false, displayName: '', issuer: '', clientId: '', autoCreate: false },
    })
  }
})
