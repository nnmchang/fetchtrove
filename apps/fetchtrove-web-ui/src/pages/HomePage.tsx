import { AlertTriangle, CheckCircle2, Compass, ListChecks, PlayCircle, RefreshCw, Sparkles, XCircle } from 'lucide-react'
import { useEffect, useMemo, type ReactNode } from 'react'
import { useNavigate } from 'react-router-dom'
import { useAuthState } from '../authManager'
import Thumbnail from '../components/ui/Thumbnail'
import { scanIfNeeded, useLibraryState } from '../libraryManager'
import { pageContentStyle } from '../styles'
import { loadTasks, useTaskManagerState } from '../taskManager'
import { hasFailures } from '../taskUtils'
import type { WorkEntry } from '../types'

const RECENT_WORKS_COUNT = 6
const RECENT_TASKS_COUNT = 4

export default function HomePage() {
  const navigate = useNavigate()
  const { user } = useAuthState()
  const lib = useLibraryState()
  const { tasks, running } = useTaskManagerState()

  useEffect(() => {
    document.title = 'ホーム - FetchTrove'
  }, [])

  // 開いている間に取り直しが必要になったら(`invalidateEntries`)、その場で取り直す。
  useEffect(() => {
    scanIfNeeded()
  }, [lib.scanned])
  useEffect(() => {
    loadTasks()
  }, [])

  const recentWorks = useMemo(
    () => [...lib.entries].sort((a, b) => b.addedAt - a.addedAt).slice(0, RECENT_WORKS_COUNT),
    [lib.entries],
  )

  const activeTaskCount = [...running.values()].filter((r) => r.active).length
  const autoRunCount = useMemo(() => tasks.filter((t) => t.enabled && t.autoRun).length, [tasks])
  const failedCount = useMemo(() => tasks.filter((t) => hasFailures(t.lastFailed)).length, [tasks])
  const recentTasks = useMemo(
    () =>
      tasks
        .filter((t) => t.lastRunAt !== null)
        .sort((a, b) => (b.lastRunAt ?? 0) - (a.lastRunAt ?? 0))
        .slice(0, RECENT_TASKS_COUNT),
    [tasks],
  )

  const openWork = (path: string) => navigate(`/viewer?path=${encodeURIComponent(path)}`)

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ fontSize: 15, fontWeight: 600 }}>ホーム</div>

        <WelcomeCard username={user?.username} />

      <Card icon={<Compass size={15} />} title="ライブラリ">
        {lib.loading && lib.entries.length === 0 ? (
          <div style={{ color: 'var(--text-tertiary)', fontSize: 13 }}>読み込み中...</div>
        ) : lib.entries.length === 0 ? (
          <div style={{ color: 'var(--text-tertiary)', fontSize: 13 }}>
            作品が見つかりませんでした。「作品一覧」でフォルダを確認してください。
          </div>
        ) : (
          <>
            <div style={{ fontSize: 13, color: 'var(--text-secondary)' }}>全{lib.entries.length}件</div>
            <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>最近追加された作品</div>
            <div style={{ display: 'flex', gap: 10, overflowX: 'auto', paddingBottom: 4 }}>
              {recentWorks.map((entry) => (
                <RecentWorkThumb key={entry.path} entry={entry} onOpen={() => openWork(entry.path)} />
              ))}
            </div>
          </>
        )}
        <LinkButton onClick={() => navigate('/library')}>作品一覧を開く</LinkButton>
      </Card>

      <Card icon={<ListChecks size={15} />} title="タスク">
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          <StatTile icon={<PlayCircle size={14} />} tone="accent" label="実行中" value={activeTaskCount} />
          <StatTile icon={<RefreshCw size={14} />} tone="info" label="自動実行" value={autoRunCount} />
          <StatTile icon={<ListChecks size={14} />} tone="neutral" label="保存済み" value={tasks.length} />
          <StatTile icon={<AlertTriangle size={14} />} tone="danger" label="失敗あり" value={failedCount} />
        </div>
        {recentTasks.length === 0 ? (
          <div style={{ color: 'var(--text-tertiary)', fontSize: 13 }}>
            まだ実行履歴がありません。「タスク」からURLを保存/実行してください。
          </div>
        ) : (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
            {recentTasks.map((task) => {
              const isRunning = running.get(task.id)?.active ?? false
              const failed = !isRunning && hasFailures(task.lastFailed)
              return (
                <div
                  key={task.id}
                  role="button"
                  tabIndex={0}
                  onClick={() => navigate('/tasks')}
                  style={{
                    display: 'flex',
                    alignItems: 'center',
                    gap: 10,
                    padding: '8px 10px',
                    borderRadius: 8,
                    border: '1px solid var(--border)',
                    cursor: 'pointer',
                    minWidth: 0,
                  }}
                >
                  {isRunning ? (
                    <PlayCircle size={15} color="var(--accent-strong)" style={{ flexShrink: 0 }} />
                  ) : failed ? (
                    <XCircle size={15} color="var(--danger)" style={{ flexShrink: 0 }} />
                  ) : (
                    <CheckCircle2 size={15} color="var(--success)" style={{ flexShrink: 0 }} />
                  )}
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ fontSize: 13, fontWeight: 600, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {task.name}
                    </div>
                    <div
                      style={{
                        fontSize: 11,
                        color: 'var(--text-tertiary)',
                        overflow: 'hidden',
                        textOverflow: 'ellipsis',
                        whiteSpace: 'nowrap',
                      }}
                    >
                      {task.url}
                    </div>
                  </div>
                  <Badge tone={isRunning ? 'accent' : failed ? 'danger' : 'success'}>
                    {isRunning ? '実行中' : failed ? '失敗' : '完了'}
                  </Badge>
                  <span style={{ fontSize: 11, color: 'var(--text-tertiary)', flexShrink: 0 }}>
                    {task.lastRunAt && new Date(task.lastRunAt * 1000).toLocaleDateString()}
                  </span>
                </div>
              )
            })}
          </div>
        )}
        <LinkButton onClick={() => navigate('/tasks')}>タスクを開く</LinkButton>
      </Card>
      </div>
    </div>
  )
}

function WelcomeCard({ username }: { username?: string }) {
  return (
    <Card icon={<Sparkles size={15} />} title={username ? `ようこそ、${username}さん` : 'ようこそ'}>
      <div style={{ fontSize: 13, color: 'var(--text-secondary)', lineHeight: 1.7 }}>
        FetchTroveは漫画やイラストなどの画像作品のダウンロード・閲覧・管理を行うツールです。
        <br />
        「タスク」でURLを保存・実行してダウンロードし、「作品一覧」でダウンロード済みの作品を閲覧できます。
      </div>
    </Card>
  )
}

function RecentWorkThumb({ entry, onOpen }: { entry: WorkEntry; onOpen: () => void }) {
  return (
    <div
      role="button"
      tabIndex={0}
      onClick={onOpen}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onOpen()
        }
      }}
      style={{ display: 'flex', flexDirection: 'column', gap: 4, width: 90, flexShrink: 0, cursor: 'pointer' }}
    >
      <div
        style={{
          width: 90,
          height: 115,
          borderRadius: 8,
          overflow: 'hidden',
          background: 'var(--surface-alt)',
          border: '1px solid var(--border)',
        }}
      >
        <Thumbnail thumbnailUrl={entry.thumbnailUrl} onOpen={onOpen} />
      </div>
      <div
        style={{
          fontSize: 11,
          color: 'var(--text-secondary)',
          overflow: 'hidden',
          textOverflow: 'ellipsis',
          whiteSpace: 'nowrap',
        }}
        title={entry.title}
      >
        {entry.title}
      </div>
    </div>
  )
}

function Card({ icon, title, children }: { icon: ReactNode; title: string; children: ReactNode }) {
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
        <span style={{ display: 'flex', color: 'var(--accent-strong)' }}>{icon}</span>
        <div style={{ fontSize: 14, fontWeight: 600 }}>{title}</div>
      </div>
      {children}
    </div>
  )
}

type Tone = 'accent' | 'info' | 'success' | 'warning' | 'danger' | 'neutral'

const TONE_COLORS: Record<Tone, { bg: string; text: string }> = {
  accent: { bg: 'var(--accent-soft-bg)', text: 'var(--accent-soft-text)' },
  info: { bg: 'var(--accent-soft-bg)', text: 'var(--accent-soft-text)' },
  success: { bg: 'var(--success-soft-bg)', text: 'var(--success-soft-text)' },
  warning: { bg: 'var(--warning-soft-bg)', text: 'var(--warning-soft-text)' },
  danger: { bg: 'var(--danger-soft-bg)', text: 'var(--danger-soft-text)' },
  neutral: { bg: 'var(--surface-alt)', text: 'var(--text-secondary)' },
}

/** 概要カード上部の集計タイル(実行中N件、等)。他ツールの管理画面でよく
 * 見る「アイコン付き統計カードの並び」をスクレイパーのタスクにも
 * 当てはめたもの。 */
function StatTile({ icon, tone, label, value }: { icon: ReactNode; tone: Tone; label: string; value: number }) {
  const { bg, text } = TONE_COLORS[tone]
  return (
    <div
      style={{
        flex: '1 1 90px',
        minWidth: 90,
        padding: '8px 10px',
        border: '1px solid var(--border)',
        borderRadius: 10,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 6,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <span style={{ fontSize: 11, color: 'var(--text-tertiary)' }}>{label}</span>
        <span
          style={{
            display: 'flex',
            alignItems: 'center',
            justifyContent: 'center',
            width: 22,
            height: 22,
            borderRadius: 6,
            background: bg,
            color: text,
            flexShrink: 0,
          }}
        >
          {icon}
        </span>
      </div>
      <div style={{ fontSize: 20, fontWeight: 700 }}>{value}</div>
    </div>
  )
}

function Badge({ tone, children }: { tone: Tone; children: ReactNode }) {
  const { bg, text } = TONE_COLORS[tone]
  return (
    <span
      style={{
        background: bg,
        color: text,
        fontSize: 11,
        fontWeight: 600,
        padding: '3px 8px',
        borderRadius: 999,
        flexShrink: 0,
        whiteSpace: 'nowrap',
      }}
    >
      {children}
    </span>
  )
}

function LinkButton({ onClick, children }: { onClick: () => void; children: ReactNode }) {
  return (
    <button
      onClick={onClick}
      style={{
        alignSelf: 'flex-start',
        border: 'none',
        background: 'transparent',
        color: 'var(--accent-strong)',
        cursor: 'pointer',
        fontSize: 13,
        fontWeight: 600,
        padding: 0,
      }}
    >
      {children} →
    </button>
  )
}
