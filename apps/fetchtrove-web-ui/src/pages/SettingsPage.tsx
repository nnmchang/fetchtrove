import { CloudDownload, Copy, Gauge, Globe, KeyRound, Link2, LogOut, Moon, RefreshCw, Rss, Sun, Trash2 } from 'lucide-react'
import { useEffect, useState, type FormEvent } from 'react'
import * as api from '../api'
import { clearMustChangePassword, logout, useAuthState } from '../authManager'
import DomainSettingsCard from '../components/DomainSettingsCard'
import { AccountSsoCard, SsoSettingsCard } from '../components/SsoCards'
import Modal from '../components/ui/Modal'
import { buildTime, checkForUpdate, type UpdateCheckResult } from '../pwaUpdate'
import {
  buildProxyUpdate,
  describeProxyStatus,
  describeWebshareStatus,
  formFromSettings,
  type ProxyForm,
} from '../proxySettings'
import { buttonStyle, inputStyle, pageContentStyle } from '../styles'
import { setTheme, useThemeState } from '../themeManager'
import type { ApiToken, AppSettings, BuildVersion, CreatedApiToken, DebridService, UpdateAppSettings } from '../types'

/**
 * アカウント関連の操作をまとめる画面。
 * ログアウトを画面下部のタブバー/サイドバーに直置きすると、
 * (特にスマホでは)他のナビゲーションと同格の連続したタップ対象になり
 * 誤操作しやすいため、専用のタブに切り出している。
 */
export default function SettingsPage() {
  useEffect(() => {
    document.title = '設定 - FetchTrove'
  }, [])

  const { user } = useAuthState()

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
      <div style={{ fontSize: 15, fontWeight: 600 }}>設定</div>

      {user && (
        <div
          style={{
            padding: 14,
            border: '1px solid var(--border)',
            borderRadius: 12,
            background: 'var(--surface)',
            display: 'flex',
            flexDirection: 'column',
            gap: 12,
          }}
        >
          <div>
            <div style={{ fontSize: 14, fontWeight: 600 }}>{user.username}</div>
            {user.isAdmin && <div style={{ fontSize: 12, color: 'var(--text-tertiary)', marginTop: 2 }}>管理者</div>}
          </div>
          <button
            onClick={() => {
              // `logout`はfinally節でローカル状態をリセットするが、
              // catchはしていないためAPI呼び出し失敗時はrejectする。
              // ここではローカル状態のリセットが目的なので、失敗は無視してよい。
              if (window.confirm('ログアウトしますか?')) logout().catch(() => {})
            }}
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              gap: 6,
              padding: '10px 14px',
              borderRadius: 6,
              border: '1px solid var(--border)',
              background: 'var(--surface)',
              color: 'var(--danger)',
              cursor: 'pointer',
              fontSize: 13,
              fontWeight: 600,
            }}
          >
            <LogOut size={14} />
            ログアウト
          </button>
        </div>
      )}

      <ThemeCard />

      <ChangePasswordForm forcedNotice={user?.mustChangePassword ?? false} />

      <AccountSsoCard />

      {user?.permissions.includes('api_access') && <ApiTokensCard />}

      {user?.permissions.includes('api_access') && <OpdsCard />}

      {user?.isAdmin && <SsoSettingsCard />}

      {user?.permissions.includes('admin_settings') && <DownloadSettingsCard />}

      {user?.permissions.includes('admin_settings') && <DomainSettingsCard />}

      {user?.permissions.includes('admin_settings') && <ProxySettingsCard />}

      {user?.permissions.includes('admin_settings') && <DebridSettingsCard />}

      <AppUpdateCard />
      </div>
    </div>
  )
}

function ThemeCard() {
  const { theme } = useThemeState()

  return (
    <div
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        {theme === 'dark' ? <Moon size={15} color="var(--accent-strong)" /> : <Sun size={15} color="var(--accent-strong)" />}
        <div style={{ fontSize: 14, fontWeight: 600 }}>テーマ</div>
      </div>
      <div style={{ display: 'flex', gap: 8 }}>
        <ThemeOptionButton label="ホワイト" icon={<Sun size={14} />} active={theme === 'light'} onClick={() => setTheme('light')} />
        <ThemeOptionButton label="ブラック" icon={<Moon size={14} />} active={theme === 'dark'} onClick={() => setTheme('dark')} />
      </div>
    </div>
  )
}

function ThemeOptionButton({
  label,
  icon,
  active,
  onClick,
}: {
  label: string
  icon: React.ReactNode
  active: boolean
  onClick: () => void
}) {
  return (
    <button
      onClick={onClick}
      style={{
        flex: 1,
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        gap: 6,
        padding: '10px 14px',
        borderRadius: 6,
        border: active ? '1px solid var(--accent)' : '1px solid var(--border)',
        background: active ? 'var(--accent-soft-bg)' : 'var(--surface)',
        color: active ? 'var(--accent-soft-text)' : 'var(--text)',
        cursor: 'pointer',
        fontSize: 13,
        fontWeight: active ? 600 : 400,
      }}
    >
      {icon}
      {label}
    </button>
  )
}

function ApiTokensCard() {
  const [tokens, setTokens] = useState<ApiToken[]>([])
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState<string | null>(null)
  const [createOpen, setCreateOpen] = useState(false)
  const [justCreated, setJustCreated] = useState<CreatedApiToken | null>(null)

  const reload = () => {
    api
      .listApiTokens()
      .then((rows) => {
        setTokens(rows)
        setError(null)
      })
      .catch((e) => setError((e as Error).message))
      .finally(() => setLoading(false))
  }

  useEffect(reload, [])

  const create = async (name: string) => {
    try {
      const created = await api.createApiToken(name)
      setCreateOpen(false)
      setJustCreated(created)
      reload()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  const remove = async (token: ApiToken) => {
    const label = token.name || '(名称未設定)'
    if (!window.confirm(`「${label}」を削除しますか?このトークンを使っているツールは使えなくなります。`)) return
    try {
      await api.deleteApiToken(token.id)
      reload()
    } catch (e) {
      setError((e as Error).message)
    }
  }

  return (
    <div
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between', gap: 8 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <Link2 size={15} color="var(--accent-strong)" />
          <div style={{ fontSize: 14, fontWeight: 600 }}>APIトークン</div>
        </div>
        <button onClick={() => setCreateOpen(true)} style={buttonStyle}>
          発行する
        </button>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        外部のツール/スクリプトからこのアカウントと同じ権限でAPIを操作できます。リクエストに
        <code style={{ margin: '0 2px' }}>Authorization: Bearer &lt;トークン&gt;</code>
        ヘッダーを付けてください。
      </div>

      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
      {loading && <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>読み込み中...</div>}
      {!loading && tokens.length === 0 && !error && (
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>発行済みのトークンはありません。</div>
      )}
      {tokens.map((token) => (
        <div key={token.id} style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <div style={{ flex: 1, minWidth: 0 }}>
            <div style={{ fontSize: 13, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
              {token.name || '(名称未設定)'}
            </div>
            <div style={{ fontSize: 11, color: 'var(--text-tertiary)' }}>
              発行日: {new Date(token.createdAt * 1000).toLocaleDateString()}
              {' / 最終使用: '}
              {token.lastUsedAt ? new Date(token.lastUsedAt * 1000).toLocaleString() : '未使用'}
            </div>
          </div>
          <button
            onClick={() => remove(token)}
            aria-label={`${token.name || 'トークン'}を削除`}
            title="削除"
            style={{
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              width: 30,
              height: 30,
              flexShrink: 0,
              borderRadius: 8,
              border: '1px solid var(--border)',
              background: 'var(--surface)',
              color: 'var(--danger)',
              cursor: 'pointer',
            }}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}

      {createOpen && (
        <Modal onClose={() => setCreateOpen(false)} width={420}>
          <CreateApiTokenForm onSubmit={create} onCancel={() => setCreateOpen(false)} />
        </Modal>
      )}

      {justCreated && (
        <Modal onClose={() => setJustCreated(null)} width={480}>
          <NewApiTokenNotice token={justCreated} onClose={() => setJustCreated(null)} />
        </Modal>
      )}
    </div>
  )
}

/** KOReader/Tachiyomi(Mihon)/Panels/Chunky等、既存のOPDSクライアントで
 * このライブラリを開くためのカタログURL案内。認証UIを持つBearerトークン
 * ではなく、これらのアプリの多くが対応するBasic認証(ログインと同じ
 * ユーザー名/パスワード、またはURLに`user:pass@host`を埋め込む形式)を
 * 使う前提で案内文を書いている(`auth.rs`参照)。 */
function OpdsCard() {
  const catalogUrl = `${window.location.origin}/api/opds`
  const [copied, setCopied] = useState(false)

  return (
    <div
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Rss size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>OPDSカタログ</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        KOReader / Tachiyomi(Mihon) / Panels / Chunky などOPDS対応のリーダーアプリで、下記URLをカタログとして追加してください。認証はこのアカウントと同じユーザー名/パスワードを使います(アプリによっては
        <code style={{ margin: '0 2px' }}>https://ユーザー名:パスワード@ホスト/api/opds</code>
        のようにURLへ埋め込む形式で入力します)。
      </div>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        <input
          readOnly
          value={catalogUrl}
          onFocus={(e) => e.target.select()}
          style={{ ...inputStyle, flex: 1, minWidth: 0 }}
        />
        <button
          onClick={() => {
            // クリップボードへのコピーに失敗しても(権限拒否等)致命的では
            // ないため、UI上は静かに無視する。
            navigator.clipboard
              .writeText(catalogUrl)
              .then(() => {
                setCopied(true)
                setTimeout(() => setCopied(false), 1500)
              })
              .catch(() => {})
          }}
          style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}
        >
          <Copy size={14} />
          {copied ? 'コピーしました' : 'コピー'}
        </button>
      </div>
    </div>
  )
}

/** 対象サイトへの負荷を左右する運用設定なので管理者だけに表示する。 */
function DownloadSettingsCard() {
  const [minIntervalMs, setMinIntervalMs] = useState<number | null>(null)
  const [listingPrefetch, setListingPrefetch] = useState<number | null>(null)
  const [maxListingPrefetch, setMaxListingPrefetch] = useState(64)
  const [maxRequests, setMaxRequests] = useState<number | null>(null)
  const [maxMaxRequests, setMaxMaxRequests] = useState(1024)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    api
      .getAppSettings()
      .then((s) => {
        setMinIntervalMs(s.minIntervalMs)
        setListingPrefetch(s.listingPrefetch)
        setMaxListingPrefetch(s.maxListingPrefetch)
        setMaxRequests(s.maxRequests)
        setMaxMaxRequests(s.maxMaxRequests)
      })
      .catch(() => {})
  }, [])

  const loaded = minIntervalMs !== null && listingPrefetch !== null && maxRequests !== null
  const save = async () => {
    if (minIntervalMs === null || listingPrefetch === null || maxRequests === null) return
    setSaving(true)
    setError(null)
    setSaved(false)
    try {
      await api.updateAppSettings({ minIntervalMs, listingPrefetch, maxRequests })
      setSaved(true)
      setTimeout(() => setSaved(false), 1500)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setSaving(false)
    }
  }

  return (
    <div
      data-testid="download-settings-card"
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Gauge size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>ダウンロード設定</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        同一ドメインへのダウンロードリクエストの最小間隔(ミリ秒)。対象サイトへの負荷を抑えるための値で、小さくしすぎるとアクセス制限を受ける可能性があります。次回のダウンロードから反映され、サーバーの再起動は不要です(
        <code style={{ margin: '0 2px' }}>0</code>
        で無効化)。ドメインごとに変えたい場合は、下の「ドメイン別の設定」で指定します。
      </div>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        <input
          type="number"
          min={0}
          step={100}
          aria-label="リクエスト間隔"
          value={minIntervalMs ?? ''}
          onChange={(e) => setMinIntervalMs(Math.max(0, Number(e.target.value)))}
          style={{ ...inputStyle, width: 140 }}
        />
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>ミリ秒</span>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        一覧のページを先読みする数の上限(1〜{maxListingPrefetch})。一覧を巡回する間、次のページの取得を並行して始めておきます。実際に先読みする数は、この値とそのサイトに使えるプロキシの数の小さい方です。差分のみの巡回では、打ち切った時点の先読みが無駄な取得になるため、多すぎないようにします(
        <code style={{ margin: '0 2px' }}>1</code>
        で先読みしない)。
      </div>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        <input
          type="number"
          min={1}
          max={maxListingPrefetch}
          step={1}
          aria-label="一覧の先読み数の上限"
          value={listingPrefetch ?? ''}
          onChange={(e) =>
            setListingPrefetch(Math.min(maxListingPrefetch, Math.max(1, Math.round(Number(e.target.value)) || 1)))
          }
          style={{ ...inputStyle, width: 140 }}
        />
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>ページ</span>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        全サイト合計の同時リクエスト数の上限(1〜{maxMaxRequests})。プロキシを増やすと同時に取得できる数も増えますが、受信した画像・動画はすべて同じディスクへ書き出すため、多すぎるとディスクの書き込みが追いつかず、通信が止まってタイムアウトやリトライが増えます。作品を並行にダウンロードする数もこの値までに抑えます。保存先が遅いディスク(HDD・NAS等)なら小さめにします。
      </div>
      <div style={{ display: 'flex', gap: 8, alignItems: 'center' }}>
        <input
          type="number"
          min={1}
          max={maxMaxRequests}
          step={1}
          aria-label="全体の同時リクエスト数の上限"
          value={maxRequests ?? ''}
          onChange={(e) =>
            setMaxRequests(Math.min(maxMaxRequests, Math.max(1, Math.round(Number(e.target.value)) || 1)))
          }
          style={{ ...inputStyle, width: 140 }}
        />
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>件</span>
      </div>
      <div>
        <button
          onClick={save}
          disabled={saving || !loaded}
          style={{ ...buttonStyle, opacity: saving || !loaded ? 0.6 : 1 }}
        >
          保存
        </button>
      </div>
      {saved && <div style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>保存しました。</div>}
      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
    </div>
  )
}

/**
 * すべての外部通信(HTML/JSON/画像/PDF)に使うプロキシ。通信の経路を左右する運用設定
 * なので管理者だけに表示する。保存すると、サーバーの再起動なしに次のリクエストから
 * 反映される。パスワード・APIキーはサーバーから返らないため、入力欄は常に空で、空のまま
 * 保存すると保存済みのものが維持される。
 *
 * プロキシは複数設定でき(WebShareのプロキシリストを貼り付けるか、APIキーから自動で
 * 取得する)、サーバーはリクエストごとに使い分ける。リクエスト間隔はプロキシごとに数える。
 */
function ProxySettingsCard() {
  const [settings, setSettings] = useState<AppSettings | null>(null)
  const [form, setForm] = useState<ProxyForm | null>(null)
  const [webshareKey, setWebshareKey] = useState('')
  const [saved, setSaved] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  const load = () =>
    api.getAppSettings().then((s) => {
      setSettings(s)
      setForm(formFromSettings(s.proxy))
    })

  useEffect(() => {
    load().catch(() => {})
  }, [])

  const save = async (update: UpdateAppSettings, message = '保存しました。') => {
    setSaving(true)
    setError(null)
    setSaved(null)
    try {
      await api.updateAppSettings(update)
      await load()
      setWebshareKey('')
      setSaved(message)
      setTimeout(() => setSaved(null), 2000)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setSaving(false)
    }
  }

  if (settings === null || form === null) return null

  const update = (patch: Partial<ProxyForm>) => setForm({ ...form, ...patch })
  const hasManual = settings.proxy.urls.length > 0
  const hasCustom = hasManual || settings.webshare.hasApiKey

  return (
    <div
      data-testid="proxy-card"
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Globe size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>プロキシ</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        すべての外部通信(ページの取得・画像・PDF のダウンロード)に使うプロキシ。次のリクエストから反映され、サーバーの再起動は不要です。
        <code style={{ margin: '0 2px' }}>http://</code>・<code style={{ margin: '0 2px' }}>https://</code>・
        <code style={{ margin: '0 2px' }}>socks5://</code>・<code style={{ margin: '0 2px' }}>socks5h://</code>
        (名前解決もプロキシ側に任せる場合)が使えます。複数あるとリクエストごとに使い分け、リクエスト間隔はプロキシごとに数えます。
      </div>
      <div
        data-testid="proxy-status"
        style={{ fontSize: 12, color: 'var(--text-secondary)', wordBreak: 'break-all' }}
      >
        {describeProxyStatus(settings.effectiveProxies, hasCustom)}
      </div>
      {!hasCustom && settings.envProxies.length > 0 && (
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          環境変数 <code>FETCHTROVE_PROXY</code> が指定されています。ここで設定すると、こちらが優先されます。
        </div>
      )}

      <label style={fieldLabelStyle}>
        プロキシ(1行に1つ。WebShare のリストの host:port:user:pass 形式もそのまま貼り付けられます)
        <textarea
          value={form.urls}
          onChange={(e) => update({ urls: e.target.value })}
          placeholder={'http://proxy.example:8080\n203.0.113.10:8080:user:pass'}
          rows={4}
          spellCheck={false}
          autoComplete="off"
          style={{ ...inputStyle, fontFamily: 'monospace', resize: 'vertical' }}
        />
      </label>
      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
        <label style={{ ...fieldLabelStyle, flex: '1 1 160px' }}>
          ユーザー名(任意、全プロキシ共通)
          <input
            value={form.username}
            onChange={(e) => update({ username: e.target.value })}
            autoComplete="off"
            style={inputStyle}
          />
        </label>
        <label style={{ ...fieldLabelStyle, flex: '1 1 160px' }}>
          パスワード(任意)
          <input
            type="password"
            value={form.password}
            onChange={(e) => update({ password: e.target.value, clearPassword: false })}
            placeholder={settings.proxy.hasPassword ? '保存済み(変更する場合のみ入力)' : ''}
            autoComplete="new-password"
            style={inputStyle}
          />
        </label>
      </div>
      {settings.proxy.hasPassword && (
        <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 12, color: 'var(--text-secondary)' }}>
          <input
            type="checkbox"
            checked={form.clearPassword}
            onChange={(e) => update({ clearPassword: e.target.checked, password: '' })}
          />
          保存済みのパスワードを削除する
        </label>
      )}
      <label style={fieldLabelStyle}>
        プロキシを使わないホスト(任意、カンマ区切り。例: localhost,.internal.example)
        <input
          value={form.noProxy}
          onChange={(e) => update({ noProxy: e.target.value })}
          spellCheck={false}
          autoComplete="off"
          style={inputStyle}
        />
      </label>
      <label style={{ display: 'flex', alignItems: 'flex-start', gap: 6, fontSize: 12, color: 'var(--text-secondary)' }}>
        <input
          type="checkbox"
          checked={form.perProxyConcurrency}
          onChange={(e) => update({ perProxyConcurrency: e.target.checked })}
          style={{ marginTop: 2 }}
        />
        <span>
          同時実行数の上限をプロキシごとに数える
          <span style={{ display: 'block', color: 'var(--text-tertiary)' }}>
            オフ(既定)ならホスト全体の合計で数えます。オンにするとプロキシの数だけ相手サイトへの同時接続が増えます。
          </span>
        </span>
      </label>

      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
        <button
          onClick={() => save({ proxy: buildProxyUpdate(form) })}
          disabled={saving}
          style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
        >
          保存
        </button>
        {hasManual && (
          <button
            onClick={() => save({ proxy: buildProxyUpdate({ ...form, urls: '', username: '', clearPassword: true }) })}
            disabled={saving}
            style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
          >
            プロキシを使わない
          </button>
        )}
      </div>

      <div
        data-testid="webshare-section"
        style={{ borderTop: '1px solid var(--border)', paddingTop: 10, display: 'flex', flexDirection: 'column', gap: 8 }}
      >
        <div style={{ fontSize: 13, fontWeight: 600 }}>WebShare から自動で取得</div>
        <div data-testid="webshare-status" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
          {describeWebshareStatus(settings.webshare.hasApiKey, settings.webshare.proxyCount, settings.webshare.fetchedAt)}
        </div>
        <label style={fieldLabelStyle}>
          WebShare の APIキー(ダッシュボードの「API」→「Keys」)
          <input
            type="password"
            value={webshareKey}
            onChange={(e) => setWebshareKey(e.target.value)}
            placeholder={settings.webshare.hasApiKey ? '保存済み(変更する場合のみ入力)' : ''}
            autoComplete="off"
            style={inputStyle}
          />
        </label>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <button
            onClick={() =>
              save(
                { webshare: { enabled: true, apiKey: webshareKey.trim() || undefined } },
                'WebShare からプロキシの一覧を取得しました。',
              )
            }
            disabled={saving || (!settings.webshare.hasApiKey && webshareKey.trim() === '')}
            style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
          >
            {settings.webshare.hasApiKey && webshareKey.trim() === '' ? '今すぐ取り直す' : '保存して取得'}
          </button>
          {settings.webshare.hasApiKey && (
            <button
              onClick={() => save({ webshare: { enabled: false } })}
              disabled={saving}
              style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
            >
              WebShare を使わない
            </button>
          )}
        </div>
      </div>
      {saved && <div style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>{saved}</div>}
      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
    </div>
  )
}

const DEBRID_SERVICES: { value: DebridService; label: string; keyLabel: string }[] = [
  { value: 'alldebrid', label: 'AllDebrid', keyLabel: 'APIキー(アカウント設定の「APIキー」)' },
  { value: 'realdebrid', label: 'Real-Debrid', keyLabel: 'API private token(https://real-debrid.com/apitoken)' },
]

/** 外部リンク(Mega・Rapidgator等)のダウンロードに使うデブリッドサービスの設定。 */
function DebridSettingsCard() {
  const [settings, setSettings] = useState<AppSettings | null>(null)
  const [service, setService] = useState<DebridService | ''>('')
  const [apiKey, setApiKey] = useState('')
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  const load = () =>
    api.getAppSettings().then((s) => {
      setSettings(s)
      setService(s.debrid.service ?? '')
      setApiKey('')
    })

  useEffect(() => {
    load().catch(() => {})
  }, [])

  const save = async (next: DebridService | '') => {
    setSaving(true)
    setError(null)
    setSaved(false)
    try {
      await api.updateAppSettings({ debrid: { service: next || null, apiKey: apiKey.trim() || undefined } })
      await load()
      setSaved(true)
      setTimeout(() => setSaved(false), 2000)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setSaving(false)
    }
  }

  if (settings === null) return null

  const current = DEBRID_SERVICES.find((s) => s.value === settings.debrid.service)
  const selected = DEBRID_SERVICES.find((s) => s.value === service)
  // 別のサービスに切り替えるときは、前のサービスのキーを使い回さないよう入力を求める。
  const needsKey = service !== '' && (!settings.debrid.hasApiKey || service !== settings.debrid.service)

  return (
    <div
      data-testid="debrid-card"
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <CloudDownload size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>デブリッドサービス</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        作品の本文にある Mega・Rapidgator 等のファイル共有サービスへのリンクを、このサービス経由でダウンロードします。
        タスクの「外部リンク(Mega等)もダウンロードする」を有効にするとスクレイピング時に、そうでなければライブラリの作品詳細から個別にダウンロードできます。
        ファイルは作品の隣の「作品名.files」フォルダに保存されます。
      </div>
      <div data-testid="debrid-status" style={{ fontSize: 12, color: 'var(--text-secondary)' }}>
        {current ? `${current.label} を使用中(APIキー${settings.debrid.hasApiKey ? '保存済み' : '未設定'})` : '未設定(外部リンクはダウンロードできません)'}
      </div>
      <label style={fieldLabelStyle}>
        サービス
        <select value={service} onChange={(e) => setService(e.target.value as DebridService | '')} style={inputStyle}>
          <option value="">使わない</option>
          {DEBRID_SERVICES.map((s) => (
            <option key={s.value} value={s.value}>
              {s.label}
            </option>
          ))}
        </select>
      </label>
      {selected && (
        <label style={fieldLabelStyle}>
          {selected.keyLabel}
          <input
            type="password"
            value={apiKey}
            onChange={(e) => setApiKey(e.target.value)}
            placeholder={needsKey ? '' : '保存済み(変更する場合のみ入力)'}
            autoComplete="new-password"
            spellCheck={false}
            style={inputStyle}
          />
        </label>
      )}
      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
        <button
          onClick={() => save(service)}
          disabled={saving || (needsKey && !apiKey.trim())}
          style={{ ...buttonStyle, opacity: saving || (needsKey && !apiKey.trim()) ? 0.6 : 1 }}
        >
          保存
        </button>
      </div>
      {saved && <div style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>保存しました。</div>}
      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
    </div>
  )
}

function CreateApiTokenForm({ onSubmit, onCancel }: { onSubmit: (name: string) => void; onCancel: () => void }) {
  const [name, setName] = useState('')

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Link2 size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>APIトークンを発行</div>
      </div>
      <label style={fieldLabelStyle}>
        名前(任意、用途を区別するためのメモ)
        <input
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="例: 自動化スクリプト"
          style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
          autoFocus
        />
      </label>
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button type="button" onClick={onCancel} style={buttonStyle}>
          キャンセル
        </button>
        <button
          type="button"
          onClick={() => onSubmit(name)}
          style={{ ...buttonStyle, background: 'var(--accent)', borderColor: 'var(--accent)', color: '#fff', fontWeight: 600 }}
        >
          発行
        </button>
      </div>
    </div>
  )
}

function NewApiTokenNotice({ token, onClose }: { token: CreatedApiToken; onClose: () => void }) {
  const [copied, setCopied] = useState(false)

  const copy = async () => {
    await navigator.clipboard.writeText(token.token)
    setCopied(true)
    setTimeout(() => setCopied(false), 1500)
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Link2 size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>トークンを発行しました</div>
      </div>
      <div
        style={{
          fontSize: 12,
          color: 'var(--warning-soft-text)',
          background: 'var(--warning-soft-bg)',
          borderRadius: 6,
          padding: '8px 10px',
        }}
      >
        このトークンは今だけ表示されます。安全な場所に保存してください(次回以降は再表示できません)。
      </div>
      <div style={{ display: 'flex', gap: 8 }}>
        <input
          readOnly
          value={token.token}
          onFocus={(e) => e.currentTarget.select()}
          style={{ ...inputStyle, flex: 1, minWidth: 0, boxSizing: 'border-box', fontFamily: 'monospace', fontSize: 12 }}
        />
        <button
          onClick={copy}
          style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6, flexShrink: 0 }}
        >
          <Copy size={14} />
          {copied ? 'コピーしました' : 'コピー'}
        </button>
      </div>
      <div style={{ display: 'flex', justifyContent: 'flex-end', paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button onClick={onClose} style={buttonStyle}>
          閉じる
        </button>
      </div>
    </div>
  )
}

function AppUpdateCard() {
  const [result, setResult] = useState<UpdateCheckResult | 'checking' | null>(null)
  // サーバー側(fetchtrove-web本体)のビルドバージョン。複数端末に配布
  // した際、どのビルドが動いているかをここで確認できるようにする。
  const [serverVersion, setServerVersion] = useState<BuildVersion | null>(null)
  useEffect(() => {
    api.getVersion().then(setServerVersion).catch(() => {})
  }, [])

  const check = async () => {
    setResult('checking')
    setResult(await checkForUpdate())
  }

  const message: Record<Exclude<typeof result, null>, string> = {
    checking: '確認中...',
    'up-to-date': '最新の状態です。',
    updating: '更新が見つかりました。まもなく再読み込みされます。',
    unsupported: 'このブラウザ/環境では更新確認に対応していません。',
    error: '確認に失敗しました。',
  }

  return (
    <div
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <RefreshCw size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>アプリの更新</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        ビルド日時: {new Date(buildTime).toLocaleString('ja-JP')}
        {serverVersion && (
          <>
            <br />
            サーバー: v{serverVersion.version} ({serverVersion.gitHash})
          </>
        )}
      </div>
      <div>
        <button
          onClick={check}
          disabled={result === 'checking'}
          style={{
            padding: '8px 14px',
            borderRadius: 6,
            border: '1px solid var(--border)',
            background: 'var(--surface)',
            color: 'var(--text)',
            cursor: 'pointer',
            fontSize: 13,
            fontWeight: 600,
            opacity: result === 'checking' ? 0.6 : 1,
          }}
        >
          更新を確認
        </button>
      </div>
      {result && <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{message[result]}</div>}
    </div>
  )
}

function ChangePasswordForm({ forcedNotice }: { forcedNotice: boolean }) {
  const [currentPassword, setCurrentPassword] = useState('')
  const [newPassword, setNewPassword] = useState('')
  const [confirmPassword, setConfirmPassword] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [done, setDone] = useState(false)
  const [submitting, setSubmitting] = useState(false)

  const mismatch = confirmPassword.length > 0 && newPassword !== confirmPassword

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    setError(null)
    setDone(false)
    if (!currentPassword || !newPassword) return
    if (newPassword !== confirmPassword) {
      setError('新しいパスワードが一致しません')
      return
    }
    setSubmitting(true)
    try {
      await api.changePassword(currentPassword, newPassword)
      clearMustChangePassword()
      setCurrentPassword('')
      setNewPassword('')
      setConfirmPassword('')
      setDone(true)
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setSubmitting(false)
    }
  }

  return (
    <div
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 12,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <KeyRound size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>パスワードを変更</div>
      </div>

      {forcedNotice && !done && (
        <div style={{ fontSize: 12, color: 'var(--warning-soft-text)', background: 'var(--warning-soft-bg)', borderRadius: 6, padding: '8px 10px' }}>
          管理者によってパスワードがリセットされています。続けて使用する前にパスワードを変更してください。
        </div>
      )}

      <form onSubmit={submit} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <label style={fieldLabelStyle}>
          現在のパスワード
          <input
            type="password"
            value={currentPassword}
            onChange={(e) => setCurrentPassword(e.target.value)}
            style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
            autoComplete="current-password"
          />
        </label>
        <label style={fieldLabelStyle}>
          新しいパスワード
          <input
            type="password"
            value={newPassword}
            onChange={(e) => setNewPassword(e.target.value)}
            style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
            autoComplete="new-password"
          />
        </label>
        <label style={fieldLabelStyle}>
          新しいパスワード(確認)
          <input
            type="password"
            value={confirmPassword}
            onChange={(e) => setConfirmPassword(e.target.value)}
            style={{ ...inputStyle, width: '100%', boxSizing: 'border-box' }}
            autoComplete="new-password"
          />
          {mismatch && <span style={{ fontSize: 11, color: 'var(--danger)' }}>一致しません</span>}
        </label>

        {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
        {done && <div style={{ fontSize: 12, color: 'var(--success)' }}>パスワードを変更しました。</div>}

        <button
          type="submit"
          disabled={submitting || !currentPassword || !newPassword || mismatch}
          style={{
            padding: '10px 14px',
            borderRadius: 6,
            border: 'none',
            background: 'var(--accent)',
            color: '#fff',
            cursor: 'pointer',
            fontSize: 13,
            fontWeight: 600,
            opacity: submitting || !currentPassword || !newPassword || mismatch ? 0.6 : 1,
          }}
        >
          変更する
        </button>
      </form>
    </div>
  )
}

const fieldLabelStyle = {
  display: 'flex',
  flexDirection: 'column',
  gap: 4,
  fontSize: 12,
  color: 'var(--text-secondary)',
} as const
