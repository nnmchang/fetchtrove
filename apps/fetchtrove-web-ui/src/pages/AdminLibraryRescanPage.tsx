import { RefreshCw } from 'lucide-react'
import { useEffect, useState, type CSSProperties } from 'react'
import { listLibraryRoots } from '../api'
import { resumeRescanIfRunning, startRescan, useLibraryRescanState } from '../libraryRescanManager'
import ProgressBar from '../components/ui/ProgressBar'
import { buttonStyle, inputStyle, pageContentStyle, selectStyle } from '../styles'

const ACCENT = 'var(--accent)'
const ACCENT_SOFT = 'var(--accent-soft-bg)'

export default function AdminLibraryRescanPage() {
  useEffect(() => {
    document.title = '一覧の更新 - FetchTrove'
  }, [])

  const [roots, setRoots] = useState<string[]>([])
  const [dir, setDir] = useState('')
  const [loadError, setLoadError] = useState<string | null>(null)
  const { byDir } = useLibraryRescanState()
  const rescanState = dir ? byDir.get(dir) : undefined

  // 更新中に画面を開いた/フォルダを切り替えた場合、サーバー側の進捗を復元する。
  useEffect(() => {
    if (dir) resumeRescanIfRunning(dir)
  }, [dir])

  useEffect(() => {
    listLibraryRoots()
      .then((rows) => {
        setRoots(rows)
        if (rows.length > 0) setDir((current) => current || rows[0])
      })
      .catch((e) => setLoadError((e as Error).message))
  }, [])

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <IconBadge icon={<RefreshCw size={15} />} />
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>一覧のDB更新</h1>
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          フォルダ内のファイルを実際に走査し、外部での追加/削除/上書きを索引DBへ反映します。件数が多いフォルダでは時間がかかることがあります。
        </div>

        {loadError && <div style={{ color: 'var(--danger)', padding: 8 }}>{loadError}</div>}

        <div style={cardStyle}>
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            {roots.length > 0 && (
              <select
                aria-label="許可フォルダから選択"
                value={roots.includes(dir) ? dir : ''}
                onChange={(e) => {
                  if (e.target.value) setDir(e.target.value)
                }}
                style={{ ...selectStyle, flexShrink: 1, minWidth: 0, maxWidth: 220 }}
              >
                <option value="">選択...</option>
                {roots.map((root) => (
                  <option key={root} value={root}>
                    {root}
                  </option>
                ))}
              </select>
            )}
            <input
              value={dir}
              onChange={(e) => setDir(e.target.value)}
              placeholder="更新するフォルダの絶対パス"
              style={{ ...inputStyle, flex: 1, minWidth: 160 }}
            />
            <button
              onClick={() => startRescan(dir)}
              disabled={!dir || rescanState?.active}
              style={{
                ...buttonStyle,
                background: ACCENT,
                borderColor: ACCENT,
                color: '#fff',
                fontWeight: 600,
                flexShrink: 0,
                whiteSpace: 'nowrap',
                opacity: !dir || rescanState?.active ? 0.6 : 1,
              }}
            >
              {rescanState?.active ? '更新中...' : '更新を開始'}
            </button>
          </div>

          {rescanState && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
              <div style={{ fontSize: 12, color: rescanState.error ? 'var(--danger)' : 'var(--text-secondary)' }}>
                {rescanState.error ? `失敗しました: ${rescanState.error}` : rescanState.status}
              </div>
              {rescanState.active && rescanState.total === 0 && (
                <ProgressBar current={0} total={0} label="一覧のDB更新の進捗" indeterminate />
              )}
              {rescanState.total > 0 && (
                <>
                  <ProgressBar current={rescanState.current} total={rescanState.total} label="一覧のDB更新の進捗" />
                  <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
                    {rescanState.current} / {rescanState.total} 件
                  </div>
                </>
              )}
            </div>
          )}
        </div>
      </div>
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
  gap: 12,
}
