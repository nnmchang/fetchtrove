import { Ban, CheckCircle2, Clock, Database, ExternalLink, FolderOpen, Link2, Pencil, Play, RotateCw, Square, Trash2, XCircle } from 'lucide-react'
import { useEffect, useRef } from 'react'
import Badge from '../../components/ui/Badge'
import { buttonStyle } from '../../styles'
import { computeSpeedBps, updateTask, type RunningTaskState } from '../../taskManager'
import { formatSpeed, hasFailures, isBusy, isQueued } from '../../taskUtils'
import type { FailedTaskItem, ScrapeTask, UnavailableTaskItem } from '../../types'
import { IconActionButton, InfoLine, ToggleSwitch } from './common'
import { ACCENT, ACCENT_SOFT, primaryButtonStyle } from './style'
import TaskProgressBars from './TaskProgressBars'

export default function TaskDetail({
  task,
  runningState,
  excludedUrls,
  onClose,
  onRun,
  onCancel,
  onEdit,
  onDelete,
  onExclude,
  onRetryItem,
}: {
  task: ScrapeTask
  runningState: RunningTaskState | null
  /** 除外済みURLの集合。失敗項目一覧で「除外済み」表示の判定に使う。 */
  excludedUrls: Set<string>
  onClose: () => void
  onRun: () => void
  onCancel: () => void
  onEdit: () => void
  onDelete: () => void
  onExclude: (item: FailedTaskItem) => void
  /** 失敗項目1件だけを再実行する。 */
  onRetryItem: (item: FailedTaskItem) => void
}) {
  const busy = isBusy(task, runningState)
  const queued = isQueued(runningState)
  const failed = hasFailures(task.lastFailed)
  const logRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = logRef.current
    if (el) el.scrollTop = el.scrollHeight
  }, [runningState?.log])

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'flex-start', gap: 8 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span style={{ fontWeight: 600, fontSize: 15 }}>{task.name}</span>
          {task.enabled && task.autoRun && <Badge label={`自動 ${task.intervalMinutes}分間隔`} color={ACCENT} />}
          {task.force && <Badge label="上書きあり" color="var(--warning)" />}
          {task.downloadExternalLinks && <Badge label="外部リンクもDL" color="var(--info)" />}
          <button
            onClick={() => void updateTask(task.id, { usePageCache: !task.usePageCache })}
            title="クリックで一覧ページキャッシュの有効/無効を切り替えます"
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: 4,
              fontSize: 11,
              color: task.usePageCache ? '#fff' : 'var(--text-tertiary)',
              background: task.usePageCache ? 'var(--info)' : 'transparent',
              border: task.usePageCache ? 'none' : '1px solid var(--border)',
              padding: '2px 8px',
              borderRadius: 10,
              whiteSpace: 'nowrap',
              flexShrink: 0,
              cursor: 'pointer',
            }}
          >
            <Database size={11} />
            一覧キャッシュ{task.usePageCache ? '有効' : '無効'}
          </button>
          {busy && (queued ? <Badge label="待機中" color="var(--text-tertiary)" /> : <Badge label="実行中" color="var(--info)" />)}
        </div>
        <button
          onClick={onClose}
          aria-label="閉じる"
          style={{ border: 'none', background: 'transparent', cursor: 'pointer', fontSize: 18, lineHeight: 1, color: 'var(--text-tertiary)', padding: 0 }}
        >
          ×
        </button>
      </div>

      <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--text-secondary)' }}>
        <ToggleSwitch
          checked={task.enabled}
          label={`${task.name}を有効にする`}
          title="無効にすると、自動実行と一括実行の対象から外れます(個別の実行はできます)"
          onChange={(enabled) => void updateTask(task.id, { enabled })}
        />
        {task.enabled ? '有効' : '無効(自動実行・一括実行の対象外)'}
      </div>

      <InfoLine icon={<Link2 size={12} />} title={task.url}>
        {task.url}
      </InfoLine>
      <InfoLine icon={<FolderOpen size={12} />}>{task.outputDir}</InfoLine>
      {task.lastRunAt && !busy && (
        <InfoLine icon={failed ? <XCircle size={12} color="var(--danger)" /> : <CheckCircle2 size={12} color="var(--success)" />}>
          {new Date(task.lastRunAt * 1000).toLocaleString()} — {task.lastResult}
        </InfoLine>
      )}

      {task.lastFailedItems.length > 0 && (
        <div
          style={{
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
            maxHeight: 220,
            overflow: 'auto',
            border: '1px solid var(--border)',
            borderRadius: 8,
            padding: 8,
          }}
        >
          {task.lastFailedItems.map((item, i) => {
            const excluded = excludedUrls.has(item.url)
            return (
              <div
                key={`${item.url}-${i}`}
                style={{
                  display: 'flex',
                  alignItems: 'center',
                  gap: 8,
                  fontSize: 12,
                  paddingBottom: 6,
                  borderBottom: i < task.lastFailedItems.length - 1 ? '1px solid var(--border)' : 'none',
                }}
              >
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
                    <span style={{ fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {item.title}
                    </span>
                    {item.notFound && <Badge label="404" color="var(--danger)" />}
                  </div>
                  <div
                    style={{ color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                    title={item.error}
                  >
                    {item.error}
                  </div>
                </div>
                <a
                  href={item.url}
                  target="_blank"
                  rel="noopener noreferrer"
                  title="対象サイトを別タブで開く"
                  aria-label="対象サイトを別タブで開く"
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    justifyContent: 'center',
                    width: 28,
                    height: 28,
                    flexShrink: 0,
                    borderRadius: 8,
                    border: '1px solid var(--border)',
                    background: 'var(--surface)',
                    color: 'var(--text-secondary)',
                  }}
                >
                  <ExternalLink size={13} />
                </a>
                <button
                  onClick={() => onRetryItem(item)}
                  disabled={busy}
                  title={busy ? '実行中は再実行できません' : 'この項目だけ再実行する'}
                  style={{
                    ...buttonStyle,
                    flexShrink: 0,
                    display: 'flex',
                    alignItems: 'center',
                    gap: 4,
                    fontSize: 11,
                    padding: '4px 8px',
                    opacity: busy ? 0.5 : 1,
                    cursor: busy ? 'not-allowed' : 'pointer',
                  }}
                >
                  <RotateCw size={12} />
                  再実行
                </button>
                {excluded ? (
                  <span style={{ fontSize: 11, color: 'var(--text-tertiary)', flexShrink: 0 }}>除外済み</span>
                ) : (
                  <button
                    onClick={() => onExclude(item)}
                    style={{ ...buttonStyle, flexShrink: 0, display: 'flex', alignItems: 'center', gap: 4, fontSize: 11, padding: '4px 8px' }}
                  >
                    <Ban size={12} />
                    除外する
                  </button>
                )}
              </div>
            )
          })}
        </div>
      )}

      {!busy && task.lastUnavailableItems.length > 0 && <UnavailableItems items={task.lastUnavailableItems} />}

      {runningState && (
        <div
          style={{
            borderRadius: 8,
            background: ACCENT_SOFT,
            padding: '10px 12px',
            fontSize: 12,
            color: 'var(--accent-soft-text)',
          }}
        >
          <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'baseline', gap: 8 }}>
            <span>{runningState.status}</span>
            {computeSpeedBps(runningState) != null && (
              <span style={{ fontSize: 11, whiteSpace: 'nowrap' }}>{formatSpeed(computeSpeedBps(runningState)!)}</span>
            )}
          </div>
          {runningState.active && <TaskProgressBars running={runningState} />}
          {runningState.log.length > 0 && (
            <div ref={logRef} style={{ maxHeight: 220, overflow: 'auto', fontFamily: 'monospace', fontSize: 11, color: 'var(--text-secondary)', marginTop: 8 }}>
              {runningState.log.map((line, i) => (
                <div key={i}>{line}</div>
              ))}
            </div>
          )}
        </div>
      )}

      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <IconActionButton icon={<Trash2 size={14} />} label="削除" onClick={onDelete} danger disabled={busy} />
        <IconActionButton icon={<Pencil size={14} />} label="編集" onClick={onEdit} />
        {busy ? (
          <button onClick={onCancel} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6, color: 'var(--danger)' }}>
            <Square size={14} />
            停止
          </button>
        ) : (
          <button onClick={onRun} style={{ ...buttonStyle, ...primaryButtonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
            <Play size={14} />
            今すぐ実行
          </button>
        )}
      </div>
    </div>
  )
}

/** 直近実行で「取得待ち」だった項目。失敗とは違い、除外や再実行の操作は出さない
 * (取得元に本体が揃えば、次の実行で自動的に取得される)。 */
function UnavailableItems({ items }: { items: UnavailableTaskItem[] }) {
  return (
    <details style={{ border: '1px solid var(--border)', borderRadius: 8, padding: '6px 8px', fontSize: 12 }}>
      <summary style={{ cursor: 'pointer', color: 'var(--text-secondary)' }}>
        <span style={{ whiteSpace: 'nowrap' }}>
          <Clock size={12} style={{ verticalAlign: '-2px', marginRight: 4 }} />
          取得待ち {items.length}件
        </span>
        <span style={{ color: 'var(--text-tertiary)' }}>
          {' '}
          — 取得元にまだ本体が無いため、次の実行で改めて取得します(失敗には数えません)
        </span>
      </summary>
      <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 220, overflow: 'auto', marginTop: 6 }}>
        {items.map((item, i) => (
          <div
            key={`${item.url}-${i}`}
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: 8,
              paddingBottom: 6,
              borderBottom: i < items.length - 1 ? '1px solid var(--border)' : 'none',
            }}
          >
            <div style={{ flex: 1, minWidth: 0 }}>
              <div style={{ fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{item.title}</div>
              <div
                style={{ color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                title={item.reason}
              >
                {item.reason}
              </div>
            </div>
            <a
              href={item.url}
              target="_blank"
              rel="noopener noreferrer"
              title="対象サイトを別タブで開く"
              aria-label="対象サイトを別タブで開く"
              style={{
                display: 'flex',
                alignItems: 'center',
                justifyContent: 'center',
                width: 28,
                height: 28,
                flexShrink: 0,
                borderRadius: 8,
                border: '1px solid var(--border)',
                background: 'var(--surface)',
                color: 'var(--text-secondary)',
              }}
            >
              <ExternalLink size={13} />
            </a>
          </div>
        ))}
      </div>
    </details>
  )
}
