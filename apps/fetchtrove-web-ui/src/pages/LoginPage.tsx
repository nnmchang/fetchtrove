import { useEffect, useState, type FormEvent } from 'react'
import { login, useAuthState } from '../authManager'
import * as api from '../api'
import { useSsoError, withoutSsoError } from '../sso'
import type { SsoInfo } from '../types'
import { buttonStyle, inputStyle } from '../styles'

const ACCENT = 'var(--accent)'

export default function LoginPage() {
  useEffect(() => {
    document.title = 'ログイン - FetchTrove'
  }, [])

  const { error } = useAuthState()
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [sso, setSso] = useState<SsoInfo | null>(null)
  const [ssoError, setSsoError] = useSsoError()

  useEffect(() => {
    // 取得できなくても、パスワードでのログインはできる。
    api.getSsoInfo().then(setSso, () => {})
  }, [])

  const startSso = async () => {
    setSubmitting(true)
    setSsoError(null)
    try {
      window.location.assign(await api.startSso(false, withoutSsoError(window.location)))
    } catch (e) {
      setSsoError((e as Error).message)
      setSubmitting(false)
    }
  }

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!username.trim() || !password || submitting) return
    setSubmitting(true)
    setSsoError(null)
    try {
      await login(username.trim(), password)
    } catch {
      // エラーメッセージは authManager 側で error state に反映済み。
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      style={{
        height: '100%',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        background: 'var(--bg)',
      }}
    >
      <form
        onSubmit={submit}
        style={{
          display: 'flex',
          flexDirection: 'column',
          gap: 14,
          width: 320,
          maxWidth: 'calc(100% - 32px)',
          padding: 28,
          background: 'var(--surface)',
          color: 'var(--text)',
          borderRadius: 12,
          border: '1px solid var(--border)',
          boxShadow: '0 8px 32px rgba(0,0,0,0.08)',
        }}
      >
        <div style={{ fontSize: 16, fontWeight: 600, textAlign: 'center', marginBottom: 4 }}>FetchTrove</div>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          ユーザー名
          <input
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
            autoFocus
          />
        </label>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          パスワード
          <input
            type="password"
            value={password}
            onChange={(e) => setPassword(e.target.value)}
            style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
          />
        </label>
        {(ssoError ?? error) && <div role="alert" style={{ color: 'var(--danger)', fontSize: 12 }}>{ssoError ?? error}</div>}
        <button
          type="submit"
          disabled={submitting || !username.trim() || !password}
          style={{ ...buttonStyle, background: ACCENT, borderColor: ACCENT, color: '#fff', fontWeight: 600 }}
        >
          {submitting ? 'ログイン中...' : 'ログイン'}
        </button>
        {sso?.enabled && (
          <>
            <div style={{ display: 'flex', alignItems: 'center', gap: 10, fontSize: 12, color: 'var(--text-tertiary)' }}>
              <div style={{ flex: 1, borderTop: '1px solid var(--border)' }} />
              または
              <div style={{ flex: 1, borderTop: '1px solid var(--border)' }} />
            </div>
            <button type="button" onClick={startSso} disabled={submitting} style={buttonStyle}>
              {sso.displayName}で続ける
            </button>
          </>
        )}
      </form>
    </div>
  )
}
