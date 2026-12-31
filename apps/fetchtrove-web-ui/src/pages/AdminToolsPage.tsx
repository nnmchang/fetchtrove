import { Wrench } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react'
import { deleteYtDlpCookies, getTools, installTool, putYtDlpCookies, uninstallTool, updateYtDlpSettings } from '../api'
import Badge from '../components/ui/Badge'
import ProgressBar from '../components/ui/ProgressBar'
import { buttonStyle, pageContentStyle, selectStyle } from '../styles'
import type { ToolId, ToolJob, ToolStatus, ToolsState, YtDlpSettings } from '../types'

const ACCENT = 'var(--accent)'
const ACCENT_SOFT = 'var(--accent-soft-bg)'
/** 導入中に状態を問い合わせる間隔。 */
const POLL_INTERVAL_MS = 1000

const TOOL_INFO: Record<ToolId, { name: string; description: string }> = {
  'yt-dlp': {
    name: 'yt-dlp',
    description:
      '動画配信サイトから動画を取得します。サイト側の仕様変更に合わせて頻繁に更新されるため、取得に失敗するようになったら更新してください。',
  },
  ffmpeg: {
    name: 'ffmpeg',
    description: '映像と音声が別々に配信されるサイトで、yt-dlpが両者を1つの動画に結合するのに使います。',
  },
}

export default function AdminToolsPage() {
  useEffect(() => {
    document.title = '外部ツール - FetchTrove'
  }, [])

  const [state, setState] = useState<ToolsState | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const pollTimer = useRef<number | null>(null)

  const refresh = useCallback(async () => {
    try {
      const next = await getTools()
      setState(next)
      setError(null)
      return next
    } catch (e) {
      setError((e as Error).message)
      return null
    }
  }, [])

  // 導入ジョブが実行中の間だけ、状態を定期的に問い合わせる(画面を開き直した
  // 場合も、サーバー側で実行中ならそのまま進捗を追う)。
  const pollWhileRunning = useCallback(async () => {
    if (pollTimer.current !== null) return
    const tick = async () => {
      const next = await refresh()
      if (next?.job?.running) {
        pollTimer.current = window.setTimeout(tick, POLL_INTERVAL_MS)
      } else {
        pollTimer.current = null
      }
    }
    pollTimer.current = window.setTimeout(tick, POLL_INTERVAL_MS)
  }, [refresh])

  useEffect(() => {
    getTools()
      .then((next) => {
        setState(next)
        if (next.job?.running) void pollWhileRunning()
      })
      .catch((e) => setError((e as Error).message))
    return () => {
      if (pollTimer.current !== null) window.clearTimeout(pollTimer.current)
      pollTimer.current = null
    }
  }, [refresh, pollWhileRunning])

  const runningJob = state?.job?.running ? state.job : null

  const install = async (id: ToolId) => {
    setBusy(true)
    setError(null)
    try {
      await installTool(id)
      await refresh()
      void pollWhileRunning()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  const uninstall = async (tool: ToolStatus) => {
    if (!window.confirm(`自動導入した${TOOL_INFO[tool.id].name}を削除しますか?`)) return
    setBusy(true)
    setError(null)
    try {
      await uninstallTool(tool.id)
      await refresh()
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setBusy(false)
    }
  }

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <IconBadge icon={<Wrench size={15} />} />
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>外部ツール</h1>
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          動画の取得に使うツールを、GitHubの公式配布物から導入・更新します。ダウンロードした配布物はチェックサムで検証してから配置します。
        </div>

        {error && <div style={{ color: 'var(--danger)', fontSize: 13 }}>{error}</div>}
        {!state && !error && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}

        {state?.tools.map((tool) => (
          <ToolCard
            key={tool.id}
            tool={tool}
            job={state.job?.tool === tool.id ? state.job : null}
            disabled={busy || runningJob !== null}
            onInstall={() => install(tool.id)}
            onUninstall={() => uninstall(tool)}
          />
        ))}

        {state && <YtDlpSettingsCard settings={state.settings} onChanged={() => void refresh()} />}
      </div>
    </div>
  )
}

function ToolCard({
  tool,
  job,
  disabled,
  onInstall,
  onUninstall,
}: {
  tool: ToolStatus
  job: ToolJob | null
  disabled: boolean
  onInstall: () => void
  onUninstall: () => void
}) {
  const info = TOOL_INFO[tool.id]
  return (
    <div style={cardStyle} data-testid={`tool-${tool.id}`}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
        <div style={{ fontSize: 14, fontWeight: 600 }}>{info.name}</div>
        <StatusBadge tool={tool} />
        {tool.version && <span style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{tool.version}</span>}
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{info.description}</div>

      {tool.path && (
        <div style={{ fontSize: 12, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}>
          {tool.source === 'env' ? `環境変数 ${tool.envVar} で指定: ` : '自動導入: '}
          <code>{tool.path}</code>
        </div>
      )}
      {tool.error && <div style={{ fontSize: 12, color: 'var(--danger)', overflowWrap: 'anywhere' }}>{tool.error}</div>}
      {tool.source === 'env' && (
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          環境変数で指定されているため、この画面からは導入・更新できません。
        </div>
      )}
      {tool.source !== 'env' && !tool.autoInstall && (
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          この環境向けの自動導入には対応していません。手動で導入し、環境変数 <code>{tool.envVar}</code>{' '}
          で場所を指定してください。
        </div>
      )}

      {tool.autoInstall && (
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
          <button
            onClick={onInstall}
            disabled={disabled}
            style={{
              ...buttonStyle,
              background: ACCENT,
              borderColor: ACCENT,
              color: '#fff',
              fontWeight: 600,
              opacity: disabled ? 0.6 : 1,
            }}
          >
            {tool.source === 'managed' ? '最新版に更新' : '導入する'}
          </button>
          {tool.source === 'managed' && (
            <button onClick={onUninstall} disabled={disabled} style={{ ...buttonStyle, opacity: disabled ? 0.6 : 1 }}>
              削除
            </button>
          )}
        </div>
      )}

      {job && <JobProgress job={job} />}
    </div>
  )
}

/** 画質の上限として選べる値(サーバー側の`MAX_HEIGHT_CHOICES`と同じ)。 */
const MAX_HEIGHT_OPTIONS = [2160, 1440, 1080, 720, 480, 360]

function YtDlpSettingsCard({ settings, onChanged }: { settings: YtDlpSettings; onChanged: () => void }) {
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const [saving, setSaving] = useState(false)
  const fileInput = useRef<HTMLInputElement>(null)

  const run = async (action: () => Promise<void>, done: string) => {
    setSaving(true)
    setMessage(null)
    try {
      await action()
      setMessage({ text: done, error: false })
      onChanged()
    } catch (e) {
      setMessage({ text: (e as Error).message, error: true })
    } finally {
      setSaving(false)
    }
  }

  return (
    <div style={cardStyle} data-testid="yt-dlp-settings">
      <div style={{ fontSize: 14, fontWeight: 600 }}>yt-dlpの設定</div>

      <label style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', fontSize: 13 }}>
        画質の上限
        <select
          aria-label="画質の上限"
          value={settings.maxHeight ?? ''}
          disabled={saving}
          onChange={(e) => {
            const value = e.target.value === '' ? null : Number(e.target.value)
            void run(() => updateYtDlpSettings(value), '画質の上限を保存しました')
          }}
          style={selectStyle}
        >
          <option value="">上限なし(最高画質)</option>
          {MAX_HEIGHT_OPTIONS.map((h) => (
            <option key={h} value={h}>
              {h}p まで
            </option>
          ))}
        </select>
      </label>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        上限以下の画質が配信されていない動画は、上限を超えるものを取得します。次の取得から反映されます。
      </div>

      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', fontSize: 13 }}>
        ログイン用のcookies.txt
        {settings.hasCookies ? (
          <Badge label="登録済み" color="var(--success)" />
        ) : (
          <Badge label="未登録" color="var(--text-tertiary)" />
        )}
        <input
          ref={fileInput}
          type="file"
          accept=".txt,text/plain"
          aria-label="cookies.txtを選択"
          style={{ display: 'none' }}
          onChange={(e) => {
            const file = e.target.files?.[0]
            e.target.value = ''
            if (!file) return
            void run(async () => putYtDlpCookies(await file.text()), 'cookies.txtを登録しました')
          }}
        />
        <button onClick={() => fileInput.current?.click()} disabled={saving} style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}>
          {settings.hasCookies ? '差し替える' : '登録する'}
        </button>
        {settings.hasCookies && (
          <button
            onClick={() => {
              if (!window.confirm('登録したcookies.txtを削除しますか?')) return
              void run(deleteYtDlpCookies, 'cookies.txtを削除しました')
            }}
            disabled={saving}
            style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
          >
            削除
          </button>
        )}
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        ログインが必要な動画(一部のR-18作品や非公開の動画)を取得するために使います。対象サイトにログインしたブラウザから、拡張機能(「Get
        cookies.txt LOCALLY」等)でNetscape形式のcookies.txtを書き出して登録してください。内容はログイン情報そのものなので、この画面には表示されず、サーバー上では管理者だけが読める権限で保存されます。
      </div>

      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
      )}
    </div>
  )
}

function StatusBadge({ tool }: { tool: ToolStatus }) {
  if (tool.installed) return <Badge label="導入済み" color="var(--success)" />
  if (tool.path) return <Badge label="起動できません" color="var(--danger)" />
  return <Badge label="未導入" color="var(--text-tertiary)" />
}

function formatMegabytes(bytes: number): string {
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`
}

function JobProgress({ job }: { job: ToolJob }) {
  const downloading = job.running && job.doneBytes > 0
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }} aria-live="polite">
      <div style={{ fontSize: 12, color: job.error ? 'var(--danger)' : 'var(--text-secondary)' }}>
        {job.error ? `失敗しました: ${job.error}` : job.message}
      </div>
      {job.running &&
        (downloading && job.totalBytes ? (
          <>
            <ProgressBar current={job.doneBytes} total={job.totalBytes} label="ダウンロードの進捗" />
            <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {formatMegabytes(job.doneBytes)} / {formatMegabytes(job.totalBytes)}
            </div>
          </>
        ) : (
          <ProgressBar current={0} total={0} label="導入の進捗" indeterminate />
        ))}
    </div>
  )
}

function IconBadge({ icon }: { icon: React.ReactNode }) {
  return (
    <span
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: 26,
        height: 26,
        borderRadius: 7,
        background: ACCENT_SOFT,
        color: 'var(--accent-strong)',
        flexShrink: 0,
      }}
    >
      {icon}
    </span>
  )
}

const cardStyle: CSSProperties = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
}
