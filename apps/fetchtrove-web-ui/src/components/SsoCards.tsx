import { KeyRound, ShieldCheck } from 'lucide-react'
import { useEffect, useState, type CSSProperties, type FormEvent } from 'react'
import * as api from '../api'
import { useSsoError } from '../sso'
import { buttonStyle, inputStyle } from '../styles'
import type { AccountSso, SsoSettings } from '../types'

const cardStyle: CSSProperties = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
}
const headingStyle: CSSProperties = { display: 'flex', alignItems: 'center', gap: 8, fontSize: 14, fontWeight: 600 }
const noteStyle: CSSProperties = { fontSize: 12, color: 'var(--text-tertiary)' }
const labelStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 4,
  fontSize: 12,
  color: 'var(--text-secondary)',
}
const checkStyle: CSSProperties = { display: 'flex', alignItems: 'flex-start', gap: 6, fontSize: 12, color: 'var(--text-secondary)' }
const errorStyle: CSSProperties = { fontSize: 12, color: 'var(--danger)' }

/** 自分のアカウントとSSOの連携。SSOが無効なら何も出さない。 */
export function AccountSsoCard() {
  const [sso, setSso] = useState<AccountSso | null>(null)
  const [error, setError] = useSsoError()
  const [busy, setBusy] = useState(false)

  const load = () => api.getAccountSso().then(setSso)
  useEffect(() => {
    load().catch(() => {})
  }, [])

  if (!sso?.enabled) return null

  const run = async (action: () => Promise<void>) => {
    setBusy(true)
    setError(null)
    try {
      await action()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }
  const link = () => run(async () => window.location.assign(await api.startSso(true, '/settings')))
  const unlink = () => {
    const message = `${sso.displayName}との連携を解除しますか?解除した後は、パスワードでログインします。パスワードを知らない場合は、先に管理者に設定してもらってください。`
    if (window.confirm(message)) void run(() => api.unlinkSso().then(load))
  }

  return (
    <div data-testid="account-sso-card" style={cardStyle}>
      <div style={headingStyle}>
        <KeyRound size={15} color="var(--accent-strong)" />
        {sso.displayName}との連携
      </div>
      <div style={noteStyle}>
        {sso.linked
          ? `${sso.linkedName ? `「${sso.linkedName}」と` : ''}連携済みです。ログイン画面の「${sso.displayName}で続ける」からログインできます。`
          : `連携すると、${sso.displayName}のアカウントでもログインできます。`}
      </div>
      <div>
        <button onClick={sso.linked ? unlink : link} disabled={busy} style={buttonStyle}>
          {sso.linked ? '連携を解除' : '連携する'}
        </button>
      </div>
      {error && (
        <div role="alert" style={errorStyle}>
          {error}
        </div>
      )}
    </div>
  )
}

/** SSOの設定。誰としてログインできるかを左右するので、管理者だけに出す。 */
export function SsoSettingsCard() {
  const [saved, setSaved] = useState<SsoSettings | null>(null)
  const [form, setForm] = useState<SsoSettings | null>(null)
  const [secret, setSecret] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [done, setDone] = useState(false)

  const load = () =>
    api.getSsoSettings().then((s) => {
      setSaved(s)
      setForm(s)
      setSecret('')
    })
  useEffect(() => {
    load().catch(() => {})
  }, [])

  if (!form || !saved) return null

  const update = (patch: Partial<SsoSettings>) => {
    setForm({ ...form, ...patch })
    setDone(false)
  }
  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setBusy(true)
    setError(null)
    setDone(false)
    try {
      const { hasClientSecret: _, ...settings } = form
      await api.updateSsoSettings({ ...settings, clientSecret: secret.trim() || undefined })
      await load()
      setDone(true)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <form data-testid="sso-settings-card" onSubmit={submit} style={cardStyle}>
      <div style={headingStyle}>
        <ShieldCheck size={15} color="var(--accent-strong)" />
        SSO(Authentik)
      </div>
      <div style={noteStyle}>
        Authentikのアカウントでログインできるようにします。パスワードでのログインも引き続き使えます。Authentikで「OAuth2/OpenID
        Connect」のプロバイダーを作り、リダイレクトURIに次のURLを登録してください(複数のURLで開いている場合は、それぞれを登録します)。
      </div>
      <code style={{ fontSize: 12, wordBreak: 'break-all' }}>{window.location.origin}/api/auth/sso/callback</code>
      <label style={checkStyle}>
        <input type="checkbox" checked={form.enabled} onChange={(e) => update({ enabled: e.target.checked })} />
        SSOを有効にする
      </label>
      <label style={labelStyle}>
        発行者(OpenID Configuration Issuer)のURL
        <input
          type="url"
          value={form.issuer}
          onChange={(e) => update({ issuer: e.target.value })}
          placeholder="https://auth.example.com/application/o/fetchtrove/"
          spellCheck={false}
          autoComplete="off"
          style={inputStyle}
        />
      </label>
      <label style={labelStyle}>
        クライアントID
        <input
          value={form.clientId}
          onChange={(e) => update({ clientId: e.target.value })}
          spellCheck={false}
          autoComplete="off"
          style={inputStyle}
        />
      </label>
      <label style={labelStyle}>
        クライアントシークレット
        <input
          type="password"
          value={secret}
          onChange={(e) => {
            setSecret(e.target.value)
            setDone(false)
          }}
          placeholder={saved.hasClientSecret ? '保存済み(変更する場合のみ入力)' : ''}
          autoComplete="new-password"
          style={inputStyle}
        />
      </label>
      <label style={labelStyle}>
        ログイン画面に出す名前
        <input value={form.displayName} onChange={(e) => update({ displayName: e.target.value })} style={inputStyle} />
      </label>
      <label style={checkStyle}>
        <input
          type="checkbox"
          checked={form.autoCreate}
          onChange={(e) => update({ autoCreate: e.target.checked })}
          style={{ marginTop: 2 }}
        />
        <span>
          初めての人のアカウントを自動で作る
          <span style={{ display: 'block', color: 'var(--text-tertiary)' }}>
            オフ(既定)なら、このサーバーのアカウントを持つ人が、自分で連携してから使います。オンにすると、Authentikでこのアプリの利用を許可された人が、一般ユーザーとして入れます。
          </span>
        </span>
      </label>
      <div>
        <button type="submit" disabled={busy} style={{ ...buttonStyle, opacity: busy ? 0.6 : 1 }}>
          {busy ? '確認中...' : '保存'}
        </button>
      </div>
      {done && <div style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>保存しました。</div>}
      {error && (
        <div role="alert" style={errorStyle}>
          {error}
        </div>
      )}
    </form>
  )
}
