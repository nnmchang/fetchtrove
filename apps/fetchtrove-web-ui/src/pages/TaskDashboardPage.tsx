import { Activity, CalendarClock, Gauge, Globe, HardDrive, ListChecks, Loader, Play, Square } from 'lucide-react'
import { useEffect, useMemo, useState, type ReactNode } from 'react'
import ProgressBar from '../components/ui/ProgressBar'
import {
  bucketSpeed,
  countTaskStates,
  estimateRemainingSecs,
  formatBytes,
  formatDuration,
  formatInterval,
  PROXY_STATE_COLOR,
  PROXY_STATE_LABELS,
  proxyState,
  recentSpeed,
  runnableTaskIds,
  sortProxyUsage,
  stoppableTaskIds,
  summarizeProxyUsage,
  upcomingAutoRuns,
} from '../dashboardStats'
import { buttonStyle, pageContentStyle } from '../styles'
import { subscribeDashboard } from '../taskEvents'
import { cancelTask, loadTasks, runTasks, useTaskManagerState } from '../taskManager'
import { formatSpeed } from '../taskUtils'
import type { LibraryLoad, ProxyUsage, RunningTaskSnapshot, TaskDashboard } from '../types'
import ProxyUsageChart from './dashboard/ProxyUsageChart'
import SpeedChart from './dashboard/SpeedChart'
import StatusDonut from './dashboard/StatusDonut'
import { primaryButtonStyle } from './tasks/style'

/** タスク一覧(状態の内訳・自動実行の予定)の再取得間隔。 */
const TASKS_RELOAD_INTERVAL_MS = 15000
/** 速度グラフの1点あたりの秒数(1秒ごとだと細かく揺れすぎて読みにくい)。 */
const SPEED_BUCKET_SECS = 5
/** 「現在の速度」として出す平均の秒数。 */
const CURRENT_SPEED_SECS = 5
const UPCOMING_COUNT = 5

/** タスクの稼働状況(ライブラリの読み込み・ダウンロード速度・状態の内訳・実行中タスク・自動実行の予定)。 */
export default function TaskDashboardPage() {
  const { tasks, error: tasksError } = useTaskManagerState()
  const [dashboard, setDashboard] = useState<TaskDashboard | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    document.title = '稼働状況 - FetchTrove'
  }, [])

  useEffect(() => {
    // 稼働状況はサーバーから一定間隔で送られてくる(`taskEvents.ts`)。裏のタブで
    // 開きっぱなしのときまでサーバーに集計させないよう、見えている間だけ購読する。
    let unsubscribe: (() => void) | null = null
    const sync = () => {
      if (document.visibilityState === 'hidden') {
        unsubscribe?.()
        unsubscribe = null
      } else if (!unsubscribe) {
        unsubscribe = subscribeDashboard({
          onData: (d) => {
            setDashboard(d)
            setError(null)
          },
          onError: setError,
        })
      }
    }
    sync()
    loadTasks()
    const reloadTasks = window.setInterval(() => document.visibilityState !== 'hidden' && loadTasks(), TASKS_RELOAD_INTERVAL_MS)
    document.addEventListener('visibilitychange', sync)
    return () => {
      unsubscribe?.()
      window.clearInterval(reloadTasks)
      document.removeEventListener('visibilitychange', sync)
    }
  }, [])

  const runningQueued = useMemo(
    () => new Map((dashboard?.running ?? []).map((r) => [r.id, r.queued] as const)),
    [dashboard],
  )
  const stateCounts = useMemo(() => countTaskStates(tasks, runningQueued), [tasks, runningQueued])
  // 時刻はサーバーの応答に合わせる(取得前は予定を出さない)。
  const now = dashboard?.now ?? null
  const upcoming = useMemo(
    () => (now == null ? [] : upcomingAutoRuns(tasks, runningQueued, now).slice(0, UPCOMING_COUNT)),
    [tasks, runningQueued, now],
  )
  const speedPoints = useMemo(
    () => (dashboard ? bucketSpeed(dashboard.speedHistory, dashboard.now, SPEED_BUCKET_SECS) : []),
    [dashboard],
  )
  const currentSpeed = dashboard ? recentSpeed(dashboard.speedHistory, CURRENT_SPEED_SECS) : 0
  const windowBytes = dashboard ? dashboard.speedHistory.reduce((a, b) => a + b, 0) : 0
  const windowSecs = dashboard?.speedHistory.length ?? 600
  const myRunning = dashboard?.running ?? []
  const myQueued = myRunning.filter((r) => r.queued).length
  const runnable = useMemo(() => runnableTaskIds(tasks, runningQueued), [tasks, runningQueued])
  const stoppable = useMemo(() => stoppableTaskIds(tasks, runningQueued), [tasks, runningQueued])

  const runAll = () => {
    if (!window.confirm(`${runnable.length}件のタスクを実行しますか?(実行中・無効のタスクは除きます)`)) return
    runTasks(runnable)
  }
  // 中断はサーバー側の次の作品の区切りで効くため、すぐには止まらない。
  const stopAll = () => {
    if (!window.confirm(`実行中・空き待ちの${stoppable.length}件のタスクを停止しますか?`)) return
    for (const id of stoppable) void cancelTask(id)
  }

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <div style={{ fontSize: 15, fontWeight: 600, marginRight: 'auto' }}>稼働状況</div>
          <button
            type="button"
            onClick={runAll}
            disabled={runnable.length === 0}
            title={runnable.length === 0 ? '実行できるタスクがありません' : undefined}
            style={{
              ...buttonStyle,
              ...primaryButtonStyle,
              display: 'flex',
              alignItems: 'center',
              gap: 6,
              opacity: runnable.length === 0 ? 0.5 : 1,
              cursor: runnable.length === 0 ? 'not-allowed' : 'pointer',
            }}
          >
            <Play size={13} /> すべて実行{runnable.length > 0 && `(${runnable.length}件)`}
          </button>
          <button
            type="button"
            onClick={stopAll}
            disabled={stoppable.length === 0}
            title={stoppable.length === 0 ? '実行中のタスクはありません' : undefined}
            style={{
              ...buttonStyle,
              display: 'flex',
              alignItems: 'center',
              gap: 6,
              color: stoppable.length === 0 ? undefined : 'var(--danger)',
              opacity: stoppable.length === 0 ? 0.5 : 1,
              cursor: stoppable.length === 0 ? 'not-allowed' : 'pointer',
            }}
          >
            <Square size={13} /> すべて停止{stoppable.length > 0 && `(${stoppable.length}件)`}
          </button>
        </div>

        {(error || tasksError) && (
          <div
            role="alert"
            style={{
              padding: '8px 12px',
              borderRadius: 8,
              background: 'var(--danger-soft-bg)',
              color: 'var(--danger-soft-text)',
              fontSize: 13,
            }}
          >
            稼働状況を取得できませんでした: {error ?? tasksError}
          </div>
        )}

        <LibraryLoadCard dashboard={dashboard} />

        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(170px, 1fr))', gap: 12 }}>
          <StatTile label="現在の速度" value={dashboard ? formatSpeed(currentSpeed) : '—'} sub={`直近${CURRENT_SPEED_SECS}秒の平均`} />
          <StatTile
            label="実行中のタスク"
            value={dashboard ? `${myRunning.length - myQueued}件` : '—'}
            sub={myQueued > 0 ? `ほかに空き待ち${myQueued}件` : '空き待ちなし'}
          />
          <StatTile label="直近10分の転送量" value={dashboard ? formatBytes(windowBytes) : '—'} sub="自分のタスクの合計" />
          <WorkerTile dashboard={dashboard} />
        </div>

        <Card icon={<Activity size={15} />} title="ダウンロード速度" note={`直近10分・${SPEED_BUCKET_SECS}秒ごとの平均`}>
          {dashboard ? (
            <SpeedChart points={speedPoints} now={dashboard.now - 1} windowSecs={windowSecs} />
          ) : (
            <Placeholder />
          )}
        </Card>

        <ProxyUsageCard dashboard={dashboard} />

        <div style={{ display: 'grid', gridTemplateColumns: 'repeat(auto-fit, minmax(340px, 1fr))', gap: 16 }}>
          <Card icon={<ListChecks size={15} />} title="タスクの状態" note="前回の実行結果で分類">
            <StatusDonut counts={stateCounts} />
          </Card>

          <Card icon={<CalendarClock size={15} />} title="自動実行の予定" note={`早い順に${UPCOMING_COUNT}件`}>
            {now == null ? (
              <Placeholder />
            ) : upcoming.length === 0 ? (
              <Empty>自動実行するタスクはありません</Empty>
            ) : (
              <ul style={{ listStyle: 'none', margin: 0, padding: 0, display: 'flex', flexDirection: 'column', gap: 8 }}>
                {upcoming.map(({ task, dueAt }) => (
                  <li key={task.id} style={{ display: 'flex', alignItems: 'baseline', gap: 8, fontSize: 13 }}>
                    <span style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                      {task.name}
                    </span>
                    <span style={{ color: 'var(--text-secondary)', whiteSpace: 'nowrap', fontVariantNumeric: 'tabular-nums' }}>
                      {dueAt <= now ? 'まもなく' : `${formatDuration(dueAt - now)}後`}
                    </span>
                    <span style={{ color: 'var(--text-tertiary)', fontSize: 12, whiteSpace: 'nowrap' }}>
                      {formatInterval(task.intervalMinutes)}ごと
                    </span>
                  </li>
                ))}
              </ul>
            )}
          </Card>
        </div>

        <Card icon={<Loader size={15} />} title="実行中のタスク" note={myRunning.length > 0 ? `${myRunning.length}件` : undefined}>
          {!dashboard ? (
            <Placeholder />
          ) : myRunning.length === 0 ? (
            <Empty>実行中のタスクはありません</Empty>
          ) : (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
              {myRunning.map((r) => (
                <RunningTaskItem key={r.id} task={r} now={dashboard.now} />
              ))}
            </div>
          )}
        </Card>
      </div>
    </div>
  )
}

function RunningTaskItem({ task, now }: { task: RunningTaskSnapshot; now: number }) {
  const remaining = estimateRemainingSecs(task, now)
  const itemsKnown = task.itemTotal != null && task.itemCurrent != null
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 6 }}>
      <div style={{ display: 'flex', alignItems: 'baseline', gap: 8, flexWrap: 'wrap' }}>
        <span style={{ fontSize: 13, fontWeight: 600, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis' }}>
          {task.name ?? 'URLを直接実行'}
        </span>
        <span style={{ fontSize: 12, color: 'var(--text-tertiary)', flex: 1, minWidth: 0 }}>{task.status}</span>
        {itemsKnown && (
          <span style={{ fontSize: 12, fontVariantNumeric: 'tabular-nums' }}>
            {task.itemCurrent} / {task.itemTotal} 件
          </span>
        )}
      </div>
      {task.queued ? (
        <ProgressBar current={0} total={0} indeterminate color="var(--warning)" label={`${task.name ?? 'URLを直接実行'}の空き待ち`} />
      ) : itemsKnown ? (
        <ProgressBar current={task.itemCurrent ?? 0} total={task.itemTotal ?? 0} label={`${task.name ?? 'URLを直接実行'}の進捗`} />
      ) : (
        <ProgressBar current={0} total={0} indeterminate label={`${task.name ?? 'URLを直接実行'}の進捗`} />
      )}
      <div style={{ display: 'flex', flexWrap: 'wrap', gap: '4px 14px', fontSize: 12, color: 'var(--text-secondary)' }}>
        {task.queued ? (
          <span>同時実行タスク数の空き待ち</span>
        ) : (
          <>
            <span>成功 {task.succeeded}</span>
            <span>スキップ {task.skipped}</span>
            {task.unavailable > 0 && <span title="取得元にまだ本体が無い作品(次の実行で改めて取得します)">取得待ち {task.unavailable}</span>}
            <span style={{ color: task.failed > 0 ? 'var(--danger)' : undefined }}>失敗 {task.failed}</span>
            <span>転送量 {formatBytes(task.bytesTotal)}</span>
            <span>経過 {formatDuration(now - task.startedAt)}</span>
            {remaining != null && <span>残り 約{formatDuration(remaining)}</span>}
          </>
        )}
      </div>
    </div>
  )
}

/**
 * タスクの出力先フォルダの読み込み状況。サーバー起動直後はライブラリ全体の
 * 走査に時間がかかり、終わるまでそのフォルダへのタスクはダウンロードを始め
 * られないため、終わった(すぐにスクレイピングできる)かどうかを一目で分かるようにする。
 */
function LibraryLoadCard({ dashboard }: { dashboard: TaskDashboard | null }) {
  const libraries = dashboard?.libraries ?? []
  const pending = libraries.filter((l) => l.state === 'waiting' || l.state === 'loading').length
  const note = !dashboard || libraries.length === 0 ? undefined : pending > 0 ? `読み込み中 ${libraries.length - pending} / ${libraries.length}` : '完了'
  return (
    <Card icon={<HardDrive size={15} />} title="ライブラリの読み込み" note={note}>
      {!dashboard ? (
        <Placeholder />
      ) : libraries.length === 0 ? (
        <Empty>タスクの出力先フォルダはありません</Empty>
      ) : (
        <>
          <div
            role="status"
            style={{
              padding: '8px 12px',
              borderRadius: 8,
              fontSize: 13,
              background: pending > 0 ? 'var(--warning-soft-bg)' : 'var(--success-soft-bg)',
              color: pending > 0 ? 'var(--warning-soft-text)' : 'var(--success-soft-text)',
            }}
          >
            {pending > 0
              ? 'ライブラリを読み込んでいます。終わるまで、そのフォルダへのタスクはダウンロードを始められません。'
              : '読み込みが終わりました。すぐにスクレイピングを始められます。'}
          </div>
          <ul style={{ listStyle: 'none', margin: 0, padding: 0, display: 'flex', flexDirection: 'column', gap: 10 }}>
            {libraries.map((l) => (
              <LibraryLoadItem key={l.outputDir} library={l} now={dashboard.now} />
            ))}
          </ul>
        </>
      )}
    </Card>
  )
}

const LIBRARY_STATE_LABEL: Record<LibraryLoad['state'], { label: string; color: string }> = {
  waiting: { label: '順番待ち', color: 'var(--text-tertiary)' },
  loading: { label: '読み込み中', color: 'var(--warning-soft-text)' },
  ready: { label: '完了', color: 'var(--success)' },
  failed: { label: '失敗', color: 'var(--danger)' },
  notLoaded: { label: '未読み込み', color: 'var(--text-tertiary)' },
}

function LibraryLoadItem({ library, now }: { library: LibraryLoad; now: number }) {
  const { label, color } = LIBRARY_STATE_LABEL[library.state]
  const detail =
    library.state === 'loading'
      ? `${library.step ?? '読み込み中'}・経過 ${formatDuration(Math.max(0, now - (library.startedAt ?? now)))}`
      : library.state === 'ready'
        ? `${(library.durationSecs ?? 0) < 1 ? '1秒未満' : formatDuration(library.durationSecs ?? 0)}で読み込み`
        : library.state === 'failed'
          ? `${library.error ?? ''}(次の実行時に再試行します)`
          : library.state === 'notLoaded'
            ? '初回の実行時に読み込みます'
            : '他のフォルダの読み込みが終わるのを待っています'
  return (
    <li style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
      <div style={{ display: 'flex', alignItems: 'baseline', gap: 8, fontSize: 13 }}>
        <span style={{ fontWeight: 600, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
          {library.outputDir}
        </span>
        <span style={{ color, fontSize: 12, whiteSpace: 'nowrap' }}>{label}</span>
        <span style={{ color: 'var(--text-secondary)', fontSize: 12, flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis' }}>
          {detail}
        </span>
      </div>
      {(library.state === 'loading' || library.state === 'waiting') && (
        <ProgressBar
          current={0}
          total={0}
          indeterminate
          color={library.state === 'waiting' ? 'var(--text-tertiary)' : 'var(--warning)'}
          label={`${library.outputDir}の読み込み`}
        />
      )}
    </li>
  )
}

/**
 * プロキシごとの使用状況(全ユーザー合計)。プロキシを設定しても、実際にそれを通して
 * 通信しているかは他の表示から分からないため、直近1分に何件送ったか・休止中の
 * プロキシが無いかをグラフで見せる。1件ずつの数値は一覧を開いて見る。
 */
function ProxyUsageCard({ dashboard }: { dashboard: TaskDashboard | null }) {
  const [showList, setShowList] = useState(false)
  const proxies = useMemo(() => dashboard?.proxies ?? [], [dashboard])
  const sorted = useMemo(() => sortProxyUsage(proxies), [proxies])
  const viaProxy = useMemo(() => sorted.filter((p) => p.label != null), [sorted])
  return (
    <Card icon={<Globe size={15} />} title="プロキシの使用状況" note={viaProxy.length > 0 ? `${viaProxy.length}件・全ユーザー合計` : undefined}>
      {!dashboard ? (
        <Placeholder />
      ) : (
        <>
          <div data-testid="proxy-usage-summary" role="status" style={{ fontSize: 13, color: 'var(--text-secondary)' }}>
            {summarizeProxyUsage(proxies)}
          </div>
          {viaProxy.length > 0 && (
            <>
              <ProxyUsageChart proxies={viaProxy} now={dashboard.now} />
              <button
                type="button"
                aria-expanded={showList}
                onClick={() => setShowList(!showList)}
                style={{
                  alignSelf: 'flex-start',
                  background: 'none',
                  border: 'none',
                  padding: 0,
                  color: 'var(--accent-strong)',
                  fontSize: 12,
                  cursor: 'pointer',
                }}
              >
                {showList ? '一覧を閉じる' : '一覧で表示'}
              </button>
              {showList && (
                <ul
                  aria-label="プロキシごとの使用状況"
                  style={{ listStyle: 'none', margin: 0, padding: 0, display: 'flex', flexDirection: 'column', gap: 8 }}
                >
                  {sorted.map((p, i) => (
                    <ProxyUsageItem key={p.label ?? `direct-${i}`} proxy={p} now={dashboard.now} />
                  ))}
                </ul>
              )}
            </>
          )}
        </>
      )}
    </Card>
  )
}

function ProxyUsageItem({ proxy, now }: { proxy: ProxyUsage; now: number }) {
  const state = proxyState(proxy)
  const name = proxy.label ?? '直接(プロキシを通さない通信)'
  return (
    <li
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 2,
        paddingBottom: 8,
        borderBottom: '1px solid var(--border)',
        fontSize: 12,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'baseline', gap: 8 }}>
        <span
          style={{
            flex: 1,
            minWidth: 0,
            fontSize: 13,
            fontFamily: proxy.label ? 'monospace' : undefined,
            overflowWrap: 'anywhere',
          }}
        >
          {name}
        </span>
        <span style={{ color: PROXY_STATE_COLOR[state], whiteSpace: 'nowrap' }}>
          {PROXY_STATE_LABELS[state]}
          {state === 'benched' && ` 残り${formatDuration(proxy.benchedSecs ?? 0)}`}
        </span>
      </div>
      <div
        style={{
          display: 'flex',
          flexWrap: 'wrap',
          gap: '2px 14px',
          color: 'var(--text-secondary)',
          fontVariantNumeric: 'tabular-nums',
        }}
      >
        <span style={{ color: state === 'active' ? 'var(--text)' : undefined }}>
          直近1分 {formatBytes(proxy.bytesLastMinute)}・{proxy.requestsLastMinute}件
        </span>
        <span>
          累計 {formatBytes(proxy.bytesTotal)}・{proxy.requestsTotal}件
        </span>
        {proxy.rateLimited > 0 && <span style={{ color: 'var(--warning-soft-text)' }}>429 {proxy.rateLimited}件</span>}
        {proxy.errors > 0 && <span style={{ color: 'var(--danger)' }}>失敗 {proxy.errors}件</span>}
        <span style={{ color: 'var(--text-tertiary)' }}>
          {proxy.lastUsed == null ? '一度も使っていません' : `最後の使用 ${formatDuration(Math.max(0, now - proxy.lastUsed))}前`}
        </span>
      </div>
    </li>
  )
}

function WorkerTile({ dashboard }: { dashboard: TaskDashboard | null }) {
  if (!dashboard) return <StatTile label="同時実行タスク" value="—" />
  const { workerCount, workersBusy, queuedTotal } = dashboard
  return (
    <div style={tileStyle}>
      <div style={tileLabelStyle}>
        <Gauge size={13} /> 同時実行タスク
      </div>
      <div style={{ fontSize: 22, fontWeight: 600 }}>
        {workersBusy} <span style={{ fontSize: 13, color: 'var(--text-tertiary)', fontWeight: 400 }}>/ {workerCount}</span>
      </div>
      <div role="meter" aria-label="実行中のタスク数" aria-valuemin={0} aria-valuemax={workerCount} aria-valuenow={workersBusy} style={{ display: 'flex', gap: 2 }}>
        {Array.from({ length: workerCount }, (_, i) => (
          <span
            key={i}
            style={{ flex: 1, height: 6, borderRadius: 3, background: i < workersBusy ? 'var(--accent)' : 'var(--accent-soft-bg)' }}
          />
        ))}
      </div>
      <div style={{ fontSize: 12, color: queuedTotal > 0 ? 'var(--warning-soft-text)' : 'var(--text-tertiary)' }}>
        {queuedTotal > 0 ? `空き待ち${queuedTotal}件(全ユーザー)` : '空き待ちなし(全ユーザー)'}
      </div>
    </div>
  )
}

const tileStyle = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 6,
} as const

const tileLabelStyle = { display: 'flex', alignItems: 'center', gap: 4, fontSize: 12, color: 'var(--text-secondary)' } as const

function StatTile({ label, value, sub }: { label: string; value: string; sub?: string }) {
  return (
    <div style={tileStyle}>
      <div style={tileLabelStyle}>{label}</div>
      <div style={{ fontSize: 22, fontWeight: 600 }}>{value}</div>
      {sub && <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>{sub}</div>}
    </div>
  )
}

function Card({ icon, title, note, children }: { icon: ReactNode; title: string; note?: string; children: ReactNode }) {
  return (
    <section aria-label={title} style={{ ...tileStyle, gap: 12, minWidth: 0 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <span style={{ display: 'flex', color: 'var(--accent-strong)' }}>{icon}</span>
        <h2 style={{ fontSize: 14, fontWeight: 600, margin: 0 }}>{title}</h2>
        {note && <span style={{ fontSize: 12, color: 'var(--text-tertiary)', marginLeft: 'auto' }}>{note}</span>}
      </div>
      {children}
    </section>
  )
}

function Empty({ children }: { children: ReactNode }) {
  return <div style={{ color: 'var(--text-tertiary)', fontSize: 13 }}>{children}</div>
}

function Placeholder() {
  return <Empty>読み込み中...</Empty>
}
