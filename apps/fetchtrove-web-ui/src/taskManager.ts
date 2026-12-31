// タスク画面(保存済みタスク一覧・実行中の進捗)の状態を TasksPage コンポーネント
// の外に持つモジュール単位のストア。downloadManager.ts / libraryManager.ts と
// 同じ理由: 実行中に別画面へ移動しても進捗表示が消えないようにする。

import * as api from './api'
import { createStore } from './createStore'
import { unwatchTask, watchTask } from './taskEvents'
import type { DownloadEvent, ScrapeTask } from './types'

export interface RunningTaskState {
  status: string
  log: string[]
  /** 実行が進行中か(完了/失敗するとfalseになる)。 */
  active: boolean
  /** ワーカースレッドプールが全て塞がっていて、まだ実処理(検索/
   * ダウンロード)が始まっていない状態。`active`かつこれが`true`の間は
   * 「待機中」として表示する。 */
  queued: boolean
  /** 検索/一覧展開フェーズ(全ページの走査)の進捗。ダウンロード対象の
   * 件数が確定すると(`itemProgress`が付くと)nullに戻る — このフェーズ
   * では検索の進捗だけを表示し、確定後は表示ごとダウンロードフェーズの
   * ものに切り替わるため。 */
  searchProgress: { current: number; total: number } | null
  /** 対象作品のうち何件処理し終えたか(ダウンロードフェーズの「全体」)。
   * 件数が判明するまではnull。 */
  itemProgress: { current: number; total: number } | null
  /** 現在ダウンロード中の1作品内でのページ進捗(ダウンロードフェーズの
   * 「個別」)。 */
  pageProgress: { current: number; total: number } | null
  /** 実行開始からの累積ダウンロードバイト数。 */
  bytesTotal: number
  /** `bytesTotal`を観測した時刻(epoch ms)。基準サンプルを更新する際、
   * 同時に観測された`bytesTotal`と時刻の組を基準にするために使う。 */
  bytesTotalAt: number
  /** 速度計算の基準サンプル(その時点の`bytesTotal`と観測時刻)。速度は
   * 「今のbytesTotal」を起点からの累積として使うのではなく、この基準
   * サンプルとの差分で計算する。`null`の間は基準が未確立で速度は表示
   * しない — 画面を(再)開いた直後にサーバーから返る`bytesTotal`は実処理
   * 開始時点からの累積であり、それを「今」からの経過時間と組み合わせると
   * 実際より遥かに高い速度になってしまうため。
   * 次に新しい値を受け取った時点で初めて基準として確定させる。 */
  speedBaselineBytesTotal: number | null
  speedBaselineAt: number | null
}

/** `bytesTotal`と基準サンプルの差分からダウンロード速度(バイト/秒)を
 * 計算する。基準が未確立、または基準からの経過時間が短すぎる間は
 * 表示が暴れるため`null`を返す。 */
export function computeSpeedBps(running: RunningTaskState): number | null {
  if (running.speedBaselineAt == null || running.speedBaselineBytesTotal == null) return null
  const elapsedSec = (Date.now() - running.speedBaselineAt) / 1000
  const deltaBytes = running.bytesTotal - running.speedBaselineBytesTotal
  if (elapsedSec < 1 || deltaBytes <= 0) return null
  return deltaBytes / elapsedSec
}

/**
 * `bytesTotal`の新しい値を反映し、速度計算用の基準サンプルを更新する。
 * 基準が未確立(初回)なら今回の値をそのまま基準として確立するだけに
 * 留める(直前の基準がないため速度はまだ計算できない)。基準確立後は、
 * 基準から1秒以上経過していれば基準を直前に観測した`bytesTotal`まで
 * 進める(古い基準に対する差分がいつまでも使われて速度の追従が
 * 遅れるのを防ぐ)。
 */
function applyBytesTotal(id: string, newBytesTotal: number) {
  const current = getState().running.get(id)
  const now = Date.now()
  if (!current || current.speedBaselineAt == null) {
    setRunning(id, {
      bytesTotal: newBytesTotal,
      bytesTotalAt: now,
      speedBaselineBytesTotal: newBytesTotal,
      speedBaselineAt: now,
    })
    return
  }
  const patch: Partial<RunningTaskState> = { bytesTotal: newBytesTotal, bytesTotalAt: now }
  if (now - current.speedBaselineAt >= 1000) {
    patch.speedBaselineBytesTotal = current.bytesTotal
    patch.speedBaselineAt = current.bytesTotalAt
  }
  setRunning(id, patch)
}

export interface TaskManagerState {
  tasks: ScrapeTask[]
  loading: boolean
  error: string | null
  /** 実行中(または直近実行の)タスクIDごとの進捗。 */
  running: Map<string, RunningTaskState>
}

const { useStore, getState, setState } = createStore<TaskManagerState>({
  tasks: [],
  loading: false,
  error: null,
  running: new Map(),
})

export const useTaskManagerState = useStore

export function loadTasks() {
  setState({ loading: true, error: null })
  api
    .listTasks()
    .then((tasks) => {
      setState({ tasks })
      // ブラウザをリロードした直後などで、サーバー側では実行中なのに
      // ローカルの running Map が空(=進捗表示が消えている)タスクを
      // 進捗の購読で復元する。既に把握済み(通常のrunTaskNowフロー中や
      // 復元中)のタスクは resumeWatching 内のガードで無視される。
      for (const task of tasks) {
        if (task.running) resumeWatching(task.id)
      }
    })
    .catch((e) => setState({ error: (e as Error).message }))
    .finally(() => setState({ loading: false }))
}

/** 失敗時はエラーバナー用にstateへ反映した上で呼び出し元にも投げ直す
 * (呼び出し元のTasksPageはこれを見て、保存に失敗した入力フォームを
 * リセットせずに残す)。 */
export async function createTask(input: api.TaskInput) {
  try {
    const task = await api.createTask(input)
    setState({ tasks: [...getState().tasks, task] })
  } catch (e) {
    setState({ error: (e as Error).message })
    throw e
  }
}

/**
 * URLの一覧からタスクをまとめて作成する。`fetchTitles`ならURLごとにページの
 * `<title>`を取得してタスク名にする(取得できなければURLのまま)。タイトルの
 * 取得はサイトへのリクエストを伴うため、同時に数件ずつに抑える。
 * `onTitleProgress`はタイトルを取得し終えた件数の通知。
 */
export async function createTasksBulk(
  urls: string[],
  options: api.TaskOptions,
  fetchTitles: boolean,
  onTitleProgress?: (done: number) => void,
): Promise<api.BulkCreateResult[]> {
  const items: { url: string; name?: string }[] = urls.map((url) => ({ url }))
  if (fetchTitles) {
    let next = 0
    let done = 0
    const worker = async () => {
      while (next < items.length) {
        const item = items[next++]
        item.name = (await api.fetchPageTitle(item.url).catch(() => null)) ?? undefined
        onTitleProgress?.(++done)
      }
    }
    await Promise.all(Array.from({ length: Math.min(TITLE_FETCH_CONCURRENCY, items.length) }, worker))
  }
  try {
    const results = await api.createTasksBulk(items, options)
    const created = results.flatMap((r) => (r.status === 'created' ? [r.task] : []))
    if (created.length > 0) setState({ tasks: [...getState().tasks, ...created] })
    return results
  } catch (e) {
    setState({ error: (e as Error).message })
    throw e
  }
}

const TITLE_FETCH_CONCURRENCY = 3

export async function updateTask(id: string, patch: Partial<api.TaskInput>) {
  try {
    const task = await api.updateTask(id, patch)
    setState({ tasks: getState().tasks.map((t) => (t.id === id ? task : t)) })
  } catch (e) {
    setState({ error: (e as Error).message })
    throw e
  }
}

/** カード上の削除ボタンからfire-and-forgetで呼ばれるため、ここで完結させる
 * (エラーはバナーに出すだけで、呼び出し元に追加の後始末は無い)。 */
export async function deleteTask(id: string) {
  try {
    await api.deleteTask(id)
    unwatchTask(id)
    const running = new Map(getState().running)
    running.delete(id)
    setState({ tasks: getState().tasks.filter((t) => t.id !== id), running })
  } catch (e) {
    setState({ error: (e as Error).message })
  }
}

/**
 * 複数タスクの一括削除。`deleteTask`を単純にループ呼び出しすると、各呼び出しが
 * 個別に`setState({error})`するため、一部だけ失敗した場合に最後のエラー
 * メッセージしか残らず(それ以前の失敗が見えなくなる)、成功したものも含め
 * どれが実際に消えたのか分からなかった。`Promise.allSettled`で全件の結果を
 * 揃えてから、成功分だけを一覧から除き、失敗があればまとめて件数を報告する。
 */
export async function deleteTasks(ids: string[]) {
  const results = await Promise.allSettled(ids.map((id) => api.deleteTask(id).then(() => id)))
  const succeededIds = new Set(results.filter((r) => r.status === 'fulfilled').map((r) => r.value))
  const failedCount = results.length - succeededIds.size

  const running = new Map(getState().running)
  for (const id of succeededIds) {
    unwatchTask(id)
    running.delete(id)
  }
  setState({
    tasks: getState().tasks.filter((t) => !succeededIds.has(t.id)),
    running,
    error: failedCount > 0 ? `${failedCount}件のタスクの削除に失敗しました` : getState().error,
  })
}

function setRunning(id: string, patch: Partial<RunningTaskState>) {
  const running = new Map(getState().running)
  const current = running.get(id) ?? {
    status: '',
    log: [],
    active: false,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  }
  running.set(id, { ...current, ...patch })
  setState({ running })
}

/**
 * サーバー側では実行中なのにローカルにその進捗が無いタスクを、
 * 進捗の購読で復元する。ブラウザのリロードでNDJSONストリームが切れても、
 * サーバー側の実行自体は止まらず続いているため。既に把握済み(通常の
 * runTaskNowフロー中、または既にこの関数で復元中)なら何もしない。
 */
function resumeWatching(id: string) {
  if (getState().running.get(id)?.active) return
  setRunning(id, {
    status: '状態を取得しています...',
    log: [],
    active: true,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  })
  watchProgress(id)
}

/**
 * 実行中タスクの進捗を、サーバーからの通知(`taskEvents.ts`のWebSocket)で追う。
 * 以前はタスクごとに`GET /tasks/{id}/progress`をポーリングしていたが、同時に
 * 動かすタスクの数だけリクエストが増えるため、1本の接続にまとめた。
 */
function watchProgress(id: string) {
  watchTask(id, {
    onProgress: (snapshot) => {
      // ユーザーが手動でタスクを削除した等で、もう追跡していなければ止める。
      if (!getState().running.has(id)) {
        unwatchTask(id)
        return
      }
      setRunning(id, {
        status: snapshot.status,
        queued: snapshot.queued,
        log: snapshot.log,
        searchProgress: snapshot.searchTotal != null ? { current: snapshot.searchCurrent ?? 0, total: snapshot.searchTotal } : null,
        itemProgress: snapshot.itemTotal != null ? { current: snapshot.itemCurrent ?? 0, total: snapshot.itemTotal } : null,
        pageProgress: snapshot.pageTotal != null ? { current: snapshot.pageCurrent ?? 0, total: snapshot.pageTotal } : null,
      })
      applyBytesTotal(id, snapshot.bytesTotal)
    },
    onFinished: () => {
      if (!getState().running.has(id)) return
      // サーバー側で完了した。最終状態を一覧の再取得で反映する
      // (成否はNDJSONのイベントが無いと分からないので、文言は中立にする)。
      setRunning(id, { status: '実行が終了しました', active: false, searchProgress: null, itemProgress: null, pageProgress: null })
      loadTasks()
    },
    onLost: (failures) => {
      if (!getState().running.has(id)) return
      setRunning(id, {
        active: false,
        status: `サーバーへの接続に${failures}回連続で失敗したため、進捗の追跡を中断しました(サーバーの状態を確認してください)`,
      })
    },
  })
}

/** NDJSON進捗イベントを`running`ストアへ反映する処理。保存済みタスクの
 * `runTaskNow`と、保存しない一回実行の`runOnce`の両方から使う
 * (進捗の見せ方自体は「保存されているかどうか」に関係ないため共通化する)。 */
function makeEventHandler(id: string) {
  let completed = 0
  // keepPages: 成功した作品の「個別」バーは、次の作品が始まる(`total`が届く)
  // まで完了状態(100%)のまま残す。0へ戻すと進捗が巻き戻ったように見えるため。
  // スキップ/失敗はページ進捗が途中や無関係なので消す。
  const markCompleted = (logLine: string, keepPages = false) => {
    completed += 1
    const state = getState().running.get(id)
    const itemProgress = state?.itemProgress
    setRunning(id, {
      itemProgress: itemProgress ? { current: completed, total: itemProgress.total } : null,
      pageProgress: keepPages ? state?.pageProgress ?? null : null,
      log: [...(getState().running.get(id)?.log ?? []), logLine],
    })
  }

  return (event: DownloadEvent) => {
    switch (event.type) {
      case 'started':
        setRunning(id, { queued: false })
        break
      case 'message':
        setRunning(id, { status: event.message })
        break
      case 'search_total':
        setRunning(id, { searchProgress: { current: 0, total: event.total } })
        break
      case 'search_progress': {
        const searchProgress = getState().running.get(id)?.searchProgress
        setRunning(id, {
          searchProgress: searchProgress ? { current: searchProgress.current + event.delta, total: searchProgress.total } : null,
        })
        break
      }
      case 'items_total':
        // 検索/一覧展開フェーズが終わり対象件数が確定したので、検索の進捗は消す
        // (以降はダウンロードフェーズの表示に切り替わり、検索の数値は使わない)。
        setRunning(id, { searchProgress: null, itemProgress: { current: 0, total: event.total } })
        break
      case 'total':
        setRunning(id, { pageProgress: { current: 0, total: event.total } })
        break
      case 'progress': {
        const pageProgress = getState().running.get(id)?.pageProgress
        setRunning(id, {
          pageProgress: pageProgress ? { current: pageProgress.current + event.delta, total: pageProgress.total } : null,
        })
        break
      }
      case 'bytes_progress': {
        const bytesTotal = getState().running.get(id)?.bytesTotal ?? 0
        applyBytesTotal(id, bytesTotal + event.bytes)
        break
      }
      case 'item_succeeded':
        markCompleted(`完了: ${event.title}`, true)
        break
      case 'item_skipped':
        markCompleted(`スキップ(既存): ${event.title}`)
        break
      case 'item_excluded':
        markCompleted(`スキップ(除外設定・削除済み): ${event.title}`)
        break
      case 'item_nothing_to_download':
        markCompleted(`スキップ(${event.reason}): ${event.title}`)
        break
      case 'item_unavailable':
        markCompleted(`取得待ち: ${event.title}: ${event.reason}`)
        break
      case 'item_failed':
        markCompleted(`失敗: ${event.title}: ${event.error}`)
        break
      case 'note':
        setRunning(id, { log: [...(getState().running.get(id)?.log ?? []), event.message] })
        break
      case 'done':
        setRunning(id, { status: '完了しました', active: false })
        break
      case 'cancelled':
        setRunning(id, { status: '中断しました', active: false })
        break
      case 'error':
        setRunning(id, { status: `失敗しました: ${event.message}`, active: false })
        break
    }
  }
}

/** 実行中タスクに中断を要求する。フラグを立てるだけで、実際に止まるのは
 * サーバー側の次のアイテム境界まで遅れる(NDJSONストリームが実際に
 * `cancelled`/`done`イベントを送ってくるまで`active`のままなのはそのため)。 */
export async function cancelTask(id: string) {
  try {
    await api.cancelTask(id)
  } catch (e) {
    setState({ error: (e as Error).message })
  }
}

/** 指定タスクの実行(このタブが把握している分)が終わるまで待つ。 */
function waitUntilIdle(id: string): Promise<void> {
  return new Promise((resolve) => {
    const check = () => {
      if (getState().running.get(id)?.active) setTimeout(check, 500)
      else resolve()
    }
    check()
  })
}

/** 保存済みタスクを今すぐ実行する。実行中は二重起動しない。
 * 戻り値のPromiseは実行の完了(失敗含む)で解決し、拒否されることはない。
 * 既に実行中だった場合は、その実行が終わるまで待って解決する。 */
export function runTaskNow(id: string): Promise<void> {
  if (getState().running.get(id)?.active) return waitUntilIdle(id)

  setRunning(id, {
    status: '待機中(実行待ち)...',
    log: [],
    active: true,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  })

  return api
    .runTask(id, makeEventHandler(id))
    .catch((e) => setRunning(id, { status: `実行に失敗しました: ${(e as Error).message}`, active: false }))
    .finally(() => {
      // 完了後は進捗バーを消し、ステータス文言とログだけ残す。
      setRunning(id, { searchProgress: null, itemProgress: null, pageProgress: null })
      // 完了時刻・結果概要はサーバー側(TaskStore)で更新されるので、
      // 一覧を再取得して最新の lastRunAt/lastResult を反映する。
      loadTasks()
    })
}

/** 直近実行で失敗した項目1件だけを再実行する。タスク全体の実行と同じ実行中
 * 状態(`running`)を使うので、実行中は二重起動しない。 */
export function retryFailedItem(id: string, url: string) {
  if (getState().running.get(id)?.active) return

  setRunning(id, {
    status: '待機中(実行待ち)...',
    log: [],
    active: true,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  })

  api
    .retryTaskItem(id, url, makeEventHandler(id))
    .catch((e) => setRunning(id, { status: `再実行に失敗しました: ${(e as Error).message}`, active: false }))
    .finally(() => {
      setRunning(id, { searchProgress: null, itemProgress: null, pageProgress: null })
      // 失敗項目一覧・件数はサーバー側で更新されるので再取得する。
      loadTasks()
    })
}

/**
 * 保存済みタスクの実行を開始し、進捗はサーバーからの通知で追う(`runTaskNow`の
 * NDJSONストリーム版と違い、実行中に接続を占有しない)。多数のタスクを
 * 同時に実行すると、ストリーム版ではブラウザの同一ホスト同時接続数上限を
 * 超えた分のリクエストが送信されないまま待たされるため、複数実行ではこちらを使う。
 * 戻り値のPromiseは実行の完了(失敗含む)で解決し、拒否されることはない。
 */
export function startTaskInBackground(id: string): Promise<void> {
  if (getState().running.get(id)?.active) return waitUntilIdle(id)

  setRunning(id, {
    status: '待機中(実行待ち)...',
    log: [],
    active: true,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  })

  return api
    .startTask(id)
    .then(
      // 409(スケジューラ等で既に実行中)も含め、実行中ならその進捗を追えばよい。
      () => watchProgress(id),
      (e) => setRunning(id, { status: `実行に失敗しました: ${(e as Error).message}`, active: false }),
    )
    .then(() => waitUntilIdle(id))
}

/**
 * 複数の保存済みタスクをまとめて実行キューへ投入する。各タスクは
 * サーバー側のワーカースレッドプールでキューイングされ、空き次第順に
 * 処理される。既に実行中のタスクは`startTaskInBackground`内のガードで
 * スキップされる。
 */
export function runTasks(ids: string[]) {
  for (const id of ids) void startTaskInBackground(id)
}

/**
 * URLを保存せずに1回だけ実行する(旧スクレイプ画面の代替)。戻り値の
 * idで`useTaskManagerState().running`から進捗を参照できる
 * (保存済みタスクの`running` Mapと同じ形をそのまま流用している)。
 */
export function runOnce(url: string, outputDir: string, force: boolean, downloadExternalLinks = false): string {
  const id = crypto.randomUUID()
  setRunning(id, {
    status: '待機中(実行待ち)...',
    log: [],
    active: true,
    queued: true,
    searchProgress: null,
    itemProgress: null,
    pageProgress: null,
    bytesTotal: 0,
    bytesTotalAt: Date.now(),
    speedBaselineBytesTotal: null,
    speedBaselineAt: null,
  })

  api
    .runOnce(id, url, outputDir, force, downloadExternalLinks, makeEventHandler(id))
    .catch((e) => setRunning(id, { status: `実行に失敗しました: ${(e as Error).message}`, active: false }))
    .finally(() => {
      setRunning(id, { searchProgress: null, itemProgress: null, pageProgress: null })
    })

  return id
}
