import { memo } from 'react'
import { CheckCircle2, Database, FolderOpen, Link2, Pencil, Play, Square, Trash2, XCircle } from 'lucide-react'
import Badge from '../../components/ui/Badge'
import ProgressBar from '../../components/ui/ProgressBar'
import { computeSpeedBps, updateTask, type RunningTaskState } from '../../taskManager'
import { formatSpeed, hasFailures, isBusy, isQueued } from '../../taskUtils'
import type { ScrapeTask } from '../../types'
import { IconActionButton, InfoLine, ToggleSwitch } from './common'
import { ACCENT } from './style'
import { Td } from './TableCells'

/**
 * タスク一覧の1行。実行中のタスクの進捗は数百ミリ秒ごとに届くため、変わった
 * タスクの行だけを描き直せるよう memo 化している(進捗の`running`は変わった
 * タスクの分だけ新しいオブジェクトになる)。コールバックは行ごとに作り直さず
 * 済むよう、タスクIDを引数で受け取る形にしている(呼び出し側は安定した関数を渡す)。
 */
const TaskRow = memo(function TaskRow({
  task,
  runningState,
  selected,
  onToggleSelected,
  onOpenDetail,
  onRun,
  onCancel,
  onEdit,
  onDelete,
}: {
  task: ScrapeTask
  runningState: RunningTaskState | null
  selected: boolean
  onToggleSelected: (id: string) => void
  onOpenDetail: (id: string) => void
  onRun: (id: string) => void
  onCancel: (id: string) => void
  onEdit: (task: ScrapeTask) => void
  onDelete: (id: string) => void
}) {
  const busy = isBusy(task, runningState)
  const queued = isQueued(runningState)
  const failed = hasFailures(task.lastFailed)
  const itemProgress = busy ? runningState?.itemProgress ?? null : null

  return (
    <tr
      role="button"
      tabIndex={0}
      onClick={() => onOpenDetail(task.id)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onOpenDetail(task.id)
        }
      }}
      style={{ borderBottom: '1px solid var(--border)', cursor: 'pointer' }}
    >
      <Td onClick={(e) => e.stopPropagation()}>
        <input type="checkbox" checked={selected} onChange={() => onToggleSelected(task.id)} aria-label={`${task.name}を選択`} />
      </Td>
      <Td>
        <div style={{ display: 'flex', flexDirection: 'column', gap: 2, minWidth: 160 }}>
          <div style={{ display: 'flex', alignItems: 'center', gap: 6, flexWrap: 'wrap' }}>
            <span style={{ fontWeight: 600 }}>{task.name}</span>
            {task.enabled && task.autoRun && <Badge label={`自動 ${task.intervalMinutes}分間隔`} color={ACCENT} />}
            {task.force && <Badge label="上書きあり" color="var(--warning)" />}
          </div>
          <InfoLine icon={<Link2 size={11} />} title={task.url}>
            {task.url}
          </InfoLine>
          <InfoLine icon={<FolderOpen size={11} />}>{task.outputDir}</InfoLine>
        </div>
      </Td>
      <Td>
        {busy ? (
          queued ? (
            <Badge label="待機中" color="var(--text-tertiary)" />
          ) : (
            <Badge label="実行中" color="var(--info)" />
          )
        ) : failed ? (
          <Badge label="失敗" color="var(--danger)" />
        ) : task.lastRunAt ? (
          <Badge label="完了" color="var(--success)" />
        ) : (
          <Badge label="未実行" color="var(--text-faint)" />
        )}
      </Td>
      <Td style={{ minWidth: 140 }}>
        {itemProgress && itemProgress.total > 0 ? (
          <div>
            <div style={{ display: 'flex', justifyContent: 'space-between', fontSize: 11, color: 'var(--text-tertiary)', marginBottom: 3 }}>
              <span>{runningState?.status}</span>
              <span>
                {itemProgress.current} / {itemProgress.total} 件
                {runningState && computeSpeedBps(runningState) != null && (
                  <> ({formatSpeed(computeSpeedBps(runningState)!)})</>
                )}
              </span>
            </div>
            <ProgressBar current={itemProgress.current} total={itemProgress.total} color={ACCENT} />
          </div>
        ) : busy ? (
          <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{runningState?.status}</span>
        ) : task.lastRunAt ? (
          <InfoLine icon={failed ? <XCircle size={11} color="var(--danger)" /> : <CheckCircle2 size={11} color="var(--success)" />}>
            {new Date(task.lastRunAt * 1000).toLocaleString()}
          </InfoLine>
        ) : (
          <span style={{ color: 'var(--text-faint)', fontSize: 12 }}>-</span>
        )}
      </Td>
      <Td>
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{task.outputDir}</span>
      </Td>
      <Td onClick={(e) => e.stopPropagation()}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 6 }}>
          <ToggleSwitch
            checked={task.enabled}
            label={`${task.name}を有効にする`}
            title="無効にすると、自動実行と一括実行の対象から外れます(個別の実行はできます)"
            onChange={(enabled) => void updateTask(task.id, { enabled })}
          />
          <span style={{ fontSize: 12, color: 'var(--text-tertiary)', whiteSpace: 'nowrap' }}>{task.enabled ? '有効' : '無効'}</span>
        </div>
      </Td>
      <Td onClick={(e) => e.stopPropagation()}>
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
            cursor: 'pointer',
          }}
        >
          <Database size={11} />
          {task.usePageCache ? '有効' : '無効'}
        </button>
      </Td>
      <Td>
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)', whiteSpace: 'nowrap' }}>
          {task.createdAt ? new Date(task.createdAt * 1000).toLocaleDateString() : '-'}
        </span>
      </Td>
      <Td onClick={(e) => e.stopPropagation()} style={{ textAlign: 'right', paddingRight: 14 }}>
        <div style={{ display: 'flex', gap: 6, justifyContent: 'flex-end' }}>
          {busy ? (
            <IconActionButton icon={<Square size={14} />} label="停止" onClick={() => onCancel(task.id)} danger />
          ) : (
            <IconActionButton icon={<Play size={14} />} label="今すぐ実行" onClick={() => onRun(task.id)} />
          )}
          <IconActionButton icon={<Pencil size={14} />} label="編集" onClick={() => onEdit(task)} />
          <IconActionButton icon={<Trash2 size={14} />} label="削除" onClick={() => onDelete(task.id)} danger disabled={busy} />
        </div>
      </Td>
    </tr>
  )
})

export default TaskRow
