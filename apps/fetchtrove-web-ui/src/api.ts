import { EXTERNAL_TEXT_MAX_BYTES, decodeText } from './externalText'
import type {
  ApiToken,
  AppSettings,
  Attachments,
  BatchResult,
  CreateFolderResult,
  MoveResult,
  BlockedUrl,
  ExternalLinks,
  PendingExternalLinks,
  BuildVersion,
  WorkDetail,
  CreatedApiToken,
  DownloadEvent,
  CurrentUser,
  ExcludedUrl,
  Invite,
  LibraryFacets,
  LibraryGroupingSetting,
  LibraryGroupsResult,
  LibraryListResult,
  LibraryRescanProgressSnapshot,
  ManagedUser,
  Permission,
  RelatedGraphResult,
  ScrapeTask,
  SearchFavorite,
  SeriesSummary,
  SortKey,
  SortOrder,
  SourceGroup,
  AccountSso,
  SsoInfo,
  SsoSettings,
  UpdateSsoSettings,
  Theme,
  ToolId,
  DomainRule,
  InstalledPlugin,
  PluginRelease,
  PluginsState,
  ToolsState,
  TrashItem,
  UpdateAppSettings,
  ViewerSettings,
  WorkKind,
  WorkEntry,
  WorkSeries,
} from './types'
import type { ReadStatus } from './readProgress'

/** 401(セッション切れ/未ログイン)を受け取った時に呼ばれるコールバック。
 * `authManager.ts` がここへ`forceLogout`を登録する(循環import回避のため、
 * api.tsからauthManager.tsを直接importしない)。 */
let unauthorizedHandler: (() => void) | null = null

export function onUnauthorized(handler: () => void) {
  unauthorizedHandler = handler
}

/** 素の`fetch`のラッパー。全リクエストが同一オリジンなので`fetch`の既定の
 * 認証情報送信(`same-origin`)のままでCookieは送られる。401を見つけたら
 * ここで一箇所だけフックする。 */
async function apiFetch(input: string, init?: RequestInit): Promise<Response> {
  const res = await fetch(input, init)
  if (res.status === 401) {
    unauthorizedHandler?.()
  }
  return res
}

/** サーバーが失敗を返した。`message`は理由。 */
export class ApiError extends Error {
  readonly status: number

  constructor(message: string, status: number) {
    super(message)
    this.status = status
  }
}

async function asJson<T>(res: Response): Promise<T> {
  if (!res.ok) {
    const text = await res.text().catch(() => res.statusText)
    throw new ApiError(text || `HTTP ${res.status}`, res.status)
  }
  return res.json() as Promise<T>
}

export function login(username: string, password: string): Promise<CurrentUser> {
  return apiFetch('/api/auth/login', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username, password }),
  }).then((res) => asJson<CurrentUser>(res))
}

export function logout(): Promise<void> {
  return apiFetch('/api/auth/logout', { method: 'POST' }).then(() => undefined)
}

/** 現在のログインユーザーを取得する。未ログインなら401(呼び出し元でcatchする)。 */
export function me(): Promise<CurrentUser> {
  return apiFetch('/api/auth/me').then((res) => asJson<CurrentUser>(res))
}

async function asVoid(res: Response): Promise<void> {
  if (!res.ok) throw new ApiError((await res.text().catch(() => '')) || `HTTP ${res.status}`, res.status)
}

export function getSsoInfo(): Promise<SsoInfo> {
  return apiFetch('/api/auth/sso').then((res) => asJson<SsoInfo>(res))
}

/** SSOの認証を始め、開く認証画面のURLを受け取る。`link`なら、今のアカウントとの連携。 */
export function startSso(link: boolean, returnTo: string): Promise<string> {
  return apiFetch(link ? '/api/account/sso/link' : '/api/auth/sso/start', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ origin: window.location.origin, returnTo }),
  })
    .then((res) => asJson<{ url: string }>(res))
    .then(({ url }) => url)
}

export function getAccountSso(): Promise<AccountSso> {
  return apiFetch('/api/account/sso').then((res) => asJson<AccountSso>(res))
}

export function unlinkSso(): Promise<void> {
  return apiFetch('/api/account/sso', { method: 'DELETE' }).then(asVoid)
}

export function getSsoSettings(): Promise<SsoSettings> {
  return apiFetch('/api/admin/sso').then((res) => asJson<SsoSettings>(res))
}

export function updateSsoSettings(settings: UpdateSsoSettings): Promise<void> {
  return apiFetch('/api/admin/sso', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(settings),
  }).then(asVoid)
}

export function changePassword(currentPassword: string, newPassword: string): Promise<void> {
  return apiFetch('/api/account/password', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ currentPassword, newPassword }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 表示テーマをアカウントに保存する。localStorageだけに頼ると、アクセス元
 * URL(localhost/LAN IP/Tailscaleのホスト名等)ごとに別の保存先として
 * 扱われ、URLを変えると設定が消えて見えるため。 */
export function setThemePreference(theme: Theme): Promise<void> {
  return apiFetch('/api/account/theme', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ theme }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export function listApiTokens(): Promise<ApiToken[]> {
  return apiFetch('/api/account/api-tokens').then((res) => asJson<ApiToken[]>(res))
}

/** 新しいAPIトークンを発行する。返ってくるトークン本体は以後二度と
 * 取得できない(呼び出し元で必ず一度だけ表示すること)。 */
export function createApiToken(name: string): Promise<CreatedApiToken> {
  return apiFetch('/api/account/api-tokens', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  }).then((res) => asJson<CreatedApiToken>(res))
}

export function deleteApiToken(id: string): Promise<void> {
  return apiFetch(`/api/account/api-tokens/${encodeURIComponent(id)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

/**
 * 改行区切りJSON(NDJSON)のレスポンスボディを読み進め、1行ごとに
 * `onEvent` を呼ぶ。ストリーム終了で resolve する。
 * ダウンロードとタスク実行が同じ進捗ストリーム形式を使うため共通化している。
 */
async function readNdjsonStream(res: Response, onEvent: (event: DownloadEvent) => void): Promise<void> {
  if (!res.ok || !res.body) {
    const text = await res.text().catch(() => res.statusText)
    throw new Error(text || `HTTP ${res.status}`)
  }

  // 1行のJSONが壊れていても(通信の乱れ等で稀に起こりうる)、その行だけを
  // 読み飛ばしてストリーム自体は継続する。以前は`JSON.parse`がここで例外を
  // 投げるとストリーム全体が「実行に失敗しました」表示に落ち、実際には
  // 継続しているダウンロードが失敗したかのように誤表示していた。
  const parseLine = (line: string) => {
    try {
      onEvent(JSON.parse(line) as DownloadEvent)
    } catch (e) {
      console.error('不正な進捗イベント行をスキップしました', line, e)
    }
  }

  const reader = res.body.getReader()
  const decoder = new TextDecoder()
  let buffer = ''
  for (;;) {
    const { value, done } = await reader.read()
    if (done) break
    buffer += decoder.decode(value, { stream: true })
    let newlineIndex: number
    while ((newlineIndex = buffer.indexOf('\n')) >= 0) {
      const line = buffer.slice(0, newlineIndex).trim()
      buffer = buffer.slice(newlineIndex + 1)
      if (line) parseLine(line)
    }
  }
  if (buffer.trim()) {
    parseLine(buffer.trim())
  }
}

export interface ListLibraryParams {
  dir: string
  /** タイトルの部分一致検索。 */
  q?: string
  /** タグの部分一致検索(複数指定時はAND条件)。 */
  tags?: string[]
  /** 取得元グループのホスト名(`listSites`が返す`host`)。 */
  sourceHost?: string | null
  /** ライブラリ直下のフォルダの名前(`sourceHost`とは同時に使えない)。 */
  folder?: string | null
  /** 未読/読書中/読了での絞り込み。`null`/未指定なら絞り込み無し。 */
  progress?: ReadStatus | null
  /** 作品種別での絞り込み。`null`/未指定なら全種別。 */
  kind?: WorkKind | null
  /** 取得元(`sourceHost`)の作品をまとめたフォルダの1つ(`LibraryGroup.key`)に絞る。 */
  group?: string | null
  sort: SortKey
  order: SortOrder
  offset: number
  limit: number
}

export function listLibrary(params: ListLibraryParams, signal?: AbortSignal): Promise<LibraryListResult> {
  const q = new URLSearchParams({
    dir: params.dir,
    sort: params.sort,
    order: params.order,
    offset: String(params.offset),
    limit: String(params.limit),
  })
  if (params.q) q.set('q', params.q)
  if (params.tags && params.tags.length > 0) q.set('tags', params.tags.join(','))
  if (params.sourceHost) q.set('source_host', params.sourceHost)
  if (params.folder) q.set('folder', params.folder)
  if (params.progress) q.set('progress', params.progress)
  if (params.kind) q.set('kind', params.kind)
  if (params.group != null) q.set('group', params.group)
  return apiFetch(`/api/library?${q.toString()}`, { signal }).then((res) => asJson<LibraryListResult>(res))
}

export interface ListLibraryGroupsParams {
  dir: string
  /** `folder`と、どちらか一方だけを指定する。 */
  sourceHost?: string | null
  folder?: string | null
  q?: string
  tags?: string[]
  kind?: WorkKind | null
}

/** 取得元を選んだときの一覧の「フォルダ」(クリエイター・作者ごとのまとまり)。 */
export function listLibraryGroups(params: ListLibraryGroupsParams, signal?: AbortSignal): Promise<LibraryGroupsResult> {
  const q = new URLSearchParams({ dir: params.dir })
  if (params.sourceHost) q.set('source_host', params.sourceHost)
  if (params.folder) q.set('folder', params.folder)
  if (params.q) q.set('q', params.q)
  if (params.tags && params.tags.length > 0) q.set('tags', params.tags.join(','))
  if (params.kind) q.set('kind', params.kind)
  return apiFetch(`/api/library/groups?${q.toString()}`, { signal }).then((res) => asJson<LibraryGroupsResult>(res))
}

/** タグ・取得元グループの絞り込みUI向けの候補一覧。一覧本体はページングで
 * 全件を保持しないため、こちらから別途取得する。 */
export function listLibraryFacets(dir: string, signal?: AbortSignal): Promise<LibraryFacets> {
  const params = new URLSearchParams({ dir })
  return apiFetch(`/api/library/facets?${params.toString()}`, { signal }).then((res) => asJson<LibraryFacets>(res))
}

/** タグの一致度(Jaccard係数)で作品同士を結んだ関連マップ。 */
export function getRelatedGraph(dir: string, signal?: AbortSignal): Promise<RelatedGraphResult> {
  const params = new URLSearchParams({ dir })
  return apiFetch(`/api/library/related-graph?${params.toString()}`, { signal }).then((res) =>
    asJson<RelatedGraphResult>(res),
  )
}

/** サーバー管理者が`FETCHTROVE_LIBRARY_ROOTS`で許可しているフォルダ一覧。
 * ライブラリのフォルダ指定欄をセレクトボックスにするために使う。 */
export function listLibraryRoots(): Promise<string[]> {
  return apiFetch('/api/library/roots').then((res) => asJson<string[]>(res))
}

/** 管理者専用の「一覧のDB更新」をバックグラウンドで開始する。202を返した
 * 時点ではまだ走査は完了しておらず、進捗は`getLibraryRescanProgress`を
 * ポーリングして追う。 */
export function rescanLibrary(dir: string): Promise<void> {
  return apiFetch('/api/admin/library/rescan', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ dir }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 一覧のDB更新の進捗スナップショットを取得する。一度も実行していなければ
 * `null`を返す。 */
export async function getLibraryRescanProgress(dir: string): Promise<LibraryRescanProgressSnapshot | null> {
  const res = await apiFetch(`/api/admin/library/rescan/progress?dir=${encodeURIComponent(dir)}`)
  if (res.status === 404) return null
  return asJson<LibraryRescanProgressSnapshot>(res)
}

export function setRating(path: string, rating: number): Promise<void> {
  return apiFetch('/api/library/rating', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ path, rating }),
  }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

export function getWork(path: string): Promise<WorkDetail> {
  return apiFetch(`/api/work?path=${encodeURIComponent(path)}`).then((res) => asJson<WorkDetail>(res))
}

export function getExternalLinks(path: string): Promise<ExternalLinks> {
  return apiFetch(`/api/work/external-links?path=${encodeURIComponent(path)}`).then((res) =>
    asJson<ExternalLinks>(res),
  )
}

export function getAttachments(path: string): Promise<Attachments> {
  return apiFetch(`/api/work/attachments?path=${encodeURIComponent(path)}`).then((res) => asJson<Attachments>(res))
}

export function downloadExternalLink(path: string, url: string): Promise<void> {
  return apiFetch('/api/work/external-links/download', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ path, url }),
  }).then(async (res) => {
    if (!res.ok) throw new Error((await res.text()) || res.statusText)
  })
}

export function getPendingExternalLinks(): Promise<PendingExternalLinks> {
  return apiFetch('/api/external-links/pending').then((res) => asJson<PendingExternalLinks>(res))
}

/** 複数の外部リンクをまとめてダウンロード待ちに追加する。`queued`は追加した件数、
 * `skipped`は既にダウンロード中・済みだった件数。 */
export function downloadExternalLinks(
  items: { path: string; url: string }[],
): Promise<{ queued: number; skipped: number }> {
  return apiFetch('/api/external-links/download', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ items }),
  }).then(async (res) => {
    if (!res.ok) throw new Error((await res.text()) || res.statusText)
    return (await res.json()) as { queued: number; skipped: number }
  })
}

/** 選んだ作品の外部リンク(`POST /api/external-links/download-works`の応答)。 */
export interface DownloadWorksExternalLinksResult {
  /** ダウンロード待ちに追加したリンクの件数。 */
  queued: number
  /** 既にダウンロード中・済みだったリンクの件数。 */
  skipped: number
  /** 外部リンクを1件も持っていなかった作品の数。 */
  worksWithoutLinks: number
  /** 作品ファイルを読めなかった作品の数。 */
  unreadableWorks: number
}

/** 選んだ作品(`paths`)の外部リンクを、まとめてダウンロード待ちに追加する。
 * どのリンクを落とすかはサーバーが作品ファイルから読む。 */
export function downloadWorksExternalLinks(paths: string[]): Promise<DownloadWorksExternalLinksResult> {
  return apiFetch('/api/external-links/download-works', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ paths }),
  }).then(async (res) => {
    if (!res.ok) throw new Error((await res.text()) || res.statusText)
    return (await res.json()) as DownloadWorksExternalLinksResult
  })
}

/** 外部リンクから保存したテキストファイルの中身(先頭`EXTERNAL_TEXT_MAX_BYTES`まで)。
 * `truncated`は、ファイルがそれより大きく、後ろを読んでいないこと。 */
export async function getExternalText(url: string): Promise<{ text: string; truncated: boolean }> {
  const res = await apiFetch(url, { headers: { range: `bytes=0-${EXTERNAL_TEXT_MAX_BYTES - 1}` } })
  if (!res.ok) throw new Error((await res.text()) || res.statusText)
  const bytes = new Uint8Array(await res.arrayBuffer())
  // 206なら`Content-Range: bytes 0-N/全体`の全体の大きさで判定する。
  const total = Number(res.headers.get('content-range')?.split('/')[1] ?? bytes.length)
  return { text: decodeText(bytes.subarray(0, EXTERNAL_TEXT_MAX_BYTES)), truncated: total > EXTERNAL_TEXT_MAX_BYTES }
}

export function getViewerSettings(path: string): Promise<ViewerSettings> {
  return apiFetch(`/api/work/viewer-settings?path=${encodeURIComponent(path)}`).then((res) =>
    asJson<ViewerSettings>(res),
  )
}

export function saveViewerSettings(path: string, settings: ViewerSettings): Promise<void> {
  return apiFetch('/api/work/viewer-settings', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ path, ...settings }),
  }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

export function listTasks(): Promise<ScrapeTask[]> {
  return apiFetch('/api/tasks').then((res) => asJson<ScrapeTask[]>(res))
}

export interface TaskInput {
  name: string
  url: string
  outputDir: string
  force: boolean
  /** 更新時のみ指定できる(新規作成は常に有効)。 */
  enabled?: boolean
  autoRun: boolean
  skipKnownListing: boolean
  usePageCache: boolean
  downloadExternalLinks: boolean
  intervalMinutes: number
}

export function createTask(input: TaskInput): Promise<ScrapeTask> {
  return apiFetch('/api/tasks', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(input),
  }).then((res) => asJson<ScrapeTask>(res))
}

/** タスクの一括作成で全件に共通するオプション(URL・タスク名以外)。 */
export type TaskOptions = Omit<TaskInput, 'name' | 'url'>

/** 一括作成したURLごとの結果(リクエストの`items`と同じ順)。 */
export type BulkCreateResult =
  | { status: 'created'; url: string; task: ScrapeTask }
  | { status: 'skipped'; url: string; reason: string }
  | { status: 'failed'; url: string; error: string }

/**
 * 複数のURLから、共通のオプションでタスクをまとめて作成する。一部のURLが
 * 不正でも他は作成され、URLごとの結果が返る。`name`を省略したURLはURL
 * そのものがタスク名になる。同じURLのタスクが既にあればスキップされる。
 */
export function createTasksBulk(items: { url: string; name?: string }[], options: TaskOptions): Promise<BulkCreateResult[]> {
  return apiFetch('/api/tasks/bulk', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ items, ...options }),
  })
    .then((res) => asJson<{ results: BulkCreateResult[] }>(res))
    .then(({ results }) => results)
}

export function updateTask(id: string, patch: Partial<TaskInput>): Promise<ScrapeTask> {
  return apiFetch(`/api/tasks/${encodeURIComponent(id)}`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(patch),
  }).then((res) => asJson<ScrapeTask>(res))
}

export function deleteTask(id: string): Promise<void> {
  return apiFetch(`/api/tasks/${encodeURIComponent(id)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

/**
 * 保存済みタスクを今すぐ実行する。ダウンロードと同じNDJSON進捗ストリームを
 * `onEvent` へ順次通知する。完了(`done`イベント受信 or ストリーム終了)で resolve する。
 */
export async function runTask(id: string, onEvent: (event: DownloadEvent) => void): Promise<void> {
  const res = await apiFetch(`/api/tasks/${encodeURIComponent(id)}/run`, { method: 'POST' })
  await readNdjsonStream(res, onEvent)
}

/**
 * 保存済みタスクの実行を開始だけして、完了を待たずに返る。進捗は
 * `taskEvents.ts`のWebSocketで追う。`runTask`のNDJSONストリームは完了まで
 * 接続を占有し、ブラウザの同一ホスト同時接続数(HTTP/1.1で6)を超えた分は
 * 送信すらされず待たされるため、多数のタスクを同時に実行する場合はこちらを使う。
 */
export async function startTask(id: string): Promise<void> {
  const res = await apiFetch(`/api/tasks/${encodeURIComponent(id)}/start`, { method: 'POST' })
  // 409 = 既に実行中(スケジューラ等)。呼び出し側はその進捗を追えばよいので成功扱い。
  if (!res.ok && res.status !== 409) {
    const text = await res.text().catch(() => res.statusText)
    throw new Error(text || `HTTP ${res.status}`)
  }
}

/**
 * 直近実行で失敗した項目1件(`url`)だけを再実行する。進捗の流儀は`runTask`と同じ。
 * 完了時、サーバー側でタスクの失敗項目一覧・件数が更新される。
 */
export async function retryTaskItem(id: string, url: string, onEvent: (event: DownloadEvent) => void): Promise<void> {
  const res = await apiFetch(`/api/tasks/${encodeURIComponent(id)}/retry-item`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ url }),
  })
  await readNdjsonStream(res, onEvent)
}

/**
 * URLを保存せずに1回だけ実行する(旧スクレイプ画面の代替)。`id`は
 * 呼び出し側が生成した、この実行を追跡するためだけの一時的な値
 * (サーバーはDBに何も残さない)。進捗の流儀は`runTask`と同じ。
 */
export async function runOnce(
  id: string,
  url: string,
  outputDir: string,
  force: boolean,
  downloadExternalLinks: boolean,
  onEvent: (event: DownloadEvent) => void,
): Promise<void> {
  const res = await apiFetch('/api/tasks/run-once', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ id, url, outputDir, force, downloadExternalLinks }),
  })
  await readNdjsonStream(res, onEvent)
}

/** 実行中タスクに中断を要求する。反映は次のアイテム境界まで遅れることがある。 */
export function cancelTask(id: string): Promise<void> {
  return apiFetch(`/api/tasks/${encodeURIComponent(id)}/cancel`, { method: 'POST' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

/**
 * 指定URLのページタイトル(`<title>`タグの内容)を取得する。タスク作成
 * フォームでタスク名を自動入力する用途。取得できなければ`null`(失敗時は例外)。
 */
export async function fetchPageTitle(url: string): Promise<string | null> {
  const res = await apiFetch(`/api/tasks/fetch-title?url=${encodeURIComponent(url)}`)
  const { title } = await asJson<{ title: string | null }>(res)
  return title
}

export function listFavorites(): Promise<SearchFavorite[]> {
  return apiFetch('/api/library/favorites').then((res) => asJson<SearchFavorite[]>(res))
}

export interface FavoriteInput {
  name: string
  dir: string
  titleQuery: string
  tagFilters: string[]
  sortKey: SortKey
  sortOrder: SortOrder
}

export function createFavorite(input: FavoriteInput): Promise<SearchFavorite> {
  return apiFetch('/api/library/favorites', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(input),
  }).then((res) => asJson<SearchFavorite>(res))
}

export function renameFavorite(id: string, name: string): Promise<SearchFavorite> {
  return apiFetch(`/api/library/favorites/${encodeURIComponent(id)}`, {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ name }),
  }).then((res) => asJson<SearchFavorite>(res))
}

export function deleteFavorite(id: string): Promise<void> {
  return apiFetch(`/api/library/favorites/${encodeURIComponent(id)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

export function listExcludedUrls(): Promise<ExcludedUrl[]> {
  return apiFetch('/api/excluded-urls').then((res) => asJson<ExcludedUrl[]>(res))
}

export interface ExcludeUrlInput {
  url: string
  reason?: string
}

export function excludeUrl(input: ExcludeUrlInput): Promise<ExcludedUrl> {
  return apiFetch('/api/excluded-urls', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(input),
  }).then((res) => asJson<ExcludedUrl>(res))
}

export function unexcludeUrl(url: string): Promise<void> {
  return apiFetch(`/api/excluded-urls?url=${encodeURIComponent(url)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

function batchResults(res: Response): Promise<BatchResult[]> {
  return asJson<{ results: BatchResult[] }>(res).then(({ results }) => results)
}

/** `dir`の下のシリーズ(名前の順)。 */
export function listSeries(dir: string): Promise<SeriesSummary[]> {
  const params = new URLSearchParams({ dir })
  return apiFetch(`/api/library/series?${params.toString()}`).then((res) => asJson<SeriesSummary[]>(res))
}

/** シリーズの作品(巻の順)。 */
export function listSeriesWorks(dir: string, name: string): Promise<WorkEntry[]> {
  const params = new URLSearchParams({ dir, name })
  return apiFetch(`/api/library/series/works?${params.toString()}`).then((res) => asJson<WorkEntry[]>(res))
}

/** 作品に今設定されているシリーズを、作品のファイルから読む。 */
export function lookupSeries(paths: string[]): Promise<WorkSeries[]> {
  return apiFetch('/api/library/series/lookup', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ paths }),
  }).then((res) => asJson<WorkSeries[]>(res))
}

/** 作品のシリーズ名と巻を設定する。`series`が空なら消す。 */
export function setSeries(series: string, works: { path: string; number: string }[]): Promise<BatchResult[]> {
  return apiFetch('/api/library/series', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ series, works }),
  }).then(batchResults)
}

/** 作品をゴミ箱へ移す。 */
export function trashWorks(paths: string[]): Promise<BatchResult[]> {
  return apiFetch('/api/library/trash', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ paths }),
  }).then(batchResults)
}

/** サイドバーに出す、ユーザーが作ったフォルダの名前(順序は決まっていない)。 */
export function listFolders(dir: string): Promise<string[]> {
  return apiFetch(`/api/library/folders?${new URLSearchParams({ dir }).toString()}`).then((res) => asJson<string[]>(res))
}

/** フォルダを作る。`adopt`なら、既にある同じ名前のフォルダを、中の作品ごとサイドバーに出す。 */
export async function createFolder(dir: string, name: string, adopt: boolean): Promise<CreateFolderResult> {
  const res = await apiFetch('/api/library/folders', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ dir, name, adopt }),
  })
  if (res.status === 409) return { status: 'exists', ...((await res.json()) as { name: string; listed: boolean }) }
  return { status: 'created', ...(await asJson<{ name: string }>(res)) }
}

/** フォルダの名前を変え、変えた後の名前を返す。中の作品の評価などは引き継がれる。 */
export function renameFolder(dir: string, name: string, newName: string): Promise<string> {
  return apiFetch('/api/library/folders', {
    method: 'PATCH',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ dir, name, newName }),
  })
    .then((res) => asJson<{ name: string }>(res))
    .then((body) => body.name)
}

/** フォルダをサイドバーから外す。フォルダと中の作品は残る。 */
export async function unlistFolder(dir: string, name: string): Promise<void> {
  const res = await apiFetch(`/api/library/folders?${new URLSearchParams({ dir, name }).toString()}`, { method: 'DELETE' })
  if (!res.ok) throw new ApiError((await res.text().catch(() => '')) || res.statusText, res.status)
}

/** 作品をフォルダへ移す(`null`なら、どのフォルダでもない通常の保存先)。 */
export function moveWorks(dir: string, folder: string | null, paths: string[]): Promise<MoveResult[]> {
  return apiFetch('/api/library/folders/move', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ dir, folder, paths }),
  })
    .then((res) => asJson<{ results: MoveResult[] }>(res))
    .then((body) => body.results)
}

export function listTrash(): Promise<TrashItem[]> {
  return apiFetch('/api/library/trash').then((res) => asJson<TrashItem[]>(res))
}

export function restoreTrash(ids: string[]): Promise<BatchResult[]> {
  return apiFetch('/api/library/trash/restore', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ ids }),
  }).then(batchResults)
}

/** ゴミ箱から完全に削除する。取り消せない。 */
export function purgeTrash(ids: string[]): Promise<BatchResult[]> {
  return apiFetch('/api/library/trash', {
    method: 'DELETE',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ ids }),
  }).then(batchResults)
}

/** ページを`order`(残すページの名前)の並びにし、含まれないページをゴミ箱へ移す。`version`と
 * `expected`は読み込んだ時点の作品の版とページ名の並びで、変わっていれば失敗する(409)。
 * 編集すると版もページ名も変わるため、続けて使うなら`getWork`で読み直す。 */
export function editWorkPages(
  path: string,
  version: string,
  expected: string[],
  order: string[],
): Promise<{ pageCount: number; thumbnailChanged: boolean }> {
  return apiFetch('/api/work/pages', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ path, version, expected, order }),
  }).then((res) => asJson<{ pageCount: number; thumbnailChanged: boolean }>(res))
}

export function listBlockedUrls(): Promise<BlockedUrl[]> {
  return apiFetch('/api/library/blocked-urls').then((res) => asJson<BlockedUrl[]>(res))
}

/** ブロックを解除する。既に解除されていても(404)成功とする。 */
export function unblockUrl(url: string): Promise<void> {
  return apiFetch(`/api/library/blocked-urls?url=${encodeURIComponent(url)}`, { method: 'DELETE' }).then(async (res) => {
    if (!res.ok && res.status !== 404) throw new Error((await res.text()) || `HTTP ${res.status}`)
  })
}

export function listUsers(): Promise<ManagedUser[]> {
  return apiFetch('/api/admin/users').then((res) => asJson<ManagedUser[]>(res))
}

export function createUser(username: string, password: string, isAdmin: boolean): Promise<ManagedUser> {
  return apiFetch('/api/admin/users', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username, password, isAdmin }),
  }).then((res) => asJson<ManagedUser>(res))
}

export function deleteUser(id: string): Promise<void> {
  return apiFetch(`/api/admin/users/${encodeURIComponent(id)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export function resetUserPassword(id: string, newPassword: string): Promise<void> {
  return apiFetch(`/api/admin/users/${encodeURIComponent(id)}/password`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ newPassword }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export function setUserIsAdmin(id: string, isAdmin: boolean): Promise<void> {
  return apiFetch(`/api/admin/users/${encodeURIComponent(id)}/admin`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ isAdmin }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export function impersonateUser(id: string): Promise<CurrentUser> {
  return apiFetch(`/api/admin/users/${encodeURIComponent(id)}/impersonate`, { method: 'POST' }).then((res) =>
    asJson<CurrentUser>(res),
  )
}

export function stopImpersonating(): Promise<CurrentUser> {
  return apiFetch('/api/auth/stop-impersonate', { method: 'POST' }).then((res) => asJson<CurrentUser>(res))
}

export function setUserPermissions(id: string, permissions: Permission[]): Promise<void> {
  return apiFetch(`/api/admin/users/${encodeURIComponent(id)}/permissions`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ permissions }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export function listInvites(): Promise<Invite[]> {
  return apiFetch('/api/admin/invites').then((res) => asJson<Invite[]>(res))
}

export function createInvite(isAdmin: boolean): Promise<Invite> {
  return apiFetch('/api/admin/invites', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ isAdmin }),
  }).then((res) => asJson<Invite>(res))
}

export function deleteInvite(token: string): Promise<void> {
  return apiFetch(`/api/admin/invites/${encodeURIComponent(token)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) throw new Error(res.statusText)
  })
}

/** サーバーログの末尾`lines`行を取得する(既定500、最大5000)。 */
export function getLogs(lines?: number): Promise<string[]> {
  const query = lines ? `?lines=${lines}` : ''
  return apiFetch(`/api/admin/logs${query}`).then((res) => asJson<string[]>(res))
}

/** 招待URL(`/setup/{token}`)が有効かどうかと、その先で作られるのが管理者
 * アカウントかどうかを取得する。未ログインの状態からも叩けるエンドポイント。 */
export function getSetupInfo(token: string): Promise<{ isAdmin: boolean }> {
  return apiFetch(`/api/setup/${encodeURIComponent(token)}`).then((res) => asJson<{ isAdmin: boolean }>(res))
}

/** 招待URLでユーザー名/パスワードを設定してアカウントを作成し、
 * そのままログインする。 */
export function completeSetup(token: string, username: string, password: string): Promise<CurrentUser> {
  return apiFetch(`/api/setup/${encodeURIComponent(token)}`, {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ username, password }),
  }).then((res) => asJson<CurrentUser>(res))
}

/** ロード済みプラグインが対応するサイトの一覧(サイドバーの取得元メニュー用)。
 * 作品一覧の索引を引かないため、ライブラリのスキャンを待たずに取れる。 */
export function listSites(): Promise<SourceGroup[]> {
  return apiFetch('/api/sites').then((res) => asJson<SourceGroup[]>(res))
}

/** サーバー側のビルドバージョン(設定画面に表示する)。 */
export function getVersion(): Promise<BuildVersion> {
  return apiFetch('/api/version').then((res) => asJson<BuildVersion>(res))
}

/** サーバー全体の運用設定(要管理者権限)。 */
export function getAppSettings(): Promise<AppSettings> {
  return apiFetch('/api/admin/settings').then((res) => asJson<AppSettings>(res))
}

export function updateAppSettings(settings: UpdateAppSettings): Promise<void> {
  return apiFetch('/api/admin/settings', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify(settings),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 外部ツール(yt-dlp・ffmpeg)の状態と直近の導入ジョブ(要管理者権限)。 */
export function getTools(): Promise<ToolsState> {
  return apiFetch('/api/admin/tools').then((res) => asJson<ToolsState>(res))
}

/** 最新版の自動導入(導入済みなら更新)を開始する。進捗は`getTools`で追う。 */
export function installTool(id: ToolId): Promise<void> {
  return apiFetch(`/api/admin/tools/${id}/install`, { method: 'POST' }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 自動導入したツールを削除する。 */
export function uninstallTool(id: ToolId): Promise<void> {
  return apiFetch(`/api/admin/tools/${id}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** yt-dlpで取得する動画の画質の上限を保存する(`null`なら上限なし)。 */
export function updateYtDlpSettings(maxHeight: number | null): Promise<void> {
  return apiFetch('/api/admin/tools/settings', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ maxHeight }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** ログインが必要な動画のために、yt-dlpへ渡すcookies.txtを登録する(上書き)。 */
export function putYtDlpCookies(content: string): Promise<void> {
  return apiFetch('/api/admin/tools/cookies', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ content }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 登録したcookies.txtを削除する。 */
export function deleteYtDlpCookies(): Promise<void> {
  return apiFetch('/api/admin/tools/cookies', { method: 'DELETE' }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** ロード済みプラグインと、それぞれの設定(要管理者権限)。 */
export function getPlugins(): Promise<PluginsState> {
  return apiFetch('/api/admin/plugins').then((res) => asJson<PluginsState>(res))
}

/** 別の導入元の同じ名前のプラグインがあるため、確認無しでは導入しなかった。 */
export class PluginConflictError extends Error {}

async function asInstalledPlugin(res: Response): Promise<InstalledPlugin> {
  if (res.status === 409) throw new PluginConflictError(await res.text())
  return asJson<InstalledPlugin>(res)
}

/** GitHubのリポジトリの最新のリリースから導入できるもの。 */
export function getPluginRelease(repo: string): Promise<PluginRelease> {
  return apiFetch(`/api/admin/plugin-releases?${new URLSearchParams({ repo })}`).then((res) =>
    asJson<PluginRelease>(res),
  )
}

/**
 * GitHubのリポジトリの最新のリリースからプラグインを導入する(導入済みなら更新)。
 * `asset`は導入するファイル名で、リリースに1つしか無ければ`null`でもよい。
 */
export function installPlugin(repo: string, asset: string | null, replace: boolean): Promise<InstalledPlugin> {
  return apiFetch('/api/admin/plugin-installs', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ repo, asset, replace }),
  }).then(asInstalledPlugin)
}

/** `.wasm`ファイルからプラグインを追加する。 */
export function uploadPlugin(file: File, replace: boolean): Promise<InstalledPlugin> {
  return apiFetch(`/api/admin/plugin-uploads?replace=${replace}`, {
    method: 'POST',
    headers: { 'content-type': 'application/wasm' },
    body: file,
  }).then(asInstalledPlugin)
}

/** 画面から導入したプラグインを削除する。 */
export function uninstallPlugin(name: string): Promise<void> {
  return apiFetch(`/api/admin/plugins/${encodeURIComponent(name)}`, { method: 'DELETE' }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 非公開のリポジトリから導入するための、GitHubのアクセストークンを登録する(`null`なら削除)。 */
export function updateGithubToken(token: string | null): Promise<void> {
  return apiFetch('/api/admin/plugin-github-token', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ token }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** プラグインの保存先フォルダのテンプレートを保存する(`null`なら既定値を使う)。 */
export function updatePluginSettings(name: string, folderTemplate: string | null): Promise<void> {
  return apiFetch(`/api/admin/plugins/${encodeURIComponent(name)}`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ folderTemplate }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** プラグインの、一覧で作品をフォルダにまとめる方法を保存する(`null`ならプラグインの宣言に従う)。 */
export function updateLibraryGrouping(name: string, libraryGrouping: LibraryGroupingSetting | null): Promise<void> {
  return apiFetch(`/api/admin/plugins/${encodeURIComponent(name)}/library-grouping`, {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ libraryGrouping }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** 保存先フォルダのテンプレートの既定値を保存する(`null`なら組み込みの既定値に戻す)。 */
export function updateDefaultFolderTemplate(folderTemplate: string | null): Promise<void> {
  return apiFetch('/api/admin/folder-template', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ folderTemplate }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

/** ドメイン別の通信設定(要管理者権限)。 */
export function getDomainRules(): Promise<DomainRule[]> {
  return apiFetch('/api/admin/domain-settings')
    .then((res) => asJson<{ rules: DomainRule[] }>(res))
    .then((body) => body.rules)
}

/** ドメイン別の通信設定を丸ごと入れ替える。 */
export function updateDomainRules(rules: DomainRule[]): Promise<void> {
  return apiFetch('/api/admin/domain-settings', {
    method: 'PUT',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ rules }),
  }).then((res) => {
    if (!res.ok) return res.text().then((t) => Promise.reject(new Error(t || res.statusText)))
  })
}

export interface ImportWorkRequest {
  dir: string
  title?: string
  author?: string
  tags: string[]
  description?: string
  sourceUrl?: string
  kind?: WorkKind
  /** 保存先にする、ライブラリ直下のフォルダの名前。 */
  folder?: string
}

/** 手元のファイルを1つの作品として保存する。 */
export function importWork(
  work: ImportWorkRequest,
  files: File[],
  /** 動画だけの作品のサムネイルにする画像。 */
  thumbnail: Blob | null,
  onProgress: (ratio: number) => void,
  signal: AbortSignal,
): Promise<{ path: string }> {
  // サーバーは作品の情報を先に受け取ってから、ファイルを保存先へ書き出す。
  const form = new FormData()
  form.append('work', JSON.stringify(work))
  if (thumbnail) form.append('thumbnail', thumbnail)
  for (const file of files) form.append('file', file, file.name)

  return sendForm('/api/library/imports', form, onProgress, signal)
}

export interface AppendedFiles {
  /** 足した後の総ページ数。 */
  pageCount: number
  addedPages: number
  addedAttachments: number
  thumbnailChanged: boolean
}

/** 保存済みの作品の末尾に、`files`をページ・添付ファイルとして足す。 */
export function appendToWork(
  path: string,
  files: File[],
  /** 同じ保存をやり直すときは同じものを渡すと、重ねて足されない。 */
  requestId: string,
  onProgress: (ratio: number) => void,
  signal: AbortSignal,
): Promise<AppendedFiles> {
  const form = new FormData()
  form.append('path', path)
  form.append('requestId', requestId)
  for (const file of files) form.append('file', file, file.name)
  return sendForm('/api/work/pages', form, onProgress, signal)
}

/**
 * `fetch`では送信の進み具合が分からないため、`XMLHttpRequest`で送る。`onProgress`には
 * 送信済みの割合(0〜1)を渡す。
 */
function sendForm<T>(
  url: string,
  form: FormData,
  onProgress: (ratio: number) => void,
  signal: AbortSignal,
): Promise<T> {
  return new Promise((resolve, reject) => {
    const xhr = new XMLHttpRequest()
    xhr.open('POST', url)
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable) onProgress(e.loaded / e.total)
    }
    xhr.onload = () => {
      if (xhr.status === 401) unauthorizedHandler?.()
      if (xhr.status >= 200 && xhr.status < 300) resolve(JSON.parse(xhr.responseText) as T)
      else reject(new Error(xhr.responseText || `HTTP ${xhr.status}`))
    }
    xhr.onerror = () => reject(new Error('サーバーに送信できませんでした'))
    xhr.onabort = () => reject(new Error('中止しました'))
    signal.addEventListener('abort', () => xhr.abort(), { once: true })
    xhr.send(form)
  })
}
