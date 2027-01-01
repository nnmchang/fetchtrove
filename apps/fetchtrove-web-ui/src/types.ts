/** 表示テーマ。localStorageではなくアカウントに紐づけて保存する
 * (themeManager.ts参照)。 */
export type Theme = 'light' | 'dark'

/** 機能ごとのON/OFF権限のキー。`isAdmin`とは独立(is_adminのユーザーは
 * 常に全権限を持つ特別扱いで、この一覧にも全件含まれる)。 */
export type Permission =
  | 'tasks'
  | 'personal_library'
  | 'api_access'
  | 'admin_library'
  | 'admin_logs'
  | 'admin_settings'
  | 'admin_users'

export const ALL_PERMISSIONS: Permission[] = [
  'tasks',
  'personal_library',
  'api_access',
  'admin_library',
  'admin_logs',
  'admin_settings',
  'admin_users',
]

export const PERMISSION_LABELS: Record<Permission, string> = {
  tasks: 'タスク(収集の作成・実行)・作品の追加',
  personal_library: '保存した検索・評価・ビューア設定',
  api_access: 'APIトークン・OPDS',
  admin_library: 'ライブラリ再スキャン',
  admin_logs: 'ログ閲覧',
  admin_settings: 'サーバー設定',
  admin_users: 'ユーザー管理',
}

/** 代理ログイン中の場合の、元の管理者情報。 */
export interface ImpersonatorInfo {
  id: string
  username: string
}

/** ログイン中のユーザー(`/api/auth/me`, `/api/auth/login`のレスポンス)。 */
export interface CurrentUser {
  id: string
  username: string
  isAdmin: boolean
  mustChangePassword: boolean
  theme: Theme
  /** 実効権限(isAdmin込み)。 */
  permissions: Permission[]
  /** 管理者による代理ログイン中の場合、元の管理者の情報。 */
  impersonatedBy: ImpersonatorInfo | null
}

/** ログイン画面に出すSSOの情報(`/api/auth/sso`)。 */
export interface SsoInfo {
  enabled: boolean
  displayName: string
}

/** 自分のアカウントの、SSOとの連携の状態(`/api/account/sso`)。 */
export interface AccountSso extends SsoInfo {
  linked: boolean
  linkedName: string | null
}

/** SSOの設定(`/api/admin/sso`)。クライアントシークレットの値は返らない。 */
export interface SsoSettings extends SsoInfo {
  issuer: string
  clientId: string
  hasClientSecret: boolean
  autoCreate: boolean
}

export type UpdateSsoSettings = Omit<SsoSettings, 'hasClientSecret'> & { clientSecret?: string }

/** 管理者向けユーザー一覧(`/api/admin/users`)に載る1アカウント分。 */
export interface ManagedUser {
  id: string
  username: string
  isAdmin: boolean
  mustChangePassword: boolean
  createdAt: number
  /** 実効権限(isAdmin込み)。 */
  permissions: Permission[]
}

/** アカウント作成用の使い捨てURL(`/api/admin/invites`)。 */
export interface Invite {
  token: string
  isAdmin: boolean
  createdAt: number
  expiresAt: number
}

/** 外部からAPI操作する際に使うアクセストークンの一覧表示用(トークン
 * 本体は発行直後にしか取得できないため含まれない)。 */
export interface ApiToken {
  id: string
  name: string
  createdAt: number
  lastUsedAt: number | null
}

/** 発行直後のレスポンスのみ、トークン本体を含む。 */
export interface CreatedApiToken extends ApiToken {
  token: string
}

/** サーバー側のビルドバージョン情報(`GET /api/version`)。複数端末に
 * 配布した際、どのビルドが動いているかを設定画面で確認するために使う。 */
export interface BuildVersion {
  version: string
  gitHash: string
}

/** 画面から設定したプロキシ(`GET /api/admin/settings`)。パスワード自体は返らない。 */
export interface ProxySettings {
  /** `scheme://[user@]host:port`(パスワードは含まない)。複数あればリクエストごとに使い分ける。
   * 未設定なら空。 */
  urls: string[]
  /** 共通のユーザー名(URLにユーザー名が無いプロキシに使う)。 */
  username: string | null
  /** パスワード(全プロキシ共通)が保存されているか。 */
  hasPassword: boolean
  /** プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式)。 */
  noProxy: string | null
  /** 同時実行数の上限をプロキシごとに数えるか(`false`ならホスト全体の合計)。 */
  perProxyConcurrency: boolean
}

/** WebShareから取得するプロキシ(`GET /api/admin/settings`)。APIキー自体は返らない。 */
export interface WebshareSettings {
  /** APIキーが保存されているか(=WebShareを使っているか)。 */
  hasApiKey: boolean
  /** 最後に取得したプロキシの数。 */
  proxyCount: number
  /** 最後に取得した日時(RFC 3339)。 */
  fetchedAt: string | null
}

/** サーバー全体の運用設定(`GET /api/admin/settings`、要管理者権限)。
 * 対象サイトへの負荷や外部通信の経路を左右するため管理者のみ変更できる。 */
export interface AppSettings {
  /** 同一ドメインへのダウンロードリクエストの最小間隔(ミリ秒)。
   * `0`はスロットル無効化を意味する。プロキシが複数あれば、プロキシごとの間隔。 */
  minIntervalMs: number
  /** 一覧のページを先読みする数の上限(`1`なら先読みしない)。実際の先読み数は、
   * これとそのサイトに使えるプロキシの数の小さい方。 */
  listingPrefetch: number
  /** `listingPrefetch`に設定できる最大値。 */
  maxListingPrefetch: number
  /** 全サイト合計の同時リクエスト数の上限。プロキシを増やしても、受信した本文を
   * 書き出すディスクや回線が追いつく範囲に抑えるためのもの。 */
  maxRequests: number
  /** `maxRequests`に設定できる最大値。 */
  maxMaxRequests: number
  /** 画面から設定したプロキシ。 */
  proxy: ProxySettings
  /** WebShareから取得するプロキシ。 */
  webshare: WebshareSettings
  /** 実際に使われているプロキシ(認証情報は伏せてある)。画面の設定とWebShare、無ければ環境変数
   * `FETCHTROVE_PROXY`。どれも無ければ空。 */
  effectiveProxies: string[]
  /** 環境変数`FETCHTROVE_PROXY`で指定されているプロキシ(認証情報は伏せてある)。
   * 画面の設定・WebShareがあればそちらが優先される。 */
  envProxies: string[]
  /** 外部リンク(Mega等)のダウンロードに使うデブリッドサービス。 */
  debrid: DebridSettings
}

export type DebridService = 'alldebrid' | 'realdebrid'

export interface DebridSettings {
  /** 未設定なら`null`。 */
  service: DebridService | null
  /** APIキーが保存されているか(キー自体は返らない)。 */
  hasApiKey: boolean
}

/** デブリッドサービスの設定の変更(`PUT /api/admin/settings`の`debrid`)。 */
export interface UpdateDebrid {
  /** 空・`null`なら使わない(APIキーも消える)。 */
  service: DebridService | null
  /** 空・未指定なら保存済みのキーを維持する。 */
  apiKey?: string
}

/** プロキシ設定の変更(`PUT /api/admin/settings`の`proxy`)。 */
export interface UpdateProxy {
  /** 1行1つ(カンマ区切りも可)。`host:port`やWebShareのダウンロード形式`host:port:user:pass`も
   * 使える。空ならプロキシを使わない(ユーザー名・パスワードも消える)。 */
  urls: string[]
  username: string | null
  /** 省略なら保存済みのパスワードを維持、空文字なら削除、それ以外なら設定する。 */
  password?: string
  noProxy: string | null
  /** 省略なら今の設定を維持する。 */
  perProxyConcurrency?: boolean
}

/** WebShareの設定の変更(`PUT /api/admin/settings`の`webshare`)。保存するとその場で一覧を取得する。 */
export interface UpdateWebshare {
  /** `false`なら使わない(APIキーと取得済みの一覧も消える)。`true`なら一覧を取得し直す。 */
  enabled: boolean
  /** 空・省略なら保存済みのキーを使う。 */
  apiKey?: string
}

/** 外部ツールの識別子。 */
export type ToolId = 'yt-dlp' | 'ffmpeg'

/** 外部ツール1つ分の状態(`GET /api/admin/tools`)。 */
export interface ToolStatus {
  id: ToolId
  /** 実行ファイルが見つかり、起動してバージョンを取得できたか。 */
  installed: boolean
  version: string | null
  /** 見つかったが起動できない場合などの理由。 */
  error: string | null
  path: string | null
  /** `env`(環境変数で指定)/`managed`(自動導入)。見つからなければ`null`。 */
  source: 'env' | 'managed' | null
  /** 場所を指定できる環境変数の名前。 */
  envVar: string
  /** この環境で自動導入できるか(環境変数で指定されている場合は`false`)。 */
  autoInstall: boolean
}

/** 直近の自動導入ジョブ。完了後も次のジョブまで最終状態が残る。 */
export interface ToolJob {
  tool: ToolId
  message: string
  doneBytes: number
  totalBytes: number | null
  running: boolean
  error: string | null
  version: string | null
}

/** yt-dlpでの取得の設定。 */
export interface YtDlpSettings {
  /** 画質の上限(縦のピクセル数)。`null`なら上限なし(最高画質)。 */
  maxHeight: number | null
  /** ログイン用のcookies.txtが登録されているか(内容は返らない)。 */
  hasCookies: boolean
}

export interface ToolsState {
  tools: ToolStatus[]
  job: ToolJob | null
  settings: YtDlpSettings
}

/** ロード済みプラグイン1つ分(`GET /api/admin/plugins`)。 */
export interface PluginInfo {
  name: string
  /** 対応するドメインのパターン(`*`は他に担当が無いすべてのサイト)。 */
  domains: string[]
  /** 保存先フォルダのテンプレート。`null`なら既定値を使う。 */
  folderTemplate: string | null
  /** プラグインが宣言したクリエイターのページのパスのパターン(`/<階層>/user/<階層>`の
   * ように、`/`区切りの各階層に固定の文字か`*`を書いたもの)。
   * `null`ならクリエイター別にはまとめられない。 */
  creatorPage: string | null
  /** 一覧で作品をフォルダにまとめる方法。`null`ならプラグインの宣言に従う
   * (`creatorPage`があればクリエイター別、無ければまとめない)。 */
  libraryGrouping: LibraryGroupingSetting | null
  /** 画面から導入したものか(`false`なら本体に同梱)。 */
  installed: boolean
  /** 導入元のGitHubリポジトリ(`owner/name`)。同梱のもの・ファイルから追加したものは`null`。 */
  repo: string | null
  /** 導入した版(リリースのタグ)。 */
  version: string | null
  /** 導入元のリリースでのファイル名(分かる場合)。更新するときに渡す。 */
  asset: string | null
}

/** 読み込めなかったプラグイン。 */
export interface PluginLoadError {
  path: string
  message: string
  /** 画面から導入したものなら、その名前(削除・更新できる)。 */
  installedName: string | null
  repo: string | null
  asset: string | null
}

/** リポジトリの最新のリリースと、そこから導入できる`.wasm`のファイル名(1つ以上)。 */
export interface PluginRelease {
  version: string
  assets: string[]
}

export interface InstalledPlugin {
  name: string
  version: string | null
}

/** 取得元を選んだときに、一覧で作品をフォルダにまとめる方法。
 * `creator`は配信元のサービスが違えば別のフォルダ、`author`は同じ作者名なら1つのフォルダ。 */
export type LibraryGroupingSetting = 'none' | 'creator' | 'author'

/** 保存先フォルダのテンプレートに`{name}`(`<name>`でもよい)と書ける変数。 */
export interface FolderTemplateVariable {
  name: string
  description: string
}

export interface PluginsState {
  plugins: PluginInfo[]
  /** 保存先フォルダのテンプレートの既定値(プラグインに設定が無いときに使う)。 */
  defaultFolderTemplate: string
  /** 既定値を画面から変更していないときの値。 */
  builtinFolderTemplate: string
  folderTemplateVariables: FolderTemplateVariable[]
  loadErrors: PluginLoadError[]
  /** GitHubのアクセストークンが登録されているか(トークン自体は返らない)。 */
  hasGithubToken: boolean
}

/** ドメイン別の通信設定の1件(`GET`/`PUT /api/admin/domain-settings`)。 */
export interface DomainRule {
  /** `example.com`はサブドメインを含み、`*.example.com`はサブドメインのみ、`*`は全ホスト。 */
  pattern: string
  /** リクエストの最小間隔(ミリ秒)。`null`なら全体の設定に従う。 */
  minIntervalMs: number | null
  /** 同時リクエスト数の上限。`null`なら指定しない。 */
  concurrency: number | null
}

/** `PUT /api/admin/settings`。指定した項目だけを変更する(部分更新)。 */
export interface UpdateAppSettings {
  minIntervalMs?: number
  listingPrefetch?: number
  maxRequests?: number
  proxy?: UpdateProxy
  webshare?: UpdateWebshare
  debrid?: UpdateDebrid
}

/** 外部リンクのダウンロード状況。一度も試していなければ`null`。 */
export type ExternalDownloadStatus = 'queued' | 'running' | 'done' | 'failed'

export interface ExternalLink {
  url: string
  /** リンク先のサービスのホスト名(表示用)。 */
  host: string
  status: ExternalDownloadStatus | null
  fileName: string | null
  fileSize: number | null
  error: string | null
  receivedBytes: number | null
  totalBytes: number | null
  /** 保存したファイルを取得するURL(完了時)。 */
  fileUrl: string | null
  /** 保存したもののうち、画面で表示できる画像・動画・テキスト(完了時。それ以外は空)。
   * 作品のページには混ぜず、「外部コンテンツ」の枠の中に表示する。 */
  media: ExternalMedia[]
}

/** 外部リンクから保存した画像・動画・テキストの1つ。 */
export interface ExternalMedia {
  url: string
  /** 保存したフォルダからの相対パス(表示用)。 */
  name: string
  isWide: boolean
  isVideo: boolean
  /** テキストファイル(説明書き等)なら`true`。中身を読んでそのまま表示する。 */
  isText: boolean
}

/** 作品の添付ファイル(`<作品名>.files/`に置いた、投稿に付いていたzip・mp3等)の1つ。 */
export interface Attachment {
  name: string
  size: number
  /** ファイル本体を保存するURL。 */
  fileUrl: string
  /** 画面で表示できる画像・動画・テキスト。zipならその中身、ファイル自体が
   * 画像・動画・テキストならそれ自体。それ以外は空。 */
  media: ExternalMedia[]
}

/** 作品の添付ファイル(`GET /api/work/attachments`)。 */
export interface Attachments {
  files: Attachment[]
}

/** 作品の外部リンク(`GET /api/work/external-links`)。 */
export interface ExternalLinks {
  /** デブリッドサービスが設定されているか(`false`ならダウンロードできない)。 */
  configured: boolean
  links: ExternalLink[]
}

/** まだダウンロードを終えていない外部リンク1件(`GET /api/external-links/pending`の要素)。 */
export interface PendingExternalLink {
  /** 作品のパス(`/api/work`の`path`と同じ)。 */
  path: string
  title: string
  url: string
  host: string
  /** 完了したものは含まれない。 */
  status: Exclude<ExternalDownloadStatus, 'done'> | null
  error: string | null
  receivedBytes: number | null
  totalBytes: number | null
}

/** ライブラリ全体の未ダウンロードの外部リンク(`GET /api/external-links/pending`)。 */
export interface PendingExternalLinks {
  configured: boolean
  links: PendingExternalLink[]
}

export interface WorkEntry {
  path: string
  title: string
  author: string | null
  tags: string[]
  pageCount: number
  thumbnailUrl: string | null
  /** 0は未評価、1〜5がユーザーの付けた評価。 */
  rating: number
  /** cbzファイルのmtime(unix秒)。「最近追加」の判定に使う近似値。 */
  addedAt: number
  /** 取得元グループ名(取得元ドメインの表示名)。取得元URLの情報が
   * 無いcbz(他ツール製・手動配置など)では`null`。 */
  sourceGroup: string | null
  /** 作品種別(cbzの`ComicInfo.xml`の`<Format>`)。 */
  kind: WorkKind
  /** 概要文(cbzの`ComicInfo.xml`の`<Summary>`)。一覧カード表示用に
   * サーバー側で一定文字数を超える分は切り詰め済み(全文はビューア詳細
   * `WorkDetail.description`から得る)。無ければ`null`。 */
  description: string | null
  /** 取得元での掲載日時(タイムゾーン付きの日時、または日付だけ)。分からない作品は`null`。
   * 表示は`formatPublishedAt`で整える。 */
  publishedAt: string | null
  /** 最後に開いていたページ(1始まり)。一度も開いていなければ`null`。 */
  lastReadPage: number | null
  /** 最終ページまで読み終えた日時(unix秒)。`null`なら未読了。 */
  completedAt: number | null
  /** 取得元でのクリエイターのページ(`https://creators.example/alpha/user/123`)。取得元の
   * プラグインがクリエイターのページを宣言していなければ`null`。 */
  creatorUrl: string | null
  /** シリーズ名。無いか、サーバーがまだ読み取っていなければ`null`。 */
  series: string | null
  /** シリーズの中での巻(`3.5`や`上`もある)。 */
  seriesNumber: string | null
}

/** シリーズの一覧の1件(`GET /api/library/series`)。 */
export interface SeriesSummary {
  name: string
  count: number
  thumbnailUrl: string | null
}

/** 作品に今設定されているシリーズ(`POST /api/library/series/lookup`)。 */
export interface WorkSeries {
  path: string
  title: string
  series: string | null
  number: string | null
  /** 読めなかった理由。読めたら`null`。 */
  error: string | null
}

/** 作品種別。漫画以外(イラスト投稿など)を区別する。 */
export type WorkKind = 'manga' | 'illustration' | 'video'

export interface WorkPageRef {
  index: number
  /** 作品の中でのファイル名。ページの編集(`editWorkPages`)で、どのページかを表す。 */
  name: string
  url: string
  /** 横幅が高さより大きいページなら`true`。サーバー側で画像ヘッダーだけ
   * 読んで判定済み(見開き自動判定用にフル解像度画像を先読みしなくて済む)。 */
  isWide: boolean
  /** 動画ページなら`true`。`<img>`ではなく
   * `<video>`で描画する。 */
  isVideo: boolean
}

export interface WorkDetail {
  /** 作品の版。編集すると変わる。古い画面からの編集を断るため、`editWorkPages`に渡す。 */
  version: string
  title: string
  author: string | null
  /** 概要文(cbzの`ComicInfo.xml`の`<Summary>`)。無ければ`null`。 */
  description: string | null
  /** 取得元での掲載日時(タイムゾーン付きの日時、または日付だけ)。無ければ`null`。 */
  publishedAt: string | null
  tags: string[]
  /** 作品種別。`illustration`ならページ送りではなくギャラリー表示のビューアを使う。 */
  kind: WorkKind
  /** 一覧でこの作品が属する作者・クリエイターのフォルダ。取得元をフォルダにまとめない・
   * 作者やクリエイターが分からなければ`null`。 */
  libraryFolder: LibraryFolder | null
  pages: WorkPageRef[]
}

/** ゴミ箱にある作品・ページ(`GET /api/library/trash`)。 */
export interface TrashItem {
  id: string
  kind: 'work' | 'page'
  title: string
  /** 削除する前のパス(ページなら、そのページがあった作品のパス)。 */
  originalPath: string
  /** ページの元の位置(0始まり)。作品なら`null`。 */
  position: number | null
  bytes: number
  /** 削除した日時(unix秒)。 */
  deletedAt: number
  /** 削除したユーザー。分からなければ`null`。 */
  deletedBy: string | null
  /** ページのあった作品もゴミ箱にあり、先に作品を復元する必要があるなら`true`。 */
  waitsForWork: boolean
}

/** 削除した作品の取得元で、タスクが再びダウンロードしないURL(`GET /api/library/blocked-urls`)。 */
export interface BlockedUrl {
  url: string
  title: string
  /** ブロックした日時(unix秒)。 */
  createdAt: number
}

/** まとめて処理したときの1件ごとの結果。並びはリクエストと同じとは限らないので、`key`で対応付ける。 */
/** 作品をフォルダへ移した、1件ごとの結果。 */
export interface MoveResult {
  /** 移す前のパス。 */
  key: string
  /** 移した後のパス。失敗なら`null`。 */
  path: string | null
  /** 失敗した理由。成功なら`null`。 */
  error: string | null
}

/** フォルダを作った結果。`name`はディスク上の名前。 */
export type CreateFolderResult =
  | { status: 'created'; name: string }
  /** 同じ名前のフォルダが既にある。`listed`なら、もうサイドバーに出ている。 */
  | { status: 'exists'; name: string; listed: boolean }

export interface BatchResult {
  /** リクエストで指定したパスかID。 */
  key: string
  /** 失敗した理由。成功なら`null`。 */
  error: string | null
}

/** 作品が一覧で属するフォルダ(取得元と、その中の作者・クリエイターのフォルダ)。 */
export interface LibraryFolder {
  source: SourceGroup
  /** `GET /api/library`の`group`に渡す値。 */
  key: string
}

export type SpreadMode = 'single' | 'spread' | 'auto'
export type RailPos = 'side' | 'bottom'

export interface ViewerSettings {
  spreadMode: SpreadMode
  railPos: RailPos
  rtl: boolean
  coverAlone: boolean
  railCollapsed: boolean
  /** 最後に開いていたページ(1始まり)。一度も開いていなければ`null`。 */
  lastReadPage: number | null
  /** 最終ページまで読み終えた日時(unix秒)。`null`なら未読了。 */
  completedAt: number | null
}

export type DownloadEvent =
  | { type: 'started' }
  | { type: 'message'; message: string }
  | { type: 'search_total'; total: number }
  | { type: 'search_progress'; delta: number }
  | { type: 'items_total'; total: number }
  | { type: 'total'; total: number }
  | { type: 'progress'; delta: number }
  | { type: 'bytes_progress'; bytes: number }
  | { type: 'item_succeeded'; title: string; path: string }
  | { type: 'item_skipped'; title: string; path: string }
  /** 除外URL(`excluded_urls`)に該当したためダウンロードを試みずスキップした。
   * `item_skipped`(=既にダウンロード済み)とは意味が異なる。 */
  | { type: 'item_excluded'; title: string; url: string }
  /** 取得元に作品としての中身が元々無い(投票だけの投稿等)ためスキップした。 */
  | { type: 'item_nothing_to_download'; title: string; url: string; reason: string }
  // フィールド名はサーバー側の`#[serde(rename_all = "snake_case")]`により
  // JSON上もスネークケースのまま届く(`notFound`ではなく`not_found`)。
  /** 取得元にまだ本体が無く(取得元で公開の準備が終わっていない等)、今は
   * 取得できなかった。失敗(`item_failed`)とは区別し、次の実行で改めて試す。 */
  | { type: 'item_unavailable'; title: string; url: string; reason: string; path?: string }
  | { type: 'item_failed'; title: string; url: string; error: string; not_found: boolean }
  /** 作品の処理とは別の補足(外部リンクをダウンロード待ちに追加した等)。件数には数えない。 */
  | { type: 'note'; message: string }
  | { type: 'done' }
  | { type: 'cancelled' }
  /** 一覧の取得失敗など、タスク全体が続けられず打ち切られた(終端のイベント)。 */
  | { type: 'error'; message: string }

/** タスク実行で1件失敗した項目(`ScrapeTask.lastFailedItems`)。タスク
 * 詳細画面が個別に「除外する」操作を出すためにURLを保持する。 */
export interface FailedTaskItem {
  url: string
  title: string
  error: string
  /** HTTP 404等、恒久的に取得不可能と判断できる失敗だったか。UIの
   * 「404」バッジ表示にのみ使う(除外操作自体は404以外にも出す)。 */
  notFound: boolean
}

/** タスク実行で「取得待ち」だった項目(`ScrapeTask.lastUnavailableItems`)。取得元に
 * まだ本体が無いため今は取得できないが、失敗ではない(次の実行で改めて試す)。 */
export interface UnavailableTaskItem {
  url: string
  title: string
  reason: string
}

/** 404等で恒久的に失敗するとして除外登録したURL(`GET /api/excluded-urls`)。 */
export interface ExcludedUrl {
  url: string
  reason: string | null
  createdAt: number
}

/** URL+オプションを保存し、手動/自動で実行できる「タスク」。 */
export interface ScrapeTask {
  id: string
  name: string
  url: string
  outputDir: string
  force: boolean
  /** 無効なタスクは自動実行と一括実行の対象にしない(個別の「今すぐ実行」はできる)。 */
  enabled: boolean
  autoRun: boolean
  /** 一覧の巡回中、既にダウンロード済みのURLばかりのページに到達した時点で
   * 打ち切る(対応しているプラグインでのみ意味を持つ)。 */
  skipKnownListing: boolean
  /** 一覧の巡回中に実際に取得したページをキャッシュし、次回以降は同じ
   * ページ番号をキャッシュから読み込む(対応しているプラグインでのみ
   * 意味を持つ)。一覧の表示順がクロールをまたいで変わらないことを
   * 前提にした最適化のため、新着順で新規作品が先頭に挿入されるような
   * 一覧では有効にすると古い内容を拾ってしまう場合がある。 */
  usePageCache: boolean
  /** 保存した作品の本文にMega・Rapidgator等へのリンクがあれば、デブリッドサービス
   * 経由でダウンロードする(設定画面でデブリッドサービスを設定している場合のみ)。 */
  downloadExternalLinks: boolean
  intervalMinutes: number
  lastRunAt: number | null
  /** 表示用の実行結果要約(例:「成功3件 / スキップ0件 / 失敗1件」)。 */
  lastResult: string | null
  /**
   * 直近実行の成功/失敗/スキップ件数。「失敗があるか」等の判定はこちらを
   * 見ること。`lastResult`(表示用の自由記述文字列)を正規表現でパースして
   * 判定すると、表示文言を変えた際に判定ロジックが黙って壊れるため。
   * 未実行なら`null`。
   */
  lastSucceeded: number | null
  lastFailed: number | null
  lastSkipped: number | null
  /** 直近実行で失敗した項目の一覧。ここから個別に「除外する」操作を出す。 */
  lastFailedItems: FailedTaskItem[]
  /** 直近実行で「取得待ち」だった件数(失敗には数えない)。未実行なら`null`。 */
  lastUnavailable: number | null
  /** 直近実行で「取得待ち」だった項目の一覧。 */
  lastUnavailableItems: UnavailableTaskItem[]
  createdAt: number
  /** 今まさに実行中か(サーバー側の実行時状態から合成される、保存はされない)。 */
  running: boolean
}

/**
 * 実行中タスクの進捗スナップショット。ブラウザをリロードしてNDJSON
 * ストリームを失った後や、まとめて実行したタスクの進捗を、WebSocket
 * (`taskEvents.ts`)で受け取って表示するために使う。
 */
export interface TaskProgressSnapshot {
  /** ワーカースレッドプールが全て塞がっていて、まだ実処理が始まっていない状態。 */
  queued: boolean
  status: string
  /** 検索/一覧展開フェーズ(list_items/expand_urls)の進捗。ダウンロード
   * 対象の件数が確定する前の段階なので itemCurrent/itemTotal とは別。 */
  searchCurrent: number | null
  searchTotal: number | null
  itemCurrent: number | null
  itemTotal: number | null
  pageCurrent: number | null
  pageTotal: number | null
  /** 実行開始からの累積ダウンロードバイト数。速度表示はクライアント側で
   * これと開始時刻からの経過時間から計算する。 */
  bytesTotal: number
  /** この実行で成功/スキップ(既存・除外設定・削除した作品)/失敗した作品の件数。 */
  succeeded: number
  skipped: number
  failed: number
  /** 取得元にまだ本体が無く、今は取得できなかった作品の件数(失敗には数えない)。 */
  unavailable: number
  /** 実処理を始めた時刻(unix秒)。キュー待ちの間は実行を受け付けた時刻。 */
  startedAt: number
  log: string[]
}

/** 稼働状況画面に出す実行中タスク1件(`TaskDashboard.running`)。 */
export interface RunningTaskSnapshot extends TaskProgressSnapshot {
  id: string
  /** 保存しない一度きりの実行(URLを直接実行)は`null`。 */
  name: string | null
}

/** 出力先フォルダの読み込み(サーバー起動直後の事前読み込み等)の状態。 */
export type LibraryLoadState = 'waiting' | 'loading' | 'ready' | 'failed' | 'notLoaded'

/** 稼働状況画面に出す、タスクの出力先フォルダ1つぶんの読み込み状況。 */
export interface LibraryLoad {
  /** タスクに設定されている出力先(解決前の値)。 */
  outputDir: string
  state: LibraryLoadState
  /** 読み込み中の段階(`loading`の間のみ)。 */
  step: string | null
  /** 読み込みを始めた時刻(unix秒)。 */
  startedAt: number | null
  /** 読み込みにかかった秒数(`ready`のみ)。 */
  durationSecs: number | null
  /** 失敗の理由(`failed`のみ)。 */
  error: string | null
}

/** 稼働状況画面に出す、プロキシ1つ(または直接の通信)の使用状況(全ユーザー合計)。 */
export interface ProxyUsage {
  /** プロキシの設定を見られるユーザーには`http://host:port`、それ以外には`プロキシ1`のような番号。
   * プロキシを通さない(直接の)通信なら`null`。 */
  label: string | null
  /** これまでに送ったリクエストの数(リトライを含む。サーバーの起動から)。 */
  requestsTotal: number
  /** 直近1分に送ったリクエストの数。 */
  requestsLastMinute: number
  /** これまでに受信した本文のバイト数(サーバーの起動から)。 */
  bytesTotal: number
  /** 直近1分に受信した本文のバイト数。大きなファイルは1回のリクエストで長く受信し続けるため、
   * 使われているかはリクエストの数ではなくこちらで分かる。 */
  bytesLastMinute: number
  /** 429(送信元のIPへの制限)を受けた数。 */
  rateLimited: number
  /** 接続・認証・ゲートウェイの失敗の数。 */
  errors: number
  /** 最後に送信または受信した時刻(unix秒)。 */
  lastUsed: number | null
  /** 失敗が続いたため選ばないようにしている場合の、残りの秒数。 */
  benchedSecs: number | null
}

/** `GET /api/tasks/dashboard`の応答。 */
export interface TaskDashboard {
  /** 同時に処理できるタスク数の上限(ワーカースレッドの数)。 */
  workerCount: number
  /** 処理中のタスク数(全ユーザー合計)。 */
  workersBusy: number
  /** 処理待ちのタスク数(全ユーザー合計)。 */
  queuedTotal: number
  /** `speedHistory`の最後の要素の時刻(unix秒)。 */
  now: number
  /** 自分のタスクの、1秒ごとのダウンロードバイト数(古い順、直近600秒)。
   * 最後の要素は集計途中の秒。 */
  speedHistory: number[]
  /** 自分の実行中タスク(キュー待ちを含む)。 */
  running: RunningTaskSnapshot[]
  /** 自分のタスクの出力先フォルダの読み込み状況。 */
  libraries: LibraryLoad[]
  /** プロキシごとの使用状況(全ユーザー合計)。プロキシを設定していなければ、直接の通信1件だけ。 */
  proxies: ProxyUsage[]
}

/**
 * 管理者専用「一覧のDB更新」の進捗スナップショット。ダウンロードの
 * `TaskProgressSnapshot`とは別物(件数ベースの単純な進捗のみ)で、完了後も
 * 次回実行で上書きされるまで最終状態(`done`/`error`)が残る。
 */
export interface LibraryRescanProgressSnapshot {
  status: string
  current: number
  total: number
  done: boolean
  error: string | null
}

export type SortKey = 'title' | 'author' | 'pageCount' | 'path' | 'publishedAt' | 'rating' | 'relevance'
export type SortOrder = 'asc' | 'desc'

/** `GET /api/library`の応答。`items`は要求したページ分のみ(`total`が
 * 絞り込み後の全件数)。 */
export interface LibraryListResult {
  total: number
  items: WorkEntry[]
}

export interface SourceGroup {
  /** 取得元URLのホスト名(絞り込みクエリにはこちらを使う)。 */
  host: string
  /** 表示用のラベル(既知ドメインは日本語名)。 */
  label: string
}

/** 取得元を選んだときの一覧の「フォルダ」1つ分(`GET /api/library/groups`)。 */
export interface LibraryGroup {
  /** `GET /api/library`の`group`に渡す値。空文字は「その他」のフォルダ。 */
  key: string
  /** 作者名(クリエイター別なら最も新しい作品の作者名)。 */
  author: string | null
  count: number
  /** 最も新しい作品のサムネイル。 */
  thumbnailUrl: string | null
  /** クリエイターのアイコン。取得元のプラグインがアイコンを宣言していなければ`null`。
   * アイコンが無いクリエイターでは404になるので、その場合は`thumbnailUrl`を使う。 */
  iconUrl: string | null
  /** 取得元でのクリエイターのページ(作者名のフォルダは最も新しい作品のクリエイター)。 */
  creatorUrl: string | null
  /** 最も新しい作品の掲載日時(無ければ追加日時)のUNIX時刻(秒)。 */
  latestAt: number
}

export interface LibraryGroupsResult {
  /** まとめ方。この取得元をフォルダにまとめないなら`null`。 */
  grouping: 'creator' | 'author' | null
  groups: LibraryGroup[]
}

/** タグ・作者1件分の名前と、それを持つ作品の数。 */
export interface NameCount {
  name: string
  count: number
}

/** タグ・作者・取得元グループの絞り込みUI向けの候補一覧(`GET /api/library/facets`)。 */
export interface LibraryFacets {
  /** 全タグ(作品の多い順)。 */
  tags: NameCount[]
  /** 全作者(作品の多い順)。 */
  authors: NameCount[]
  sourceGroups: SourceGroup[]
}

/** 関連マップ(`GET /api/library/related-graph`)のノード1件(=作品1件)。
 * どのエッジにも参加しない(タグが十分一致する相手がいない)作品は
 * サーバー側で除外済み。 */
export interface RelatedGraphNode {
  path: string
  title: string
  author: string | null
  thumbnailUrl: string | null
}

/** 関連マップのエッジ1本。`weight`はタグ集合のJaccard係数(0〜1、
 * 大きいほど一致度が高い)。 */
export interface RelatedGraphEdge {
  source: string
  target: string
  weight: number
}

/** `GET /api/library/related-graph`の応答。 */
export interface RelatedGraphResult {
  nodes: RelatedGraphNode[]
  edges: RelatedGraphEdge[]
}

/** 作品一覧のカードサイズ(サムネイル表示の大きさ)。 */
export type CardSize = 'small' | 'medium' | 'large'

/** 作品一覧画面の検索条件(フォルダ・タイトル/タグ・並び替え)を名前付きで保存したもの(保存した検索)。 */
export interface SearchFavorite {
  id: string
  name: string
  dir: string
  titleQuery: string
  tagFilters: string[]
  sortKey: SortKey
  sortOrder: SortOrder
  createdAt: number
}
