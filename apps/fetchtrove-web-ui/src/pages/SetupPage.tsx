import { useEffect, useState, type FormEvent } from 'react'
import { useLocation, useNavigate } from 'react-router-dom'
import { completeSetup, getSetupInfo } from '../api'
import { bootstrapAuth } from '../authManager'
import { buttonStyle, inputStyle } from '../styles'

const ACCENT = 'var(--accent)'

/**
 * 招待URL(`/setup/:token`)。未ログインの状態からアクセスされる前提の
 * 画面なので、App.tsx側でログイン状態のチェックより前段でこのページを
 * 出す(通常のRoutesの外)。そのためReact Routerの`useParams`は使わず、
 * `location.pathname`から直接tokenを取り出す。
 */
export default function SetupPage() {
  const location = useLocation()
  const navigate = useNavigate()
  const token = location.pathname.replace(/^\/setup\//, '')

  const [info, setInfo] = useState<{ isAdmin: boolean } | 'loading' | 'invalid'>('loading')
  const [username, setUsername] = useState('')
  const [password, setPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [submitting, setSubmitting] = useState(false)

  useEffect(() => {
    document.title = 'アカウント作成 - FetchTrove'
  }, [])

  useEffect(() => {
    getSetupInfo(token)
      .then((res) => setInfo(res))
      .catch(() => setInfo('invalid'))
  }, [token])

  const mismatch = confirmPassword.length > 0 && password !== confirmPassword

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    if (!username.trim() || !password || mismatch || submitting) return
    setSubmitting(true)
    try {
      await completeSetup(token, username.trim(), password)
      await bootstrapAuth()
      await navigate('/', { replace: true })
    } catch (err) {
      setError((err as Error).message)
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
      {info === 'loading' && <div style={{ color: 'var(--text-tertiary)' }}>確認中...</div>}

      {info === 'invalid' && (
        <div
          style={{
            width: 320,
            maxWidth: 'calc(100% - 32px)',
            padding: 28,
            background: 'var(--surface)',
            borderRadius: 12,
            border: '1px solid var(--border)',
            boxShadow: '0 8px 32px rgba(0,0,0,0.08)',
            textAlign: 'center',
            color: 'var(--danger)',
          }}
        >
          このURLは無効か、有効期限が切れています。発行した管理者に再発行を依頼してください。
        </div>
      )}

      {info !== 'loading' && info !== 'invalid' && (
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
          <div style={{ fontSize: 16, fontWeight: 600, textAlign: 'center', marginBottom: 4 }}>
            {info.isAdmin ? '管理者アカウントを作成' : 'アカウントを作成'}
          </div>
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
              autoComplete="new-password"
            />
          </label>
          <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
            パスワード(確認)
            <input
              type="password"
              value={confirmPassword}
              onChange={(e) => setConfirmPassword(e.target.value)}
              style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
              autoComplete="new-password"
            />
            {mismatch && <span style={{ color: 'var(--danger)' }}>一致しません</span>}
          </label>
          {error && <div style={{ color: 'var(--danger)', fontSize: 12 }}>{error}</div>}
          <button
            type="submit"
            disabled={submitting || !username.trim() || !password || mismatch}
            style={{ ...buttonStyle, background: ACCENT, borderColor: ACCENT, color: '#fff', fontWeight: 600 }}
          >
            {submitting ? '作成中...' : 'アカウントを作成'}
          </button>
        </form>
      )}
    </div>
  )
}
