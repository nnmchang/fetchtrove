//! プラグイン([`PluginManager`]、wasm)はサーバー起動時に1回だけ読み込んで
//! `Arc`で全ワーカースレッドに共有する(プラグイン自体は状態を持たず、
//! HTTPリクエスト・スロットル・ドメイン別の同時実行数制限はすべて
//! `PluginManager`側で一本化している)。ワーカースレッドは、axumの非同期
//! ハンドラとは `Command`(ストリーミングチャネル付き)でやり取りする。
//!
//! `Command` を並列に処理できるよう、ワーカースレッドは1本ではなくプールにして
//! いる(数は同時に動かすタスク数の上限。[`worker_count`])。相手サイトへの負荷の
//! 制御は`Fetcher`に任せ、どのコマンドを先に渡すか(同じドメインのタスクでワーカーが
//! 埋まらないよう、処理中の少ないドメインを優先する)は[`CommandQueue`]が担う。
//! 1つのタスクは1つのワーカーで処理するが、その中の作品は、そのサイトへ使い分けられる
//! プロキシの数まで並行にダウンロードする([`handle_download`]参照)。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use fetchtrove::download::{BatchDownloader, CachedListingItem, DownloadItemError, SharedDownload, download_shared};
use fetchtrove::model::{ScraperError, WorkSummary};
use fetchtrove::plugin_manager::{PluginManager, no_plugin_message};
use fetchtrove::reporter::ProgressReporter;
use serde::Serialize;
use tokio::sync::mpsc as tokio_mpsc;
use utoipa::ToSchema;

use crate::blocked_urls::BlockedUrls;
use crate::command_queue::CommandQueue;
use crate::downloader_registry::DownloaderRegistry;

pub enum Command {
    /// タスク実行: URLを検索(一覧展開)し、見つかった全件をそのままダウンロード
    /// する。手動実行(「今すぐ実行」、保存しない一回実行も含む)・自動実行
    /// (スケジューラ)のいずれからも使う唯一のコマンド。
    RunTask {
        url: String,
        output_dir: PathBuf,
        force: bool,
        /// 一覧の巡回中、既にダウンロード済みのURLばかりのページに到達
        /// した時点でプラグイン側が巡回を打ち切れるようにする
        /// (一覧取得に渡す`ProgressReporter::is_known`を有効化する)。
        /// 対応しているプラグインでのみ意味を持つ。
        skip_known_listing: bool,
        /// 一覧巡回中に実際にネットワークから取得したページを、次回以降の
        /// 実行のためにキャッシュし、次回以降はキャッシュされているページを
        /// ネットワーク取得の代わりに使う(`ProgressReporter::cached_page`/
        /// `cache_page`を有効化する)。対応しているプラグインでのみ意味を持つ。
        /// 一覧の表示順がクロールをまたいで変わらないことを前提にした最適化な
        /// ので、そうでない一覧(新着順で新規作品が先頭に挿入される等)に
        /// 対して有効にすると古い内容を拾ってしまう場合がある
        /// (`fetchtrove::reporter::ProgressReporter::cached_page`のドキュメント参照)。
        use_page_cache: bool,
        /// 404等で恒久的に失敗すると分かっているURL(`excluded_urls`
        /// テーブル)。ワーカースレッドはTokio外の同期スレッドでDBに
        /// 直接アクセスできないため、呼び出し元(`task_runner::spawn_run`)が
        /// 事前にDBから読み込んで渡す。含まれるURLはダウンロードを試みず
        /// `DownloadEvent::ItemExcluded`としてスキップする。
        excluded_urls: HashSet<String>,
        /// 実行中に立てられたら、次のアイテム境界で処理を打ち切る
        /// (`TaskRuntime::request_cancel`が立てる。呼び出し元はこの
        /// フラグの生成元でもある`TaskRuntime`と同じものを渡すことで、
        /// APIハンドラ側からの中断要求をワーカースレッドまで届ける)。
        cancel: Arc<AtomicBool>,
        events: tokio_mpsc::UnboundedSender<DownloadEvent>,
    },
}

/// ダウンロード進捗を、そのままフロントエンドへNDJSONとして流す1行分。
#[derive(Clone, Serialize, ToSchema)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum DownloadEvent {
    /// ワーカースレッドが実際にこのコマンドの処理を始めたことを示す、
    /// 一連のイベントの中で必ず最初に送られる合図。`Command`はワーカー
    /// スレッドプールの共有チャネル([`spawn`]参照)に投入されるため、
    /// 全スレッドが他のコマンドで塞がっていると実際に処理が始まるまで
    /// 滞留することがある。呼び出し元(`task_runner::spawn_run`)は
    /// このイベントが届くまでを「待機中」として扱う。
    Started,
    Message {
        message: String,
    },
    /// 検索/一覧展開フェーズ(`list_items`/`expand_urls`)の進捗総数。
    /// ページを巡回して一覧を集めるプラグインは、
    /// この時点で `ScraperPlugin::progress` を通じて件数を報告できる。
    /// アイテムのダウンロード進捗(`Total`/`Progress`)とは意味が異なる
    /// ため別のイベントにしている(UI側で「検索の進捗」として別枠表示する)。
    SearchTotal {
        total: u64,
    },
    SearchProgress {
        delta: u64,
    },
    /// バッチ全体の対象件数。スクレイプ画面からのダウンロードは選択時点で
    /// 件数がフロント側にも分かっているので使わないが、タスク実行は
    /// list_items で展開するまで件数が分からないため、進捗バー表示に使う。
    ItemsTotal {
        total: u64,
    },
    /// 現在処理中の1件におけるページ総数(`Total`)。バッチ全体の
    /// `ItemsTotal` とは別物。
    Total {
        total: u64,
    },
    Progress {
        delta: u64,
    },
    /// 直近のダウンロード1回分で実際に受信したバイト数(累積ではなく
    /// 差分)。速度表示のため、クライアント側で開始時刻からの合計を
    /// 積算して使う。
    BytesProgress {
        bytes: u64,
    },
    ItemSucceeded {
        title: String,
        path: String,
    },
    ItemSkipped {
        title: String,
        path: String,
    },
    /// 除外URL(`excluded_urls`テーブル)に該当したためダウンロードを
    /// 試みずスキップした。`ItemSkipped`(=既にダウンロード済み)とは
    /// 意味が異なるため別バリアントにしている。集計上は`ItemSkipped`と
    /// 同じく「失敗扱いにしない」件数として扱う。
    ItemExcluded {
        title: String,
        url: String,
    },
    /// 取得元に作品としての中身が元々無い(投票だけの投稿等)。保存先が無いので
    /// `ItemSkipped`とは別バリアントにしている。集計上は`ItemSkipped`と同じ。
    ItemNothingToDownload {
        title: String,
        url: String,
        reason: String,
    },
    /// 取得元にまだ本体が無く(取得元で公開の準備が終わっていない等)、今は
    /// 取得できなかった。失敗(`ItemFailed`)とは区別し、失敗履歴にも残さない。次の
    /// 実行で改めて試す。
    ItemUnavailable {
        title: String,
        url: String,
        reason: String,
        /// 本文に外部リンクがあったため、本文だけの作品を仮に保存した先
        /// (`DownloadItemError::NotYetAvailable::saved`)。外部リンクのダウンロードに使う。
        #[serde(default, skip_serializing_if = "Option::is_none")]
        path: Option<String>,
    },
    ItemFailed {
        title: String,
        url: String,
        error: String,
        /// HTTP 404等、恒久的に取得不可能と判断できる失敗だったか。
        /// UI側の「404」バッジ表示にのみ使う(除外操作自体は404以外の
        /// 失敗項目にも出す)。
        not_found: bool,
    },
    /// 作品の処理とは別の補足(外部リンクをダウンロード待ちに追加した等)。進捗ログに
    /// 1行足すだけで、処理件数には数えない。ワーカーではなく`task_runner`が送る。
    Note {
        message: String,
    },
    Done,
    /// 一覧の取得など、タスク全体を続けられない失敗で打ち切った。`Done`/`Cancelled`
    /// と同じく終端のイベントで、この後には何も送られない。個々の作品の失敗
    /// (`ItemFailed`)とは違い、タスク自体の実行結果を「失敗」として記録する。
    Error {
        message: String,
    },
    /// 利用者からの中断要求で、対象件数を全て処理し終える前に打ち切った。
    /// 打ち切り以降のアイテムは未処理のまま残る(既にダウンロード済みの
    /// 分はそのまま保持される)。
    Cancelled,
}

#[derive(Clone)]
struct ChannelProgress {
    /// 削除した作品のURL。`download_shared`が取得の後と作品を置く直前に問い合わせる。
    blocked_urls: Arc<BlockedUrls>,
    tx: tokio_mpsc::UnboundedSender<DownloadEvent>,
    /// 実行中に立てられたら、`should_cancel`ポーリングで検知できるようにする
    /// (`TaskRuntime::request_cancel`が立てる、アイテムの区切りとは無関係に
    /// 一覧の巡回/画像ダウンロードのループからも参照できる中断フラグ)。
    cancel: Arc<AtomicBool>,
}

impl ProgressReporter for ChannelProgress {
    fn set_message(&self, message: &str) {
        let _ = self.tx.send(DownloadEvent::Message {
            message: message.to_string(),
        });
    }

    fn set_total(&self, total: u64) {
        let _ = self.tx.send(DownloadEvent::Total { total });
    }

    fn inc(&self, delta: u64) {
        let _ = self.tx.send(DownloadEvent::Progress { delta });
    }

    fn report_bytes(&self, bytes: u64) {
        let _ = self.tx.send(DownloadEvent::BytesProgress { bytes });
    }

    fn should_cancel(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn is_blocked(&self, canonical_url: &str) -> bool {
        self.blocked_urls.contains(canonical_url)
    }
}

/// 検索/一覧展開フェーズ([`PluginManager::list_items`])向けの進捗報告。
/// 長い巡回を行うプラグインは、この時点でも
/// メッセージ/件数を報告するため、それをダウンロード進捗(`Total`/`Progress`)
/// とは別の`SearchTotal`/`SearchProgress`イベントとして転送する(UI側で
/// 「検索の進捗」として、ダウンロード対象の「この作品」バーとは別枠に
/// 表示するため)。中断要求はダウンロード同様このフラグで反映する。
#[derive(Clone)]
struct SearchPhaseProgress {
    tx: tokio_mpsc::UnboundedSender<DownloadEvent>,
    cancel: Arc<AtomicBool>,
    /// タスクの「一覧の巡回を差分のみにする」オプションが有効な場合だけ
    /// `Some`。検索フェーズとダウンロードフェーズで同じ`BatchDownloader`
    /// (ダウンロード履歴)を共有し、`is_known`から問い合わせられるようにする。
    known: Option<Arc<Mutex<BatchDownloader>>>,
    /// タスクの「一覧のページキャッシュ」オプションが有効な場合だけ`Some`。
    /// `known`と同じ`BatchDownloader`(=同じ出力先フォルダのSQLite)を
    /// 共有し、`cached_page`/`cache_page`から問い合わせ/保存する。
    page_cache: Option<Arc<Mutex<BatchDownloader>>>,
    /// 削除した作品のURL。`known`が有効な場合は、これも既知とみなす。
    blocked_urls: Arc<BlockedUrls>,
}

/// `fetchtrove::model::WorkSummary`と`fetchtrove::download::CachedListingItem`
/// (DBへ保存するJSON用の型)を相互変換する。ページキャッシュのDB永続化は
/// `fetchtrove`クレート側(`BatchDownloader`)が担うため、その境界で
/// 型を変換する。
fn summary_to_cached_item(summary: &WorkSummary) -> CachedListingItem {
    CachedListingItem {
        url: summary.url.clone(),
        title: summary.title.clone(),
        thumbnail_url: summary.thumbnail_url.clone(),
        author: summary.author.clone(),
        description: summary.description.clone(),
        published_at: summary.published_at.clone(),
    }
}

fn cached_item_to_summary(item: CachedListingItem) -> WorkSummary {
    WorkSummary {
        url: item.url,
        title: item.title,
        thumbnail_url: item.thumbnail_url,
        author: item.author,
        description: item.description,
        published_at: item.published_at,
        // 取得待ちかどうかは保存しない。保存した時点の状態のままだと、後で取り込まれた
        // 作品も取得待ちとして作品ページを開かずに済ませ続けてしまうため。
        unavailable: None,
    }
}

impl ProgressReporter for SearchPhaseProgress {
    fn set_message(&self, message: &str) {
        let _ = self.tx.send(DownloadEvent::Message {
            message: message.to_string(),
        });
    }

    fn set_total(&self, total: u64) {
        let _ = self.tx.send(DownloadEvent::SearchTotal { total });
    }

    fn inc(&self, delta: u64) {
        let _ = self.tx.send(DownloadEvent::SearchProgress { delta });
    }

    fn should_cancel(&self) -> bool {
        self.cancel.load(Ordering::Relaxed)
    }

    fn is_known(&self, url: &str) -> bool {
        match &self.known {
            // 削除した作品を未知のままにすると巡回が打ち切られないので、既知とみなす。
            Some(downloader) => {
                self.blocked_urls.contains(url)
                    || downloader
                        .lock()
                        .expect("ダウンロード履歴のMutexが破損しています")
                        .is_known(url)
            }
            None => false,
        }
    }

    fn cached_page(&self, url: &str, page: u32) -> Option<Vec<WorkSummary>> {
        let downloader = self.page_cache.as_ref()?;
        downloader
            .lock()
            .expect("ダウンロード履歴のMutexが破損しています")
            .cached_listing_page(url, page)
            .map(|items| items.into_iter().map(cached_item_to_summary).collect())
    }

    fn cache_page(&self, url: &str, page: u32, items: &[WorkSummary]) {
        if let Some(downloader) = &self.page_cache {
            let items: Vec<CachedListingItem> = items.iter().map(summary_to_cached_item).collect();
            downloader
                .lock()
                .expect("ダウンロード履歴のMutexが破損しています")
                .cache_listing_page(url, page, &items);
        }
    }
}

/// 一覧の巡回向けの進捗報告を作る。`downloader`は出力先のダウンロード履歴。
fn search_phase_progress(
    cancel: &Arc<AtomicBool>,
    events: &tokio_mpsc::UnboundedSender<DownloadEvent>,
    blocked_urls: &Arc<BlockedUrls>,
    downloader: &Arc<Mutex<BatchDownloader>>,
    skip_known_listing: bool,
    force: bool,
    use_page_cache: bool,
) -> SearchPhaseProgress {
    // forceは既存の履歴を無視して常に再ダウンロードするので、早期打ち切りにも使わせない。
    let known = (skip_known_listing && !force).then(|| Arc::clone(downloader));
    let page_cache = use_page_cache.then(|| Arc::clone(downloader));
    SearchPhaseProgress {
        tx: events.clone(),
        cancel: cancel.clone(),
        known,
        page_cache,
        blocked_urls: blocked_urls.clone(),
    }
}

/// 同時に動かすタスク数(ワーカースレッドの数)の既定値。`SCRAPER_MAX_RUNNING_TASKS`
/// 環境変数(1以上の整数。旧名`SCRAPER_WORKERS`も受け付ける)で上書きできる。
/// 相手サイトへの負荷は`Fetcher`が抑えるので、これはこちらの資源(プラグインの
/// メモリ・CPU・ディスク)のための上限。タスクの処理はネットワーク待ちが支配的なので、
/// CPUコア数よりも多めにしている。
const DEFAULT_WORKER_COUNT: usize = 8;

pub fn worker_count() -> usize {
    ["SCRAPER_MAX_RUNNING_TASKS", "SCRAPER_WORKERS"]
        .iter()
        .find_map(|name| std::env::var(name).ok())
        .and_then(|v| v.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(DEFAULT_WORKER_COUNT)
}

/// ワーカースレッドプールを起動し、コマンド送信用のキューを返す。
/// 複数スレッドが同じキューからコマンドを取り合う形にすることで、
/// 複数のタスク実行を同時に処理できるようにする。どのコマンドを先に渡すかは、
/// 同じドメインのタスクでワーカーが埋まらないようキュー側で決める([`CommandQueue`]参照)。
///
/// `manager`はサーバー起動時に読み込み済みのプラグイン一式で、全ワーカー
/// スレッドが同じものを共有する。
///
/// `blocked_urls`は削除した作品のURLで、実行中の追加も反映できるよう本体を共有する。
///
/// `min_interval_ms` はダウンロードのリクエスト間隔(ミリ秒)の共有値。
/// 設定画面からの変更(`handlers/app_settings.rs`)を、ワーカースレッドの
/// 再起動無しに反映するため、各コマンド処理の直前に読み直して
/// `PluginManager::set_min_interval_ms`へ反映する。
pub fn spawn(
    manager: Arc<PluginManager>,
    min_interval_ms: Arc<AtomicU64>,
    downloader_registry: Arc<DownloaderRegistry>,
    blocked_urls: &Arc<BlockedUrls>,
) -> CommandQueue {
    let queue = CommandQueue::new();

    for worker_id in 0..worker_count() {
        let manager = Arc::clone(&manager);
        let queue = queue.clone();
        let min_interval_ms = Arc::clone(&min_interval_ms);
        let downloader_registry = Arc::clone(&downloader_registry);
        let blocked_urls = Arc::clone(blocked_urls);
        thread::spawn(move || {
            run(
                worker_id,
                manager,
                queue,
                min_interval_ms,
                downloader_registry,
                blocked_urls,
            )
        });
    }

    queue
}

fn run(
    worker_id: usize,
    manager: Arc<PluginManager>,
    queue: CommandQueue,
    min_interval_ms: Arc<AtomicU64>,
    downloader_registry: Arc<DownloaderRegistry>,
    blocked_urls: Arc<BlockedUrls>,
) {
    loop {
        // `_lease`はこのコマンドの処理が終わる(panicした場合も含む)まで保持し、
        // 破棄された時点でそのドメインのタスクを次のワーカーへ渡せるようにする。
        let (cmd, _lease) = queue.next();
        // 処理中にpanicしても、このワーカースレッド自体は終了させずコマンド処理を
        // 続ける(プラグイン(wasm)自体のtrapは`PluginManager`がエラーとして返す
        // ためここには来ないが、その他のホスト側のバグに備える)。
        // catch_unwindしないと、1回のpanicでスレッドが丸ごと落ちて
        // プールの実効サイズが恒久的に1つ減ってしまう(スレッドを
        // 再起動する仕組みが無いため)。個々のコマンド処理は独立して
        // おり(共有される`manager`は読み取り専用)、panicしたコマンドの
        // reply/eventsチャネルは呼び出し元にエラーとして伝わるだけなので、
        // 後続コマンドへの影響はない。
        //
        // リクエスト間隔は設定画面から実行中に変更されうるので、コマンドを
        // 実際に処理する直前に最新値を読んでロード済みの全プラグインへ
        // 反映する(呼び出し自体は軽い`AtomicU64`の読み取り+関数呼び出し
        // だけなので、コマンドのたびに行っても無視できるコスト)。
        manager.set_min_interval_ms(min_interval_ms.load(Ordering::Relaxed));
        let manager_ref = &*manager;
        let downloader_registry = Arc::clone(&downloader_registry);
        let blocked_urls = &blocked_urls;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || match cmd {
            Command::RunTask {
                url,
                output_dir,
                force,
                skip_known_listing,
                use_page_cache,
                excluded_urls,
                cancel,
                events,
            } => handle_run_task(
                manager_ref,
                &downloader_registry,
                url,
                output_dir,
                force,
                skip_known_listing,
                use_page_cache,
                excluded_urls,
                blocked_urls,
                &cancel,
                events,
            ),
        }));
        if let Err(payload) = result {
            let message = panic_message(&payload);
            crate::logging::log(&format!(
                "[worker {worker_id}] コマンド処理中にpanicしました(処理を継続します): {message}"
            ));
        }
    }
}

fn panic_message(payload: &Box<dyn std::any::Any + Send>) -> String {
    if let Some(s) = payload.downcast_ref::<&str>() {
        s.to_string()
    } else if let Some(s) = payload.downcast_ref::<String>() {
        s.clone()
    } else {
        "詳細不明のpanic".to_string()
    }
}

/// 処理中の作品のページ数の合計。作品を並行にダウンロードする場合、作品ごとの
/// `Total`/`Progress`をそのまま流すと「今の作品」のバーが作品の間で入れ替わって
/// 行き来してしまうため、処理中の作品をまとめた1本のバーとして送る。
#[derive(Default)]
struct PageTally {
    total: u64,
    current: u64,
}

/// 1件の作品のダウンロード向けの進捗報告。
struct ItemProgress<'a> {
    channel: &'a ChannelProgress,
    /// 作品を並行にダウンロードしている場合だけ`Some`(処理中の作品全体の合計)。
    /// `None`なら、この作品のページ数をそのまま送る。
    pages: Option<&'a Mutex<PageTally>>,
    /// この作品が`pages`へ足した分(終わったときに差し引く)。
    own: Mutex<PageTally>,
}

impl<'a> ItemProgress<'a> {
    fn new(channel: &'a ChannelProgress, pages: Option<&'a Mutex<PageTally>>) -> Self {
        Self {
            channel,
            pages,
            own: Mutex::default(),
        }
    }

    fn send(&self, event: DownloadEvent) {
        let _ = self.channel.tx.send(event);
    }

    /// 作品の処理結果(`Item*`)を送る。並行時は、この作品の分をページの合計から
    /// 差し引き、まだ処理中の作品があればその合計を送り直す(結果のイベントで
    /// ページのバーが消えるため)。
    fn finish(self, event: DownloadEvent) {
        let Some(pages) = self.pages else {
            return self.send(event);
        };
        let mut pages = pages.lock().expect("ページ進捗のMutexが破損しています");
        let own = self.own.lock().expect("ページ進捗のMutexが破損しています");
        pages.total -= own.total;
        pages.current -= own.current;
        self.send(event);
        if pages.total > 0 {
            self.send(DownloadEvent::Total { total: pages.total });
            if pages.current > 0 {
                self.send(DownloadEvent::Progress { delta: pages.current });
            }
        }
    }
}

impl ProgressReporter for ItemProgress<'_> {
    fn set_message(&self, message: &str) {
        self.channel.set_message(message);
    }

    fn set_total(&self, total: u64) {
        let Some(pages) = self.pages else {
            return self.channel.set_total(total);
        };
        let mut pages = pages.lock().expect("ページ進捗のMutexが破損しています");
        let mut own = self.own.lock().expect("ページ進捗のMutexが破損しています");
        pages.total = pages.total - own.total + total;
        own.total = total;
        // `Total`を受けた側は進んだページ数を0に戻すため、合計を送り直す。
        self.send(DownloadEvent::Total { total: pages.total });
        if pages.current > 0 {
            self.send(DownloadEvent::Progress { delta: pages.current });
        }
    }

    fn inc(&self, delta: u64) {
        let Some(pages) = self.pages else {
            return self.channel.inc(delta);
        };
        let mut pages = pages.lock().expect("ページ進捗のMutexが破損しています");
        let mut own = self.own.lock().expect("ページ進捗のMutexが破損しています");
        pages.current += delta;
        own.current += delta;
        self.send(DownloadEvent::Progress { delta });
    }

    fn report_bytes(&self, bytes: u64) {
        self.channel.report_bytes(bytes);
    }

    fn should_cancel(&self) -> bool {
        self.channel.should_cancel()
    }

    fn is_blocked(&self, canonical_url: &str) -> bool {
        self.channel.is_blocked(canonical_url)
    }
}

#[allow(clippy::too_many_arguments)]
fn handle_download(
    manager: &PluginManager,
    downloader: Arc<Mutex<BatchDownloader>>,
    items: Vec<WorkSummary>,
    force: bool,
    excluded_urls: &HashSet<String>,
    blocked_urls: &Arc<BlockedUrls>,
    cancel: &Arc<AtomicBool>,
    events: tokio_mpsc::UnboundedSender<DownloadEvent>,
) {
    let _ = events.send(DownloadEvent::ItemsTotal {
        total: items.len() as u64,
    });

    let progress = ChannelProgress {
        blocked_urls: blocked_urls.clone(),
        tx: events.clone(),
        cancel: cancel.clone(),
    };

    // 除外URLは、一覧経由のURLとユーザーが別途貼り付けたURLとで見た目が
    // (クエリパラメータ等)食い違っていても正しく照合できるよう、比較対象と
    // 同じ正規化(`manager.canonicalize`)を通してから比較する。
    let excluded_urls: HashSet<String> = excluded_urls.iter().map(|u| manager.canonicalize(u)).collect();

    // ダウンロード履歴(`download_shared`)との照合前に正規化する。
    // 検索結果からコピーしたクエリ付きURLと、一覧が生成する正規URLとが、文字列の
    // 食い違いだけで別作品として重複ダウンロードされるのを防ぐ
    // (`PluginManager::canonicalize`のドキュメント参照)。
    let canonical_urls: Vec<String> = items.iter().map(|item| manager.canonicalize(&item.url)).collect();

    // 一覧で見た掲載日時を覚えておく。作品ページに日付が無いサイトでは、
    // 保存時にこれで補う。既にダウンロード済みでスキップする作品の分も記録するため、
    // 一覧を一度巡回しておけば、後から検索結果やURL指定で保存する作品にも日付が付く。
    downloader
        .lock()
        .expect("ダウンロード履歴のMutexが破損しています")
        .remember_published_at(
            canonical_urls
                .iter()
                .zip(&items)
                .filter_map(|(url, item)| Some((url.as_str(), item.published_at.as_deref()?))),
        );

    // 作品は、そのサイトへのリクエストを互いに待たせずに進められる数(使い分けられる
    // プロキシの数)まで並行にダウンロードする(作品の中のコンテンツも、空きがあれば
    // `PluginManager`が並行に取得する)。1件ずつだと、作品ページの取得・解析の間は
    // プロキシが何本あっても同時に使うのは1本だけになる。リクエスト間隔・
    // 同時実行数の制限はプロキシごとに`Fetcher`が守るので、ここでは数だけ決める。
    // タスクの作品は通常1つのサイトのものなので、先頭の作品のサイトで決める。
    let parallelism = canonical_urls
        .first()
        .map_or(1, |url| {
            manager.fetcher().parallelism(&fetchtrove::download::domain_of(url))
        })
        .min(items.len())
        .max(1);
    let pages = (parallelism > 1).then(|| Mutex::new(PageTally::default()));

    let next = AtomicUsize::new(0);
    // 中断要求で、未処理の作品を残して打ち切ったか。
    let interrupted = AtomicBool::new(false);
    let run = || {
        loop {
            // プラグインのダウンロード処理自体は中断できない(1件の途中経過に
            // フックする手段がプラグインのプロトコルに無い)ため、アイテムの区切りごとに
            // だけ確認する。既にダウンロード済みの分はそのまま残す。
            if cancel.load(Ordering::Relaxed) {
                if next.load(Ordering::Relaxed) < items.len() {
                    interrupted.store(true, Ordering::Relaxed);
                }
                return;
            }
            let index = next.fetch_add(1, Ordering::Relaxed);
            let (Some(item), Some(url)) = (items.get(index), canonical_urls.get(index)) else {
                return;
            };
            let item_progress = ItemProgress::new(&progress, pages.as_ref());
            if !download_item(manager, &downloader, item, url, force, &excluded_urls, item_progress) {
                interrupted.store(true, Ordering::Relaxed);
            }
        }
    };
    if parallelism == 1 {
        run();
    } else {
        thread::scope(|scope| {
            for _ in 0..parallelism {
                scope.spawn(run);
            }
        });
    }

    let _ = events.send(if interrupted.load(Ordering::Relaxed) {
        DownloadEvent::Cancelled
    } else {
        DownloadEvent::Done
    });
}

/// 1件をダウンロードし、結果を`Item*`イベントで送る。同じURLを別の実行が
/// ダウンロードし終えるのを待っている間に中断を求められた場合は、何も送らずに
/// `false`を返す(未処理のまま残す)。
fn download_item(
    manager: &PluginManager,
    downloader: &Mutex<BatchDownloader>,
    item: &WorkSummary,
    url: &str,
    force: bool,
    excluded_urls: &HashSet<String>,
    progress: ItemProgress,
) -> bool {
    let title = item.title.clone();

    // 除外URLと削除した作品のURLは、プラグインの状態や`force`に関わらず常にスキップする
    // (プラグイン検索より前に判定する)。削除は実行中にもされるので、1件ごとに見る。
    if excluded_urls.contains(url) || progress.is_blocked(url) {
        progress.finish(DownloadEvent::ItemExcluded {
            title,
            url: url.to_string(),
        });
        return true;
    }

    if manager.find_for_url(url).is_none() {
        progress.finish(DownloadEvent::ItemFailed {
            title,
            url: url.to_string(),
            error: no_plugin_message(url),
            not_found: false,
        });
        return true;
    }

    // 既存チェックとダウンロードは、同じ出力先へ向かう他の実行(同じタスク内で
    // 並行に進む作品を含む)と二重にダウンロードしないよう`download_shared`で行う
    // (通信の間はダウンロード履歴のロックを外すので、互いを待たせない)。forceが
    // 有効な場合は既存履歴を無視して常に再ダウンロードする。
    let listed_unavailable = item.unavailable.is_some();
    let event = match download_shared(downloader, manager, url, force, listed_unavailable, &progress) {
        Ok(SharedDownload::Downloaded(path)) => DownloadEvent::ItemSucceeded {
            title,
            path: path.display().to_string(),
        },
        Ok(SharedDownload::AlreadyDownloaded(path)) => DownloadEvent::ItemSkipped {
            title,
            path: path.display().to_string(),
        },
        Ok(SharedDownload::Cancelled) => return false,
        Ok(SharedDownload::Blocked) => DownloadEvent::ItemExcluded {
            title,
            url: url.to_string(),
        },
        Err(DownloadItemError::NotYetAvailable { reason, saved, .. }) => DownloadEvent::ItemUnavailable {
            title,
            url: url.to_string(),
            reason,
            path: saved.map(|path| path.display().to_string()),
        },
        Err(DownloadItemError::NothingToDownload { reason, .. }) => DownloadEvent::ItemNothingToDownload {
            title,
            url: url.to_string(),
            reason,
        },
        Err(e) => DownloadEvent::ItemFailed {
            title,
            url: url.to_string(),
            error: e.to_string(),
            not_found: matches!(e, DownloadItemError::NotFound(_)),
        },
    };
    progress.finish(event);
    true
}

/// タスク実行: 保存済みURLに対して検索(list_items)を行い、見つかった
/// 全件をそのまま `handle_download` に渡す。スクレイプ画面での
/// 「検索してから選択してダウンロード」を、選択操作抜きで1回にまとめたもの。
#[allow(clippy::too_many_arguments)]
fn handle_run_task(
    manager: &PluginManager,
    downloader_registry: &DownloaderRegistry,
    url: String,
    output_dir: PathBuf,
    force: bool,
    skip_known_listing: bool,
    use_page_cache: bool,
    excluded_urls: HashSet<String>,
    blocked_urls: &Arc<BlockedUrls>,
    cancel: &Arc<AtomicBool>,
    events: tokio_mpsc::UnboundedSender<DownloadEvent>,
) {
    // ワーカースレッドがこのコマンドを実際に処理し始めた瞬間(=キューでの
    // 待機が終わった瞬間)を示す。以降のどの分岐(プラグイン未検出を含む)
    // よりも前に送る。
    let _ = events.send(DownloadEvent::Started);

    // プラグインの追加・更新で正規化の仕方が変わっていても、削除した作品のURLが
    // 一致するようにする。
    blocked_urls.recanonicalize(manager);

    if manager.find_for_url(&url).is_none() {
        let _ = events.send(DownloadEvent::Error {
            message: no_plugin_message(&url),
        });
        return;
    }

    if let Err(e) = std::fs::create_dir_all(&output_dir) {
        let _ = events.send(DownloadEvent::Error {
            message: format!("出力先フォルダの作成に失敗しました: {e}"),
        });
        return;
    }

    // 検索フェーズより前にダウンロード履歴を開いておく。`skip_known_listing`/
    // `use_page_cache`が有効な場合、一覧巡回中のプラグインがこの履歴を
    // `is_known`/`cached_page`/`cache_page`経由で参照できるようにするため
    // (検索/ダウンロードの両フェーズで同じ`BatchDownloader`を使い回す)。
    //
    // `output_dir`単位でプロセス全体から共有される(`try_new`で毎回
    // 新規作成しない)。スケジューラの自動実行・手動の「今すぐ実行」・
    // 複数タスクの一括実行はいずれも同じワーカースレッドプールで並行に
    // 処理されうるため、同じフォルダへ向かう実行同士が同じ履歴キャッシュ
    // (`Mutex`で直列化)を見るようにしないと、互いに相手のダウンロード
    // 予定を知らないまま同じ作品を二重にダウンロードしてしまう
    // (`downloader_registry`のドキュメント参照)。
    //
    // サーバー起動後に初めて使うフォルダでは、作成(またはウォームアップ中の
    // 作成の完了待ち)にフォルダ全体の走査ぶんの時間がかかるため、止まって
    // 見えないよう先に知らせておく。
    if !downloader_registry.is_ready(&output_dir) {
        let _ = events.send(DownloadEvent::Message {
            message: "ライブラリを読み込み中...(サーバー起動後の初回のみ時間がかかります)".to_string(),
        });
    }
    let downloader = match downloader_registry.get_or_create(&output_dir) {
        Ok(downloader) => downloader,
        Err(e) => {
            let _ = events.send(DownloadEvent::Error {
                message: format!("ダウンロード履歴DBの初期化に失敗しました: {e}"),
            });
            return;
        }
    };
    // インスタンスがフォルダ単位で使い回されるようになった分、外部から
    // ファイルが削除/追加された可能性を毎回この時点で反映しておく
    // (以前は`try_new`のたびに読み直していたのと同じタイミング)。
    downloader
        .lock()
        .expect("ダウンロード履歴のMutexが破損しています")
        .refresh_existing_file_names();

    let _ = events.send(DownloadEvent::Message {
        message: "検索中...".to_string(),
    });

    // 一覧展開(`PluginManager::list_items`)は件数の多いサイトでは長時間かかることがある
    // (`crawl_top_listing`等)ため、中断要求と検索自体の進捗の両方を
    // 反映できる`SearchPhaseProgress`を渡す。
    let progress = search_phase_progress(
        cancel,
        &events,
        blocked_urls,
        &downloader,
        skip_known_listing,
        force,
        use_page_cache,
    );
    let items: Vec<WorkSummary> = match manager.list_items(&url, &progress) {
        Ok(items) => items,
        Err(ScraperError::Cancelled) => {
            let _ = events.send(DownloadEvent::Cancelled);
            return;
        }
        Err(e) => {
            let _ = events.send(DownloadEvent::Error {
                message: format!("検索に失敗しました: {e}"),
            });
            return;
        }
    };

    // 検索(件数が判明するまでの、体感で一番待たされる区間)の間に中断
    // 要求が来ていた場合、1件もダウンロードせずに終える。
    if cancel.load(Ordering::Relaxed) {
        let _ = events.send(DownloadEvent::Cancelled);
        return;
    }

    handle_download(
        manager,
        downloader,
        items,
        force,
        &excluded_urls,
        blocked_urls,
        cancel,
        events,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use fetchtrove::concurrency::DomainLimits;
    use fetchtrove::http::HttpOptions;
    use std::io::{Read, Write};

    /// 処理できるプラグインが無いURLは、`Message`+`Done`(0件で正常完了に見える)
    /// ではなく、終端の`Error`として報告される。
    #[test]
    fn run_task_without_a_matching_plugin_ends_with_an_error_event() {
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let registry = DownloaderRegistry::default();
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        handle_run_task(
            &manager,
            &registry,
            "https://unsupported.example/list".to_string(),
            std::env::temp_dir().join("fetchtrove-worker-test-unused"),
            false,
            false,
            false,
            HashSet::new(),
            &blocked_urls(&manager, &[]),
            &Arc::new(AtomicBool::new(false)),
            tx,
        );
        let mut events = Vec::new();
        while let Ok(event) = rx.try_recv() {
            events.push(event);
        }
        assert!(matches!(events.first(), Some(DownloadEvent::Started)));
        assert!(
            matches!(events.last(), Some(DownloadEvent::Error { message }) if message.contains("プラグイン")),
            "最後はErrorのはず"
        );
        assert!(!events.iter().any(|e| matches!(e, DownloadEvent::Done)));
    }

    /// `urls`をブロックした[`BlockedUrls`]を作る。
    fn blocked_urls(manager: &PluginManager, urls: &[&str]) -> Arc<BlockedUrls> {
        let runtime = tokio::runtime::Runtime::new().unwrap();
        runtime.block_on(async {
            let db = crate::db::test_db().await;
            let blocked = BlockedUrls::load(&db).await.unwrap();
            block(&blocked, &db, manager, urls).await;
            Arc::new(blocked)
        })
    }

    async fn block(blocked: &BlockedUrls, db: &crate::db::Db, manager: &PluginManager, urls: &[&str]) {
        let urls: Vec<String> = urls.iter().map(|url| url.to_string()).collect();
        blocked.add(db, manager, "1", "削除した作品", &urls).await.unwrap();
    }

    fn item(url: &str) -> WorkSummary {
        WorkSummary::new(url, url)
    }

    fn drain(rx: &mut tokio_mpsc::UnboundedReceiver<DownloadEvent>) -> Vec<DownloadEvent> {
        std::iter::from_fn(|| rx.try_recv().ok()).collect()
    }

    /// 作品ごとの結果を、「URL(題名と同じ) → 結果の種類」にする。
    fn results(events: &[DownloadEvent]) -> Vec<(&str, &str)> {
        events
            .iter()
            .filter_map(|event| match event {
                DownloadEvent::ItemExcluded { url, .. } => Some((url.as_str(), "excluded")),
                DownloadEvent::ItemFailed { url, .. } => Some((url.as_str(), "failed")),
                _ => None,
            })
            .collect()
    }

    /// 削除した作品は、強制的な再ダウンロードでも取りに行かない。
    #[test]
    fn blocked_urls_are_skipped_even_when_forced() {
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let downloader = DownloaderRegistry::default().get_or_create(dir.path()).unwrap();
        let (blocked_url, other) = ("https://example.com/1", "https://example.com/2");
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        handle_download(
            &manager,
            downloader,
            vec![item(blocked_url), item(other)],
            true,
            &HashSet::new(),
            &blocked_urls(&manager, &[blocked_url]),
            &Arc::new(AtomicBool::new(false)),
            tx,
        );
        // ダウンロードを試みた場合は、担当するプラグインが無いので失敗になる。
        assert_eq!(results(&drain(&mut rx)), [(blocked_url, "excluded"), (other, "failed")]);
    }

    /// 汎用プラグインをビルドして読み込む(作品の取得中に処理を止めるため、実際に
    /// HTTPを読みに行くプラグインが要る)。
    fn generic_plugin_manager() -> PluginManager {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let status = std::process::Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .current_dir(&root)
            .args([
                "build",
                "--quiet",
                "--release",
                "--target",
                "wasm32-unknown-unknown",
                "-p",
                "scraper-generic",
            ])
            .status()
            .expect("cargoを起動できません");
        assert!(status.success(), "プラグイン(wasm)のビルドに失敗しました");
        let dir = tempfile::tempdir().unwrap();
        std::fs::copy(
            root.join("target/wasm32-unknown-unknown/release/scraper_generic.wasm"),
            dir.path().join("scraper_generic.wasm"),
        )
        .unwrap();
        let manager = PluginManager::load_dir(dir.path(), DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        assert!(manager.load_errors().is_empty(), "{:?}", manager.load_errors());
        manager.set_min_interval_ms(0);
        manager
    }

    /// 実行中にブロックしたURLも、まだ処理していなければ取りに行かない。
    #[test]
    fn a_url_blocked_during_the_run_is_skipped() {
        let manager = generic_plugin_manager();
        let dir = tempfile::tempdir().unwrap();
        let downloader = DownloaderRegistry::default().get_or_create(dir.path()).unwrap();

        // 1件目の取得を受け付けたら知らせ、返事の指示があるまで待つサーバー。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_string();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let _ = arrived_tx.send(path);
                let _ = release_rx.recv();
                let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
            }
        });

        let (first, second) = (format!("{base}/1"), format!("{base}/2"));
        let runtime = tokio::runtime::Runtime::new().unwrap();
        let db = runtime.block_on(crate::db::test_db());
        let blocked = Arc::new(runtime.block_on(BlockedUrls::load(&db)).unwrap());
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        thread::scope(|scope| {
            let run = scope.spawn(|| {
                handle_download(
                    &manager,
                    downloader,
                    vec![item(&first), item(&second)],
                    false,
                    &HashSet::new(),
                    &blocked,
                    &Arc::new(AtomicBool::new(false)),
                    tx,
                );
            });
            let timeout = std::time::Duration::from_secs(30);
            assert_eq!(arrived_rx.recv_timeout(timeout).unwrap(), "/1");
            runtime.block_on(block(&blocked, &db, &manager, &[&second]));
            // 以降の取得は待たせない(ブロックされていなければ2件目も届く)。
            drop(release_tx);
            run.join().unwrap();
        });
        assert_eq!(
            results(&drain(&mut rx)),
            [(first.as_str(), "failed"), (second.as_str(), "excluded")]
        );
        assert!(arrived_rx.try_recv().is_err(), "2件目は取りに行かない");
    }

    /// 削除した作品は一覧の巡回でも既知とみなし、差分のみの巡回が打ち切られるようにする。
    /// 強制的な再ダウンロードでは打ち切らない。
    #[test]
    fn blocked_urls_count_as_known_while_listing() {
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let downloader = DownloaderRegistry::default().get_or_create(dir.path()).unwrap();
        let url = "https://example.com/1";
        let blocked = blocked_urls(&manager, &[url]);
        let (tx, _rx) = tokio_mpsc::unbounded_channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let progress = |skip_known_listing, force| {
            search_phase_progress(&cancel, &tx, &blocked, &downloader, skip_known_listing, force, false)
        };
        assert!(progress(true, false).is_known(url));
        assert!(!progress(true, false).is_known("https://example.com/2"));
        assert!(!progress(true, true).is_known(url));
        assert!(!progress(false, false).is_known(url));
    }

    /// タスクの実行は、始めにブロックしたURLを今のプラグインで正規化し直す。
    #[test]
    fn a_run_recanonicalizes_the_blocked_urls_first() {
        let manager = generic_plugin_manager();
        let dir = tempfile::tempdir().unwrap();
        let url = "http://127.0.0.1:1/1";
        let blocked = blocked_urls(&manager, &[url]);
        blocked.make_stale();
        assert!(!blocked.contains(url));
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        handle_run_task(
            &manager,
            &DownloaderRegistry::default(),
            url.to_string(),
            dir.path().to_path_buf(),
            false,
            false,
            false,
            HashSet::new(),
            &blocked,
            &Arc::new(AtomicBool::new(false)),
            tx,
        );
        assert_eq!(results(&drain(&mut rx)), [(url, "excluded")]);
    }

    /// 作品を取得している間に削除されたら、書き戻さない。
    #[test]
    fn a_work_blocked_during_its_own_download_is_not_saved() {
        let manager = generic_plugin_manager();
        let dir = tempfile::tempdir().unwrap();
        let downloader = DownloaderRegistry::default().get_or_create(dir.path()).unwrap();

        // 作品ページの取得を受け付けたら知らせ、返事の指示があるまで待つサーバー。
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/work", listener.local_addr().unwrap());
        let (arrived_tx, arrived_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let body: &[u8] = if String::from_utf8_lossy(&buf[..n]).starts_with("GET /work ") {
                    let _ = arrived_tx.send(());
                    let _ = release_rx.recv();
                    br#"<title>work</title><img src="/1.png">"#
                } else {
                    b"\x89PNG"
                };
                let head = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = stream.write_all(head.as_bytes());
                let _ = stream.write_all(body);
            }
        });

        let runtime = tokio::runtime::Runtime::new().unwrap();
        let db = runtime.block_on(crate::db::test_db());
        let blocked = Arc::new(runtime.block_on(BlockedUrls::load(&db)).unwrap());
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        thread::scope(|scope| {
            let run = scope.spawn(|| {
                handle_download(
                    &manager,
                    Arc::clone(&downloader),
                    vec![item(&url)],
                    true,
                    &HashSet::new(),
                    &blocked,
                    &Arc::new(AtomicBool::new(false)),
                    tx,
                );
            });
            arrived_rx.recv_timeout(std::time::Duration::from_secs(30)).unwrap();
            runtime.block_on(block(&blocked, &db, &manager, &[&url]));
            release_tx.send(()).unwrap();
            run.join().unwrap();
        });
        assert_eq!(results(&drain(&mut rx)), [(url.as_str(), "excluded")]);
        let downloader = downloader.lock().unwrap();
        assert!(!downloader.is_known(&url) && downloader.failed_urls().is_empty());
        let works = std::fs::read_dir(dir.path().join("127.0.0.1")).into_iter().flatten();
        assert_eq!(works.count(), 0, "作品を置かない");
    }

    #[test]
    fn progress_reporters_answer_whether_a_url_is_blocked() {
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let (tx, _rx) = tokio_mpsc::unbounded_channel();
        let url = "https://example.com/1";
        let channel = ChannelProgress {
            blocked_urls: blocked_urls(&manager, &[url]),
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let item = ItemProgress::new(&channel, None);
        for progress in [&channel as &dyn ProgressReporter, &item] {
            assert!(progress.is_blocked(url));
            assert!(!progress.is_blocked("https://example.com/2"));
        }
    }

    /// 作品を並行にダウンロードする場合、ページ進捗は処理中の作品の合計として送り、
    /// 1件が終わったら残りの作品の合計を送り直す。
    #[test]
    fn parallel_items_report_the_page_progress_of_all_items_in_flight() {
        let (tx, mut rx) = tokio_mpsc::unbounded_channel();
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let channel = ChannelProgress {
            blocked_urls: blocked_urls(&manager, &[]),
            tx,
            cancel: Arc::new(AtomicBool::new(false)),
        };
        let pages = Mutex::new(PageTally::default());
        // 受け取った側(`task_runner::apply_progress_event`/`taskManager.ts`)と同じく、
        // `Total`で進捗を0に戻し、`Progress`で足し、作品の結果で消す。
        let mut bar: Option<(u64, u64)> = None;
        let mut drain = |bar: &mut Option<(u64, u64)>| {
            while let Ok(event) = rx.try_recv() {
                match event {
                    DownloadEvent::Total { total } => *bar = Some((0, total)),
                    DownloadEvent::Progress { delta } => {
                        if let Some((current, _)) = bar {
                            *current += delta;
                        }
                    }
                    DownloadEvent::ItemSucceeded { .. } => *bar = None,
                    _ => {}
                }
            }
        };

        let a = ItemProgress::new(&channel, Some(&pages));
        let b = ItemProgress::new(&channel, Some(&pages));
        a.set_total(10);
        a.inc(3);
        b.set_total(5);
        b.inc(1);
        drain(&mut bar);
        assert_eq!(bar, Some((4, 15)));

        a.finish(DownloadEvent::ItemSucceeded {
            title: "a".into(),
            path: "a.cbz".into(),
        });
        drain(&mut bar);
        assert_eq!(bar, Some((1, 5)), "終わった作品の分は差し引く");

        b.finish(DownloadEvent::ItemSucceeded {
            title: "b".into(),
            path: "b.cbz".into(),
        });
        drain(&mut bar);
        assert_eq!(bar, None);
    }

    /// `run()` の「コマンドごとにcatch_unwindする」ループと同じ構造を
    /// 直接再現し、1件がpanicしても後続のコマンドが処理され続けることを
    /// 確認する(機構そのもののテスト)。
    #[test]
    fn catch_unwind_lets_the_loop_continue_after_a_panic() {
        let commands = vec!["ok-1", "panic", "ok-2"];
        let mut processed = Vec::new();
        let mut panics = 0;

        for cmd in commands {
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if cmd == "panic" {
                    panic!("boom");
                }
                cmd
            }));
            match result {
                Ok(value) => processed.push(value),
                Err(_) => panics += 1,
            }
        }

        assert_eq!(processed, vec!["ok-1", "ok-2"]);
        assert_eq!(panics, 1);
    }
}
