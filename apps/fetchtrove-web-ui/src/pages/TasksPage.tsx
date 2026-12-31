import { Ban, ChevronDown, ChevronRight, Link, ListPlus, ListTodo, Play, Plus, Search, Trash2, X, Zap } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState, type CSSProperties, type FormEvent } from 'react'
import * as api from '../api'
import type { TaskInput } from '../api'
import { jaCollator } from '../collator'
import Modal from '../components/ui/Modal'
import { buttonStyle, inputStyle, pageContentStyle, selectStyle } from '../styles'
import { cancelTask, createTask, deleteTask, deleteTasks, loadTasks, retryFailedItem, runTaskNow, runTasks, updateTask, useTaskManagerState } from '../taskManager'
import { hasFailures, isBusy, isQueued, matchesTaskQuery } from '../taskUtils'
import type { ExcludedUrl, FailedTaskItem, ScrapeTask } from '../types'
import BulkCreateModal from './tasks/BulkCreateModal'
import RunOnceModal from './tasks/RunOnceModal'
import { primaryButtonStyle } from './tasks/style'
import { SortableTh, Th } from './tasks/TableCells'
import TaskDetail from './tasks/TaskDetail'
import TaskForm from './tasks/TaskForm'
import TaskRow from './tasks/TaskRow'
import UrlListModal from './tasks/UrlListModal'
import type { SortDir, SortKey, StatusFilter } from './tasks/types'

const EMPTY_FORM: TaskInput = {
  name: '',
  url: '',
  outputDir: 'output',
  force: false,
  autoRun: false,
  skipKnownListing: false,
  usePageCache: false,
  downloadExternalLinks: false,
  intervalMinutes: 60,
}

const STATUS_FILTER_OPTIONS: { value: StatusFilter; label: string }[] = [
  { value: 'all', label: 'すべてのタスク' },
  { value: 'running', label: '実行中' },
  { value: 'failed', label: '失敗あり' },
  { value: 'autoRun', label: '自動実行' },
]

function formFromTask(task: ScrapeTask): TaskInput {
  return {
    name: task.name,
    url: task.url,
    outputDir: task.outputDir,
    force: task.force,
    autoRun: task.autoRun,
    skipKnownListing: task.skipKnownListing,
    usePageCache: task.usePageCache,
    downloadExternalLinks: task.downloadExternalLinks,
    intervalMinutes: task.intervalMinutes,
  }
}

export default function TasksPage() {
  useEffect(() => {
    document.title = 'タスク - FetchTrove'
  }, [])

  useEffect(() => {
    loadTasks()
  }, [])

  const [excludedUrls, setExcludedUrls] = useState<ExcludedUrl[]>([])
  const [excludedPanelOpen, setExcludedPanelOpen] = useState(false)
  const refreshExcludedUrls = () => {
    api
      .listExcludedUrls()
      .then(setExcludedUrls)
      .catch(() => {
        // 除外一覧の取得失敗は、失敗項目からの除外ボタン自体は引き続き
        // 使えるようにしたいので、タスク一覧のエラーバナーとは連動させず
        // 静かに無視する(パネルを開けば再取得を試みる)。
      })
  }
  useEffect(() => {
    refreshExcludedUrls()
  }, [])
  const excludedUrlSet = useMemo(() => new Set(excludedUrls.map((e) => e.url)), [excludedUrls])

  const excludeItem = (item: FailedTaskItem) => {
    api
      .excludeUrl({ url: item.url, reason: item.error })
      .then(() => refreshExcludedUrls())
      .catch((e) => window.alert(`除外に失敗しました: ${(e as Error).message}`))
  }

  const unexcludeUrl = (url: string) => {
    api
      .unexcludeUrl(url)
      .then(() => refreshExcludedUrls())
      .catch((e) => window.alert(`除外解除に失敗しました: ${(e as Error).message}`))
  }

  const { tasks, loading, error, running } = useTaskManagerState()
  const [form, setForm] = useState<TaskInput>(EMPTY_FORM)
  const [editingId, setEditingId] = useState<string | null>(null)
  const [formOpen, setFormOpen] = useState(false)
  const [detailId, setDetailId] = useState<string | null>(null)
  const [runOnceOpen, setRunOnceOpen] = useState(false)
  const [bulkCreateOpen, setBulkCreateOpen] = useState(false)
  const [urlListOpen, setUrlListOpen] = useState(false)
  const [statusFilter, setStatusFilter] = useState<StatusFilter>('all')
  const [query, setQuery] = useState('')
  const [sortKey, setSortKey] = useState<SortKey>('createdAt')
  const [sortDir, setSortDir] = useState<SortDir>('desc')
  const [selectedIds, setSelectedIds] = useState<Set<string>>(new Set())

  const activeCount = tasks.filter((t) => isBusy(t, running.get(t.id) ?? null)).length
  const queuedCount = tasks.filter((t) => isQueued(running.get(t.id) ?? null)).length

  // `running`はNDJSON進捗イベントのたびに新しいMapへ置き換わる
  // (`taskManager.ts`)ため、素朴にそのまま依存配列へ入れると、フィルタ/
  // ソートが1.5秒ごと(進捗配信中はもっと高頻度)に再計算されてしまう。
  // フィルタ/ソートが実際に必要とするのは「どのタスクが実行中か」という
  // 集合(タスクの開始/終了の瞬間だけ変わる)であって、進捗の中身(%や
  // ログ)ではないため、実行中タスクIDの集合を表す安定した文字列キーを
  // 別途作り、そちらを`useMemo`の依存配列に使う(進捗更新だけでは値が
  // 変わらないので、無関係な再計算が起きなくなる)。
  const busyTaskIdsKey = [...running.entries()]
    .filter(([, s]) => s.active)
    .map(([id]) => id)
    .sort()
    .join(',')

  const filteredTasks = useMemo(() => {
    const busyIds = new Set(busyTaskIdsKey ? busyTaskIdsKey.split(',') : [])
    return tasks
      .filter((task) => {
        if (!matchesTaskQuery(task, query)) return false
        const busy = task.running || busyIds.has(task.id)
        switch (statusFilter) {
          case 'running':
            return busy
          case 'failed':
            return !busy && hasFailures(task.lastFailed)
          case 'autoRun':
            return task.autoRun
          default:
            return true
        }
      })
      .sort((a, b) => {
        const diff = sortKey === 'name' ? jaCollator.compare(a.name, b.name) : a.createdAt - b.createdAt
        return sortDir === 'asc' ? diff : -diff
      })
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [tasks, statusFilter, query, sortKey, sortDir, busyTaskIdsKey])

  const toggleSort = (key: SortKey) => {
    if (sortKey === key) {
      setSortDir((d) => (d === 'asc' ? 'desc' : 'asc'))
    } else {
      setSortKey(key)
      setSortDir('asc')
    }
  }

  // `TaskRow`は memo 化しているため、行に渡すコールバックは描画のたびに
  // 作り直さない(作り直すと進捗が届くたびに全行が描き直される)。
  const toggleSelected = useCallback((id: string) => {
    setSelectedIds((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }, [])

  const toggleSelectAll = () => {
    setSelectedIds((prev) => (prev.size === filteredTasks.length ? new Set() : new Set(filteredTasks.map((t) => t.id))))
  }

  const deleteSelected = () => {
    if (!window.confirm(`選択した${selectedIds.size}件のタスクを削除しますか?`)) return
    // `deleteTasks`は内部で`Promise.allSettled`を使っており(個別の失敗を
    // 集約してerror stateへ反映する)、このPromise自体が拒否されることは
    // 無い。意図的なfire-and-forgetであることを`void`で明示する。
    void deleteTasks(Array.from(selectedIds))
    setSelectedIds(new Set())
  }

  // 既に実行中のタスクは`runTasks`(内部の`runTaskNow`)側のガードで
  // 自動的にスキップされるが、選択解除はここで即座に行う(実行キューへの
  // 投入自体はfire-and-forgetで進む)。無効なタスクは選択していても実行しない。
  const selectedEnabledIds = tasks.filter((t) => t.enabled && selectedIds.has(t.id)).map((t) => t.id)
  const runSelected = () => {
    runTasks(selectedEnabledIds)
    setSelectedIds(new Set())
  }

  // URL一覧は、選択中のタスクがあればそれだけ、無ければ一覧に表示中の
  // (検索・状態で絞り込んだ後の)タスクを対象にする。
  const urlListTasks = selectedIds.size > 0 ? filteredTasks.filter((t) => selectedIds.has(t.id)) : filteredTasks
  const urlListScopeLabel =
    selectedIds.size > 0 ? '選択したタスク' : query.trim() || statusFilter !== 'all' ? '絞り込み中のタスク' : 'すべてのタスク'

  const openCreateForm = () => {
    setEditingId(null)
    setForm(EMPTY_FORM)
    setFormOpen(true)
  }

  const openEditForm = useCallback((task: ScrapeTask) => {
    setEditingId(task.id)
    setForm(formFromTask(task))
    setFormOpen(true)
    setDetailId(null)
  }, [])

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!form.url.trim() || !form.outputDir.trim()) return
    const input: TaskInput = { ...form, name: form.name.trim() || form.url.trim() }
    try {
      if (editingId) {
        await updateTask(editingId, input)
      } else {
        await createTask(input)
      }
      setFormOpen(false)
    } catch {
      // エラーメッセージは taskManager 側でバナー表示に反映済み。
      // フォームは開いたまま残し、入力し直せるようにする。
    }
  }

  const detailTask = detailId ? (tasks.find((t) => t.id === detailId) ?? null) : null

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
        <div style={{ display: 'flex', alignItems: 'baseline', gap: 10, flexWrap: 'wrap' }}>
          <div style={{ fontSize: 15, fontWeight: 600 }}>タスク</div>
          <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
            {activeCount > 0
              ? `実行中のタスク ${activeCount}件${queuedCount > 0 ? `(うち待機中 ${queuedCount}件)` : ''}`
              : '現在実行中のタスクはありません'}
          </div>
        </div>
        <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
          {tasks.length > 0 && (
            <button onClick={() => setUrlListOpen(true)} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
              <Link size={14} />
              URL一覧
            </button>
          )}
          <button onClick={() => setRunOnceOpen(true)} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
            <Zap size={14} />
            URLを直接実行
          </button>
          <button onClick={() => setBulkCreateOpen(true)} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
            <ListTodo size={14} />
            URLから一括登録
          </button>
          <button onClick={openCreateForm} style={{ ...buttonStyle, ...primaryButtonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
            <Plus size={14} />
            新しいタスク
          </button>
        </div>
      </div>

      <div style={{ display: 'flex', justifyContent: 'space-between', alignItems: 'center', flexWrap: 'wrap', gap: 8 }}>
        {tasks.length > 0 && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 12, flexWrap: 'wrap', flex: 1, minWidth: 0 }}>
            <div style={{ position: 'relative', display: 'flex', alignItems: 'center', flex: 1, minWidth: 180, maxWidth: 360 }}>
              <Search size={14} style={{ position: 'absolute', left: 10, color: 'var(--text-tertiary)', pointerEvents: 'none' }} />
              <input
                aria-label="タスクを検索"
                value={query}
                onChange={(e) => setQuery(e.target.value)}
                onKeyDown={(e) => e.key === 'Escape' && setQuery('')}
                placeholder="タスク名・URL・出力先で検索"
                style={{ ...inputStyle, width: '100%', boxSizing: 'border-box', paddingLeft: 30, paddingRight: 28, fontSize: 13 }}
              />
              {query && (
                <button
                  type="button"
                  aria-label="検索をクリア"
                  onClick={() => setQuery('')}
                  style={{
                    position: 'absolute',
                    right: 6,
                    display: 'flex',
                    padding: 2,
                    border: 'none',
                    background: 'none',
                    color: 'var(--text-tertiary)',
                    cursor: 'pointer',
                  }}
                >
                  <X size={14} />
                </button>
              )}
            </div>
            <label style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--text-secondary)' }}>
              タスクの状態
              <select value={statusFilter} onChange={(e) => setStatusFilter(e.target.value as StatusFilter)} style={selectStyle}>
                {STATUS_FILTER_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </label>
            {(query.trim() || statusFilter !== 'all') && (
              <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
                {tasks.length}件中{filteredTasks.length}件
              </span>
            )}
          </div>
        )}
        {selectedIds.size > 0 && (
          <div style={{ display: 'flex', alignItems: 'center', gap: 10, fontSize: 12, color: 'var(--text-secondary)' }}>
            <span>{selectedIds.size}件選択中</span>
            <button
              onClick={runSelected}
              disabled={selectedEnabledIds.length === 0}
              title="無効なタスクは実行されません"
              style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6, opacity: selectedEnabledIds.length === 0 ? 0.5 : 1 }}
            >
              <Play size={13} />
              選択した項目を実行
            </button>
            <button
              onClick={deleteSelected}
              style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6, color: 'var(--danger)' }}
            >
              <Trash2 size={13} />
              選択した項目を削除
            </button>
          </div>
        )}
      </div>

      {error && <div style={{ color: 'var(--danger)', padding: 8 }}>{error}</div>}

      {excludedUrls.length > 0 && (
        <div style={{ border: '1px solid var(--border)', borderRadius: 10, background: 'var(--surface)' }}>
          <button
            onClick={() => setExcludedPanelOpen((v) => !v)}
            style={{
              width: '100%',
              display: 'flex',
              alignItems: 'center',
              gap: 6,
              padding: '10px 12px',
              background: 'transparent',
              border: 'none',
              cursor: 'pointer',
              fontSize: 12,
              color: 'var(--text-secondary)',
            }}
          >
            {excludedPanelOpen ? <ChevronDown size={14} /> : <ChevronRight size={14} />}
            <Ban size={14} />
            除外したURL({excludedUrls.length}件)
          </button>
          {excludedPanelOpen && (
            <div style={{ display: 'flex', flexDirection: 'column', gap: 6, padding: '0 12px 12px', maxHeight: 240, overflow: 'auto' }}>
              {excludedUrls.map((e) => (
                <div
                  key={e.url}
                  style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, borderTop: '1px solid var(--border)', paddingTop: 6 }}
                >
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={e.url}>
                      {e.url}
                    </div>
                    {e.reason && (
                      <div
                        style={{ color: 'var(--text-tertiary)', overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                        title={e.reason}
                      >
                        {e.reason}
                      </div>
                    )}
                  </div>
                  <button
                    onClick={() => unexcludeUrl(e.url)}
                    style={{ ...buttonStyle, flexShrink: 0, fontSize: 11, padding: '4px 8px' }}
                  >
                    解除
                  </button>
                </div>
              ))}
            </div>
          )}
        </div>
      )}

      <div style={{ flex: 1, display: 'flex', flexDirection: 'column', gap: 10 }}>
        {loading && <div style={{ color: 'var(--text-tertiary)', padding: 8 }}>読み込み中...</div>}
        {!loading && tasks.length === 0 && !error && (
          <div style={{ ...cardStyle, alignItems: 'center', color: 'var(--text-tertiary)', textAlign: 'center' }}>
            <ListPlus size={22} color="#c4b5fd" />
            保存されたタスクはありません。「新しいタスク」から追加してください。
          </div>
        )}
        {!loading && tasks.length > 0 && filteredTasks.length === 0 && (
          <div style={{ ...cardStyle, alignItems: 'center', color: 'var(--text-tertiary)', textAlign: 'center' }}>
            条件に一致するタスクはありません。
          </div>
        )}
        {filteredTasks.length > 0 && (
          <div style={{ overflowX: 'auto', border: '1px solid var(--border)', borderRadius: 12 }}>
            <table style={{ width: '100%', borderCollapse: 'collapse', fontSize: 13 }}>
              <thead>
                <tr style={{ borderBottom: '1px solid var(--border)', background: 'var(--surface-alt)' }}>
                  <Th style={{ width: 32 }}>
                    <input
                      type="checkbox"
                      checked={selectedIds.size === filteredTasks.length}
                      onChange={toggleSelectAll}
                      aria-label="すべて選択"
                    />
                  </Th>
                  <SortableTh label="タスク対象" sortKey="name" activeKey={sortKey} dir={sortDir} onSort={toggleSort} />
                  <Th>状態</Th>
                  <Th>全体の進捗</Th>
                  <Th>出力ディレクトリ</Th>
                  <Th>有効</Th>
                  <Th>一覧キャッシュ</Th>
                  <SortableTh label="作成日時" sortKey="createdAt" activeKey={sortKey} dir={sortDir} onSort={toggleSort} />
                  <Th style={{ textAlign: 'right', paddingRight: 14 }}>操作</Th>
                </tr>
              </thead>
              <tbody>
                {filteredTasks.map((task) => (
                  <TaskRow
                    key={task.id}
                    task={task}
                    runningState={running.get(task.id) ?? null}
                    selected={selectedIds.has(task.id)}
                    onToggleSelected={toggleSelected}
                    onOpenDetail={setDetailId}
                    onRun={runTaskNow}
                    onCancel={cancelTask}
                    onEdit={openEditForm}
                    onDelete={deleteTask}
                  />
                ))}
              </tbody>
            </table>
          </div>
        )}
      </div>

      {formOpen && (
        <Modal onClose={() => setFormOpen(false)} width={520}>
          <TaskForm
            form={form}
            setForm={setForm}
            editing={editingId !== null}
            onSubmit={submit}
            onCancel={() => setFormOpen(false)}
          />
        </Modal>
      )}

      {detailTask && (
        <Modal onClose={() => setDetailId(null)} width={520}>
          <TaskDetail
            task={detailTask}
            runningState={running.get(detailTask.id) ?? null}
            excludedUrls={excludedUrlSet}
            onExclude={excludeItem}
            onRetryItem={(item) => retryFailedItem(detailTask.id, item.url)}
            onClose={() => setDetailId(null)}
            onRun={() => runTaskNow(detailTask.id)}
            onCancel={() => cancelTask(detailTask.id)}
            onEdit={() => openEditForm(detailTask)}
            onDelete={() => {
              setDetailId(null)
              // `deleteTask`は内部でtry/catch済み(失敗時はerror stateへ
              // 反映するだけ)。意図的なfire-and-forgetであることを`void`で
              // 明示する。
              void deleteTask(detailTask.id)
            }}
          />
        </Modal>
      )}

      {bulkCreateOpen && (
        <Modal onClose={() => setBulkCreateOpen(false)} width={560}>
          <BulkCreateModal onClose={() => setBulkCreateOpen(false)} />
        </Modal>
      )}

      {urlListOpen && (
        <Modal onClose={() => setUrlListOpen(false)} width={560}>
          <UrlListModal tasks={urlListTasks} scopeLabel={urlListScopeLabel} onClose={() => setUrlListOpen(false)} />
        </Modal>
      )}

      {runOnceOpen && (
        <Modal onClose={() => setRunOnceOpen(false)} width={520}>
          <RunOnceModal onClose={() => setRunOnceOpen(false)} />
        </Modal>
      )}
      </div>
    </div>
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
