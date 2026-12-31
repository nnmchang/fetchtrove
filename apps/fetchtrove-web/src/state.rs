use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use fetchtrove::plugin_manager::PluginManager;

use crate::blocked_urls::BlockedUrls;
use crate::command_queue::CommandQueue;
use crate::db::Db;
use crate::downloader_registry::DownloaderRegistry;
use crate::external_downloads::ExternalDownloads;
use crate::library_rescan::LibraryRescanRuntime;
use crate::library_roots::LibraryRoots;
use crate::login_rate_limit::LoginRateLimiter;
use crate::sso::PendingLogins;
use crate::task_runtime::TaskRuntime;
use crate::tools_runtime::ToolsRuntime;

#[derive(Clone)]
pub struct AppState {
    pub cmd_tx: CommandQueue,
    /// 出力先フォルダごとの共有`BatchDownloader`。稼働状況画面で
    /// ライブラリの読み込み状況を出すために持つ(ワーカーとも共有している)。
    pub downloader_registry: Arc<DownloaderRegistry>,
    /// アカウント/セッション/お気に入り/評価/タスク定義/ビューア設定を
    /// 保持するSQLite接続(`db.rs`、SeaORM経由)。ライブラリ本体(cbzファイル)や
    /// `library_roots`は全ユーザー共通のためここには含まれない。
    pub db: Db,
    /// bootstrap用の平文パスワードファイル削除など、永続データ
    /// ディレクトリを直接触る必要がある処理のために保持する
    /// (`FETCHTROVE_DATA_DIR`で上書き可能。未設定なら実行ファイルの隣)。
    pub data_dir: PathBuf,
    /// タスクの実行時状態(実行中フラグ・進捗)。頻繁に書き換わるため
    /// DBには入れず、プロセス内メモリで保持する([`task_runtime`]参照)。
    pub task_runtime: Arc<TaskRuntime>,
    /// 「一覧のDB更新」(管理者専用)の実行時状態(実行中ガード・進捗)。
    /// `task_runtime`と分けているのは、進捗の意味(ダウンロード専用
    /// フィールド vs 件数ベース)とDB非永続時の完了状態の扱いが異なる
    /// ため([`library_rescan`]参照)。
    pub library_rescan: Arc<LibraryRescanRuntime>,
    pub library_roots: Arc<LibraryRoots>,
    /// ログイン試行のブルートフォース対策(IPごとの失敗回数)。
    pub login_rate_limiter: Arc<LoginRateLimiter>,
    /// ダウンロードのリクエスト間隔(ミリ秒、`app_settings`テーブルの
    /// キャッシュ)。ワーカースレッド([`crate::worker`])が
    /// `Command::RunTask`を処理する直前に読み、ロード済みの全プラグインへ
    /// 反映する。設定画面からの変更(`handlers/app_settings.rs`)は、DBへの
    /// 保存と同時にここも更新することでワーカー再起動無しに反映される。
    pub min_interval_ms: Arc<AtomicU64>,
    /// 全ワーカーで共有するプラグインと`Fetcher`。設定画面からのプロキシの変更
    /// (`handlers/app_settings.rs`)を、実行中のHTTPクライアントへ反映するために持つ。
    pub plugin_manager: Arc<PluginManager>,
    /// 外部ツール(yt-dlp・ffmpeg)の自動導入先と、導入ジョブの実行時状態
    /// ([`crate::tools_runtime`]参照)。
    pub tools: Arc<ToolsRuntime>,
    /// 外部リンク(Mega等)のデブリッドサービス経由のダウンロードの実行時状態
    /// ([`crate::external_downloads`]参照)。
    pub external_downloads: Arc<ExternalDownloads>,
    /// 削除した作品の、再収集しないURL([`crate::blocked_urls`]参照)。実行中のタスクも
    /// 1件ごとに見るため、メモリ上の写しを共有する。
    pub blocked_urls: Arc<BlockedUrls>,
    /// 認証サーバーの画面へ送り出した、途中のSSOログイン([`crate::sso`]参照)。
    pub sso_pending: Arc<PendingLogins>,
}
