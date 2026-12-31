import { FolderOpen, Link2, Zap } from 'lucide-react'
import { useState, type FormEvent } from 'react'
import Badge from '../../components/ui/Badge'
import { computeSpeedBps, runOnce, useTaskManagerState } from '../../taskManager'
import { formatSpeed, isQueued } from '../../taskUtils'
import { buttonStyle } from '../../styles'
import { IconBadge, InfoLine } from './common'
import TaskProgressBars from './TaskProgressBars'
import { ACCENT_SOFT, fieldInputStyle, fieldLabelStyle, primaryButtonStyle } from './style'

/**
 * URLを保存せずに1回だけ実行する(旧スクレイプ画面の代替)。フォームで
 * URL/出力先を入力して実行すると、同じモーダル内でTaskDetailと同様の
 * 進捗表示に切り替わる。実行自体は`runOnce`の戻り値(id)で
 * `useTaskManagerState().running`から追跡するので、このモーダルを閉じても
 * (保存済みタスクの実行と同様に)裏側の実行そのものは止まらない。
 */
export default function RunOnceModal({ onClose }: { onClose: () => void }) {
  const { running } = useTaskManagerState()
  const [runId, setRunId] = useState<string | null>(null)
  const [url, setUrl] = useState('')
  const [outputDir, setOutputDir] = useState('output')
  const [force, setForce] = useState(false)
  const [downloadExternalLinks, setDownloadExternalLinks] = useState(false)

  const runningState = runId ? (running.get(runId) ?? null) : null

  const start = (e: FormEvent) => {
    e.preventDefault()
    if (!url.trim() || !outputDir.trim()) return
    setRunId(runOnce(url.trim(), outputDir.trim(), force, downloadExternalLinks))
  }

  if (!runningState) {
    return (
      <form onSubmit={start} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <IconBadge icon={<Zap size={15} />} />
          <div style={{ fontSize: 14, fontWeight: 600 }}>URLを直接実行</div>
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          保存せずに今すぐ実行する(「タスク」として一覧には残らない)。
        </div>
        <label style={fieldLabelStyle}>
          URL
          <input value={url} onChange={(e) => setUrl(e.target.value)} style={fieldInputStyle} autoFocus />
        </label>
        <label style={fieldLabelStyle}>
          出力先フォルダ
          <input value={outputDir} onChange={(e) => setOutputDir(e.target.value)} style={fieldInputStyle} />
        </label>
        <label style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13 }}>
          <input type="checkbox" checked={force} onChange={(e) => setForce(e.target.checked)} />
          既存でも上書き
        </label>
        <label
          style={{ display: 'flex', alignItems: 'center', gap: 6, fontSize: 13 }}
          title="保存した作品の本文にMega・Rapidgator等へのリンクがあれば、デブリッドサービス経由でダウンロードします"
        >
          <input type="checkbox" checked={downloadExternalLinks} onChange={(e) => setDownloadExternalLinks(e.target.checked)} />
          外部リンク(Mega等)もダウンロードする
        </label>
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
          <button type="button" onClick={onClose} style={buttonStyle}>
            キャンセル
          </button>
          <button type="submit" disabled={!url.trim() || !outputDir.trim()} style={{ ...buttonStyle, ...primaryButtonStyle }}>
            実行
          </button>
        </div>
      </form>
    )
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 8 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span style={{ fontWeight: 600, fontSize: 15 }}>URLを直接実行</span>
          {runningState.active &&
            (isQueued(runningState) ? (
              <Badge label="待機中" color="var(--text-tertiary)" />
            ) : (
              <Badge label="実行中" color="var(--info)" />
            ))}
        </div>
        <button
          onClick={onClose}
          aria-label="閉じる"
          style={{ border: 'none', background: 'transparent', cursor: 'pointer', fontSize: 18, lineHeight: 1, color: 'var(--text-tertiary)', padding: 0 }}
        >
          ×
        </button>
      </div>

      <InfoLine icon={<Link2 size={12} />} title={url}>
        {url}
      </InfoLine>
      <InfoLine icon={<FolderOpen size={12} />}>{outputDir}</InfoLine>

      <div style={{ borderRadius: 8, background: ACCENT_SOFT, padding: '10px 12px', fontSize: 12, color: 'var(--accent-soft-text)' }}>
        <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'baseline', gap: 8 }}>
          <span>{runningState.status}</span>
          {computeSpeedBps(runningState) != null && (
            <span style={{ fontSize: 11, whiteSpace: 'nowrap' }}>{formatSpeed(computeSpeedBps(runningState)!)}</span>
          )}
        </div>
        {runningState.active && <TaskProgressBars running={runningState} />}
        {runningState.log.length > 0 && (
          <div style={{ maxHeight: 220, overflow: 'auto', fontFamily: 'monospace', fontSize: 11, color: 'var(--text-secondary)', marginTop: 8 }}>
            {runningState.log.map((line, i) => (
              <div key={i}>{line}</div>
            ))}
          </div>
        )}
      </div>

      <div style={{ display: 'flex', justifyContent: 'flex-end', paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button onClick={onClose} style={buttonStyle}>
          閉じる
        </button>
      </div>
    </div>
  )
}
