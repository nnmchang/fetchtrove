//! 複数作品ダウンロード時の実行履歴/命名/スキップ判定をまとめた
//! 再利用可能な実行ユニット。CLIの複数URLモードから使う。

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::model::{ScrapedWork, ScraperError, WorkMetadata};
use crate::plugin_manager::{PluginManager, Scraped};
use crate::reporter::ProgressReporter;
use crate::series::Series;
use anyhow::Context;
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::{OnConflict, SimpleExpr};
use sea_orm::{Database, DatabaseConnection, Statement, TransactionTrait};
use serde::{Deserialize, Serialize};

use crate::cbz;
use crate::folder_template;
use crate::folder_use::Writing;
use crate::trash::{TRASH_DIR_NAME, is_in_trash};
use crate::user_folder::{FolderError, require_folder};

pub mod entity {
    pub mod downloads {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "downloads")]
        pub struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub url: String,
            pub path: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    pub mod failures {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "failures")]
        pub struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub url: String,
            pub error: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// 一覧巡回の「ページキャッシュ」オプション([`crate::download::CachedListingItem`]
    /// 参照)向けの永続化テーブル。一覧の対象URL・ページ番号の組ごとに、
    /// そのページで実際に取得した一覧をJSON文字列として保持する。
    ///
    /// `listing_url`を主キーに含めているのは、同じ出力先フォルダ(=同じDB
    /// ファイル)へ向く複数のタスク(=別々のURL)が、ページ番号だけで
    /// キャッシュを共有して互いに無関係な一覧を誤って再利用してしまう事故を
    /// 防ぐため。
    pub mod listing_page_cache {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "listing_page_cache")]
        pub struct Model {
            #[sea_orm(primary_key, auto_increment = false)]
            pub listing_url: String,
            #[sea_orm(primary_key, auto_increment = false)]
            pub page_number: i64,
            pub content_json: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// 一覧で見た作品の掲載日時([`crate::download::BatchDownloader::remember_published_at`])。
    /// 作品ページに日付が無いサイトでも、
    /// 一覧を巡回したことがあれば保存する作品に日付を付けられるようにする。
    pub mod listing_published_at {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "listing_published_at")]
        pub struct Model {
            /// 正規化済みの作品URL(`PluginManager::canonicalize`)。
            #[sea_orm(primary_key, auto_increment = false)]
            pub url: String,
            pub published_at: String,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }

    /// 作品ページを見て、本体がまだ取得元に無かった作品([`crate::plugin_manager::Scraped::Pending`])。
    /// 一覧でも取得待ちと分かっている間は、作品ページを開かずに取得待ちとする
    /// (`BatchDownloader::pending`参照)。本文に外部リンクがあって本文だけの作品を
    /// 仮に保存した場合は、その保存先を`path`に持つ。
    pub mod pending_works {
        use sea_orm::entity::prelude::*;

        #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
        #[sea_orm(table_name = "pending_works")]
        pub struct Model {
            /// 正規化済みの作品URL(`PluginManager::canonicalize`)。
            #[sea_orm(primary_key, auto_increment = false)]
            pub url: String,
            pub reason: String,
            pub path: Option<String>,
        }

        #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
        pub enum Relation {}

        impl ActiveModelBehavior for ActiveModel {}
    }
}

use entity::downloads::{ActiveModel as DownloadActiveModel, Column as DownloadColumn, Entity as Downloads};
use entity::failures::{ActiveModel as FailureActiveModel, Column as FailureColumn, Entity as Failures};
use entity::listing_page_cache::{
    ActiveModel as ListingPageCacheActiveModel, Column as ListingPageCacheColumn, Entity as ListingPageCache,
};
use entity::listing_published_at::{
    ActiveModel as ListingPublishedAtActiveModel, Column as ListingPublishedAtColumn, Entity as ListingPublishedAt,
};
use entity::pending_works::{
    ActiveModel as PendingWorkActiveModel, Column as PendingWorkColumn, Entity as PendingWorks,
};

/// 一覧巡回の「ページキャッシュ」機能でやり取りする1件分の軽量メタデータ。
/// DB(JSON)への永続化用の型で、`fetchtrove-web`側で
/// [`crate::model::WorkSummary`]と相互に変換する(`worker.rs`参照)。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CachedListingItem {
    pub url: String,
    pub title: String,
    pub thumbnail_url: Option<String>,
    pub author: Option<String>,
    #[serde(default)]
    pub description: Option<String>,
    #[serde(default)]
    pub published_at: Option<String>,
}

/// 出力先直下に置く、ダウンロード履歴のDB。
const HISTORY_DB_FILE_NAME: &str = ".comic-scraper-downloaded.sqlite3";

/// 1件のダウンロード失敗理由。
#[derive(Debug)]
pub enum DownloadItemError {
    Scrape(String),
    Write(String),
    /// HTTP 404等、恒久的に取得不可能と判断できる失敗。呼び出し側
    /// (Web版)がこの種別を見て「除外」候補として案内できるよう、
    /// `Scrape`とは別に区別して保持する。
    NotFound(String),
    /// 取得元にまだ本体が無く、今は取得できない(`ScraperError::NotYetAvailable`)。
    /// 失敗ではないため失敗履歴には記録しない(以前の失敗の記録があれば消す)。
    NotYetAvailable {
        item: String,
        reason: String,
        /// 本文に外部リンクがあったため、本文だけの作品を仮に保存した先(以前の実行で
        /// 保存したものを含む)。
        saved: Option<PathBuf>,
    },
    /// 取得元に作品としての中身が元々無い(`ScraperError::NothingToDownload`)。
    /// 失敗ではないため失敗履歴には記録しない(以前の失敗の記録があれば消す)。
    NothingToDownload {
        item: String,
        reason: String,
    },
}

impl fmt::Display for DownloadItemError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            DownloadItemError::Scrape(e) => write!(f, "スクレイピングに失敗しました: {e}"),
            DownloadItemError::Write(e) => write!(f, "作品の書き出しに失敗しました: {e}"),
            DownloadItemError::NotFound(e) => write!(f, "見つかりませんでした: {e}"),
            DownloadItemError::NotYetAvailable { item, reason, .. } => {
                write!(f, "{item} はまだ取得できません({reason})")
            }
            DownloadItemError::NothingToDownload { item, reason } => {
                write!(f, "{item} に取得するものはありません({reason})")
            }
        }
    }
}

impl std::error::Error for DownloadItemError {}

/// 複数作品を1つの出力ディレクトリへダウンロードする際の、実行履歴
/// (どのURLをどのファイルに保存済みか)とファイル名の重複回避をまとめて
/// 管理する。出力ディレクトリ直下にSQLiteのマニフェストファイル
/// (`.comic-scraper-downloaded.sqlite3`)を作り、再実行時にはそこから
/// 履歴を読み込むことで既にダウンロード済みの作品をスキップできる。
///
/// 呼び出し側(CLI)は同期処理のままで良いよう、DBアクセス(SeaORM)は
/// 内部に持つ小さなTokioランタイム上で完結させている。
///
/// 旧バージョンが使っていたタブ区切りマニフェスト
/// (`.comic-scraper-downloaded.tsv`)が残っている場合は、初回のみそこから
/// 履歴を取り込む。
///
/// 「既に収集済みでも再ダウンロードする(force)」かどうかはここでは
/// 保持しない。同じ`output_dir`に対するインスタンスを複数の実行主体
/// (Web版では実行のたびにではなく、`output_dir`単位で使い回す
/// レジストリ経由で共有する。詳細は呼び出し元のコメント参照)が共有
/// できるようにするためで、forceの要否は実行ごとに異なりうるため
/// 呼び出し側([`Self::already_downloaded`]/[`Self::is_known`]を
/// 呼ぶ前にforce時は呼ばない)で判断させる。
pub struct BatchDownloader {
    output_dir: PathBuf,
    rt: tokio::runtime::Runtime,
    db: DatabaseConnection,
    /// このバッチ内で既に選んだファイル名(小文字にそろえたもの)。保存先の
    /// フォルダ(`output_dir`の下の、[`folder_template`]で決まるフォルダ。
    /// 既定は`<domain>/<作者>`)ごとに別々に管理する
    /// (ディレクトリのパス→名前集合)。異なるフォルダに保存されるものは、
    /// 同じ名前を選んでも実際には衝突しない。
    used_names: HashMap<PathBuf, HashSet<String>>,
    /// 起動時に1回だけ読み込んだキャッシュ(URL→保存先パス)。
    /// [`Self::already_downloaded`]/[`Self::is_known`]は一覧の全件・巡回の
    /// 各ページ全件に対して呼ばれるため、都度問い合わせると(特に既存件数が
    /// 多いライブラリの2回目以降の実行で)往復回数が線形に積み上がり顕著に
    /// 遅くなる。書き込みは`download_one`経由のみなので、このプロセス内では
    /// ここを更新すればDBとの整合性は保てる。
    ///
    /// `downloads`テーブル(URL→そのダウンロード実行時点の絶対パス)と、
    /// [`crate::library::source_url_index`](cbzに埋め込まれたURLから
    /// 作る索引)の2つをマージしたもの。前者だけだと、記録された絶対パスは
    /// 記録時点の実行環境に依存するため、同じ`output_dir`を別環境(開発時の
    /// `cargo run`とDocker Composeコンテナ等)から見ると絶対パスの前置きが
    /// 食い違い、実在するファイルを「未ダウンロード」と誤判定しうる。後者は
    /// ファイル自身に埋め込まれたURLを見るためそのような環境依存が無く、
    /// 手動でコピー/移動してきたcbzも拾える。両者をマージするのは、
    /// 索引がまだ埋め込みURLを拾えていない(旧バージョンで書き出された
    /// URLなしのcbz等)場合のフォールバックとして前者を残すため。
    known: HashMap<String, String>,
    /// 作品ページを見て、本体がまだ取得元に無かった作品(URL→仮に保存した本文だけの
    /// 作品のパス。保存していなければ`None`)と理由。起動時に1回だけ読み込む。
    ///
    /// 仮に保存した作品は取得済みとしない(`known`から除く)。本体が取り込まれたら
    /// 作り直すため。一覧でも取得待ちと分かっている作品は、ここにあれば作品ページを
    /// 開かずに取得待ちとする(未アーカイブの投稿を実行のたびに1件ずつ調べ直さない)。
    pending: HashMap<String, (String, Option<String>)>,
    /// `output_dir`直下、およびその下の保存先フォルダに実在するファイル名の
    /// 集合(ディレクトリは区別せず、名前だけをまとめて持つ)。起動時に
    /// `read_dir`で1回だけ読み込む。[`Self::already_downloaded`]/
    /// [`Self::is_known`]は履歴の件数ぶん「ファイルが実際に残っているか」を
    /// 確認する必要があり、これを都度`Path::exists`(=stat)で行うと、9p
    /// (WSL2のWindowsドライブマウント等)のようにstatが高コストな
    /// ファイルシステム上では既存件数に比例して致命的に遅くなる(実測:
    /// 同条件でstat 2000回に約88秒。`read_dir`によるディレクトリ一覧の
    /// 一括取得は0.2秒)。
    ///
    /// ディレクトリを区別しないのは、DBに記録された絶対パスが記録時点の
    /// 実行環境に依存するため(`known`のdoc参照)。ドメインが違えば同名の
    /// ファイルはまず衝突しないため、名前だけの緩い判定でも実用上問題ない。
    existing_file_names: HashSet<std::ffi::OsString>,
    /// [`download_shared`]でダウンロード中のURL。同じURLを複数の実行が同時に
    /// ダウンロードしないよう、後から来た方はこれが外れるまで待つ。
    in_flight: HashSet<String>,
    /// [`download_shared`]で書き出し中の作品が`also_covers`でカバーする他のURL
    /// (→書き出し中の作品のURL)。書き出しが履歴に記録されるまでの間に、同じ
    /// グループの別の作品を重ねて書き出さないよう、これに含まれるURLは待たせる。
    writing: HashMap<String, String>,
    /// ダウンロード中の一時ファイル(ページ・動画・書き出し途中のcbz等)を置く
    /// 作業フォルダ(`output_dir`直下の[`crate::staging::STAGING_DIR_NAME`]の下)。
    staging: crate::staging::StagingDir,
}

/// [`BatchDownloader::try_new_with_progress`]が知らせる、読み込みの段階。
/// いずれも総量が事前に分からないため、段階だけを知らせる。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoadStep {
    /// ダウンロード履歴DBを開いて読み込む。
    OpenHistory,
    /// ライブラリの索引から、cbzに埋め込まれたURLを読み込む。
    ReadLibraryIndex,
    /// 出力先フォルダのファイル名一覧を走査する(作品数が多いと一番長い)。
    ScanFiles,
}

impl BatchDownloader {
    /// `output_dir` 直下のマニフェストファイルからこれまでの実行履歴を
    /// 読み込む。
    ///
    /// 出力先が読み取り専用/DBがロックされている等で失敗しうるため
    /// `Result` を返す(以前は `expect()` でこのスレッドごとpanicしていた —
    /// Web版ではワーカースレッドの`catch_unwind`が拾うため即プロセスが
    /// 落ちることはないが、そのコマンド全体が「詳細不明のpanic」としか
    /// 呼び出し元に伝わらなかった)。
    pub fn try_new(output_dir: PathBuf) -> anyhow::Result<Self> {
        Self::try_new_with_progress(output_dir, &|_| {})
    }

    /// [`Self::try_new`]と同じだが、読み込みの各段階に入るたびに`on_step`を呼ぶ
    /// (大きなライブラリでは時間がかかるため、Web版で進み具合を見せる用)。
    pub fn try_new_with_progress(output_dir: PathBuf, on_step: &dyn Fn(LoadStep)) -> anyhow::Result<Self> {
        on_step(LoadStep::OpenHistory);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .context("Tokioランタイムの起動に失敗しました")?;

        let db_path = output_dir.join(HISTORY_DB_FILE_NAME);
        let db = rt.block_on(async {
            // ワーカースレッドプール(fetchtrove-web)化により、同じ
            // 出力先フォルダ(既定の"output"など)へ向けた複数のダウンロード/
            // タスク実行が別スレッドから同時に `BatchDownloader::try_new` を
            // 呼び、同じsqliteファイルへ並行アクセスしうる。WALモード +
            // busy_timeoutで、書き込みが競合した際は即エラーにせず
            // 待ってからリトライさせる。
            let mut options = crate::library::sqlite_file_options(&db_path, |opts| opts);
            options.max_connections(1).sqlx_logging(false);
            let db = Database::connect(options)
                .await
                .context("ダウンロード履歴DBを開けませんでした")?;
            db.execute_unprepared("PRAGMA journal_mode = WAL;")
                .await
                .context("ダウンロード履歴DBの初期化に失敗しました")?;
            db.execute_unprepared("PRAGMA busy_timeout = 10000;")
                .await
                .context("ダウンロード履歴DBの初期化に失敗しました")?;

            db.execute_unprepared("CREATE TABLE IF NOT EXISTS downloads (url TEXT PRIMARY KEY, path TEXT NOT NULL)")
                .await
                .context("ダウンロード履歴DBの初期化に失敗しました")?;

            db.execute_unprepared("CREATE TABLE IF NOT EXISTS failures (url TEXT PRIMARY KEY, error TEXT NOT NULL)")
                .await
                .context("失敗履歴DBの初期化に失敗しました")?;

            // 旧スキーマ(`page_number`のみが主キーで`listing_url`が無い)のままだと、
            // 同じ出力先フォルダへ向く別タスク(=別URL)同士でページキャッシュが
            // 混線してしまう。新スキーマへは値を引き継ぐ意味が無い(単なる
            // キャッシュなので消えても次回のクロールで再取得されるだけ)ため、
            // 作り直す。
            drop_legacy_listing_page_cache_table(&db).await?;
            db.execute_unprepared(
                "CREATE TABLE IF NOT EXISTS listing_page_cache (\
                    listing_url TEXT NOT NULL, \
                    page_number INTEGER NOT NULL, \
                    content_json TEXT NOT NULL, \
                    PRIMARY KEY (listing_url, page_number)\
                )",
            )
            .await
            .context("一覧ページキャッシュDBの初期化に失敗しました")?;

            db.execute_unprepared(
                "CREATE TABLE IF NOT EXISTS listing_published_at (url TEXT PRIMARY KEY, published_at TEXT NOT NULL)",
            )
            .await
            .context("掲載日時DBの初期化に失敗しました")?;

            db.execute_unprepared(
                "CREATE TABLE IF NOT EXISTS pending_works (url TEXT PRIMARY KEY, reason TEXT NOT NULL, path TEXT)",
            )
            .await
            .context("取得待ちの作品のDBの初期化に失敗しました")?;

            migrate_legacy_tsv_manifest(&db, &output_dir).await;

            anyhow::Ok(db)
        })?;

        let mut known: HashMap<String, String> = rt
            .block_on(Downloads::find().all(&db))
            .context("ダウンロード履歴の読み込みに失敗しました")?
            .into_iter()
            .map(|m| (m.url, m.path))
            .collect();
        // cbzに埋め込まれたURL(`ComicInfo.xml`の`Web`タグ)からの索引で
        // 補完/上書きする(struct docの`known`参照)。索引化(実質「一覧更新」
        // 相当)自体が失敗しても、`downloads`テーブル側の履歴だけで動作は
        // 継続できるため、ここではエラーにせず警告に留める。
        on_step(LoadStep::ReadLibraryIndex);
        match crate::library::source_url_index(&output_dir) {
            Ok(index) => {
                for (url, path) in index {
                    known.insert(url, path.display().to_string());
                }
            }
            Err(e) => {
                eprintln!("警告: ライブラリ索引からのダウンロード履歴の補完に失敗しました: {e}");
            }
        }

        let pending: HashMap<String, (String, Option<String>)> = rt
            .block_on(PendingWorks::find().all(&db))
            .context("取得待ちの作品の読み込みに失敗しました")?
            .into_iter()
            .map(|m| (m.url, (m.reason, m.path)))
            .collect();
        // 仮に保存した本文だけの作品も、cbzに埋め込まれたURLから取得済みとして
        // 拾われるため除く。
        for url in pending.keys() {
            known.remove(url);
        }

        on_step(LoadStep::ScanFiles);
        let existing_file_names = scan_existing_file_names(&output_dir);
        // 作るときに、異常終了で残った以前の作業フォルダも片付ける。
        let staging =
            crate::staging::StagingDir::create_in(&output_dir).context("一時ファイル用のフォルダを作れませんでした")?;

        Ok(Self {
            output_dir,
            rt,
            db,
            used_names: HashMap::new(),
            in_flight: HashSet::new(),
            writing: HashMap::new(),
            known,
            pending,
            existing_file_names,
            staging,
        })
    }

    /// `output_dir`・その下の保存先フォルダのファイル名一覧のスナップショット
    /// ([`Self::existing_file_names`])を読み直す。インスタンスが
    /// `output_dir`単位で使い回される(Web版のレジストリ)場合、
    /// 起動時の1回きりでは以降の外部からのファイル削除に永久に
    /// 追従できなくなるため、実行のたび(検索フェーズ開始前など)に
    /// 呼び出して最新化する。
    pub fn refresh_existing_file_names(&mut self) {
        self.existing_file_names = scan_existing_file_names(&self.output_dir);
    }

    /// `path`が実際に存在するかを判定する。まずファイル名だけを
    /// [`Self::existing_file_names`]と照合し(メモリ上で済む)、ヒットしなければ
    /// `Path::exists`にフォールバックする。
    ///
    /// `existing_file_names`は起動時に読み込んだスナップショットなので、
    /// 同一インスタンス(=1回のプロセス実行/1回のタスク実行)の途中で
    /// ファイルが外部から削除されても、それには追従しない
    /// (次にこのディレクトリへ`BatchDownloader::try_new`する時には
    /// 読み込み直されるため反映される)。1回の実行中にダウンロード先の
    /// ファイルが手動で消される状況は極めて稀な一方、これを都度
    /// `Path::exists`(=stat)で確認すると、9p(WSL2のWindowsドライブ
    /// マウント等)のようなファイルシステムでは既存件数に比例して
    /// 致命的に遅くなるため、この設計を選んでいる。
    ///
    /// ゴミ箱の中のものは、無いものとして扱う([`Self::trash_known`])。
    fn file_exists(&self, path: &Path) -> bool {
        if is_in_trash(&path.to_string_lossy()) {
            return false;
        }
        if path
            .file_name()
            .is_some_and(|name| self.existing_file_names.contains(name))
        {
            return true;
        }
        path.exists()
    }

    /// `item_url` が既にダウンロード済みで、かつそのファイルが実際に
    /// 存在する場合、保存先パスを返す。
    ///
    /// 「force(既存を無視して常に再ダウンロード)」の判断はここでは
    /// 行わない。呼び出し側がforce時はこのメソッド自体を呼ばないこと
    /// (構造体ドキュメント参照)。
    pub fn already_downloaded(&mut self, item_url: &str) -> Option<PathBuf> {
        let path = self.known.get(item_url)?;
        let existing = PathBuf::from(path);
        if !self.file_exists(&existing) {
            return None;
        }
        let domain_dir = existing.parent().unwrap_or(&self.output_dir).to_path_buf();
        self.used_names
            .entry(domain_dir)
            .or_default()
            .insert(file_stem_name(&existing).to_lowercase());
        Some(existing)
    }

    /// [`Self::already_downloaded`]の副作用(ファイル名衝突回避用の
    /// `used_names`更新)無しの版。一覧巡回の早期打ち切り判定
    /// (`ProgressReporter::is_known`)のように、実際にその1件を
    /// このバッチで処理する予定が無い問い合わせに使う。
    pub fn is_known(&self, item_url: &str) -> bool {
        self.known
            .get(item_url)
            .is_some_and(|path| self.file_exists(Path::new(path)))
    }

    /// `item_url`の保存先として記録された作品が、実際にはもう無いか。[`Self::file_exists`]は
    /// 名前だけで済ませるので、削除した直後や、同じ名前の作品が別のフォルダにあるときに
    /// 確かめる。
    ///
    /// 保存先のドライブが外れているだけかもしれないとき(履歴DBか作品のフォルダが見えない)と、
    /// 別の環境で記録されたパスのときは、無くなったとはみなさない。
    fn is_gone(&self, item_url: &str) -> bool {
        let Some(path) = self.known.get(item_url).map(Path::new) else {
            return false;
        };
        self.record_of(path).is_some()
            && self.output_dir.join(HISTORY_DB_FILE_NAME).is_file()
            && path.parent().is_some_and(Path::is_dir)
            && !cbz::is_occupied(path)
    }

    /// 作品を`from`からゴミ箱の`trashed`([`crate::trash::trashed_path`])へ移したことを、
    /// メモリ上の履歴に反映する。DBの方は[`repoint_history`]で直す(`urls`も同じもの)。
    ///
    /// `from`を指したままにすると、同じ名前で別の作品が保存されたときに、ブロックを解除
    /// しても取得済みとみなされ、どちらの作品の行かも区別できなくなる。
    ///
    /// 索引を使うので、[`crate::library::unindex_work`]の後に呼ぶこと。
    pub fn trash_known(&mut self, from: &Path, trashed: &Path, urls: &[String]) {
        let record = self
            .record_of(from)
            .unwrap_or_else(|| WorkRecord::outside(from, &self.output_dir));
        let urls = repointed_urls(from, trashed, urls);
        // 同じURLの作品がほかにもあれば、取得済みのまま。読み直したときも索引から補われる。
        let others = crate::library::indexed_works_of(&self.output_dir, urls).unwrap_or_else(|e| {
            eprintln!("警告: 同じURLの作品を索引から探せませんでした: {e:#}");
            HashMap::new()
        });
        let trashed = trashed.display().to_string();
        for url in urls {
            if let Some(path) = self.known.get_mut(url)
                && record.matches(path)
            {
                *path = others
                    .get(url)
                    .map_or_else(|| trashed.clone(), |other| other.display().to_string());
            }
            if let Some((_, Some(path))) = self.pending.get_mut(url)
                && record.matches(path)
            {
                path.clone_from(&trashed);
            }
        }
    }

    /// フォルダを`from`から`to`へ改名した(し終えている)ことを、メモリ上の履歴に反映する。DBの方は
    /// [`rename_folder_in_history`]で直す。
    pub fn rename_known(&mut self, from: &Path, to: &Path) {
        let record = self
            .record_of(from)
            .unwrap_or_else(|| WorkRecord::outside(from, &self.output_dir));
        let pending = self.pending.values_mut().filter_map(|(_, path)| path.as_mut());
        for path in self.known.values_mut().chain(pending) {
            if let Some(renamed) = record.renamed(path, to) {
                *path = renamed;
            }
        }
        // 選んだ名前は、改名したフォルダの中では、実際にあるファイルから分かる。
        self.used_names
            .retain(|dir, _| record.renamed(&dir.join("_").to_string_lossy(), to).is_none());
    }

    /// 履歴に記録されたパスが作品`work`を指すかを調べるもの。`work`が出力先の外なら`None`
    /// (外へ移した作品は[`WorkRecord::outside`]で調べる)。
    fn record_of(&self, work: &Path) -> Option<WorkRecord> {
        // 出力先は相対パス(既定の`output`など)のことがあり、`work`は正規化されたパスで届く。
        WorkRecord::new(work, &self.output_dir).or_else(|| {
            let canonical = std::fs::canonicalize(&self.output_dir).ok()?;
            WorkRecord::new(work, &canonical)
        })
    }

    /// 作品を`from`から`to`へ移したことを、メモリ上の履歴に反映する。DBの方は
    /// [`repoint_history`]で直す(`urls`も同じもの)。ゴミ箱を指しているもの
    /// ([`Self::trash_known`])も`to`へ直すので、復元にも使う(DBの方は[`restore_history`])。
    ///
    /// `to`の作品に埋め込まれたURLをまだ知らなければ、作成時に索引から拾うのと同じように
    /// 取得済みとして足す(作品がゴミ箱にある間に作られたインスタンス向け。`from`と`to`は
    /// 同じでもよい)。
    pub fn repoint_known(&mut self, from: &Path, to: &Path, urls: &[String]) {
        let own_record = self.record_of(from);
        let is_outside = own_record.is_none();
        let record = own_record.unwrap_or_else(|| WorkRecord::outside(from, &self.output_dir));
        // 履歴に無くても、埋め込まれたURLから取得済みとみなしている(`known`参照)ことがある。
        // `from`に別の作品があれば、その作品が兼ねているURLかもしれないので変えない。
        let source_url = crate::library::source_url_of(to);
        let embedded = source_url.as_ref().filter(|_| !cbz::is_occupied(from));
        let to_str = to.display().to_string();
        for url in repointed_urls(from, to, urls).iter().chain(embedded) {
            if let Some(path) = self.known.get_mut(url)
                && record.matches(path)
            {
                path.clone_from(&to_str);
            }
            if let Some((_, Some(path))) = self.pending.get_mut(url)
                && record.matches(path)
            {
                path.clone_from(&to_str);
            }
        }
        for url in urls.iter().chain(&source_url) {
            if let Some(path) = self.known.get_mut(url)
                && is_in_trash(path)
            {
                path.clone_from(&to_str);
            }
            if let Some((_, Some(path))) = self.pending.get_mut(url)
                && is_in_trash(path)
            {
                path.clone_from(&to_str);
            }
        }
        // 外にある作品は、ここから移したもの(上で直した)でなければ関係ない。
        if is_outside {
            return;
        }
        // `from`に取り直した同じ作品があれば、そちらのURLとみなす([`repointed_urls`]と同じ)。
        let is_taken = from != to && source_url.is_some() && crate::library::source_url_of(from) == source_url;
        if let Some(url) = source_url.filter(|url| !is_taken && !self.pending.contains_key(url)) {
            self.known.entry(url).or_insert(to_str);
        }
        if let Some(name) = to.file_name() {
            self.existing_file_names.insert(name.to_os_string());
        }
    }

    /// 1件をスクレイピングして作品(cbz・作品フォルダ)として書き出し、成功したら実行履歴に記録する。
    /// 失敗した場合はその理由を失敗履歴に記録し、[`Self::failed_urls`] や
    /// 次回実行時の `--retry-failed` で後から再試行できるようにする。
    ///
    /// 通信の間も`self`を占有する。複数スレッドから同じインスタンスを使う場合は、
    /// 通信の間はロックを外す[`download_shared`]を使うこと。
    pub fn download_one(
        &mut self,
        manager: &PluginManager,
        item_url: &str,
        progress: &dyn ProgressReporter,
    ) -> Result<PathBuf, DownloadItemError> {
        // 一時ファイルは作業フォルダにまとめる。出力先と同じファイルシステム
        // (`output_dir`の下)なので、作品フォルダへの書き出しはコピーではなく
        // 移動で済む。
        let staging_dir = self.staging.path().to_path_buf();
        let scraped = manager.scrape_into(item_url, Some(&staging_dir), progress);
        let mut work = self.scraped(item_url, scraped)?;
        let copies = self.previous_copies(item_url, &work.metadata.source_url);
        inherit_series(&mut work.metadata, item_url, &copies);
        self.drop_pending(item_url, &work.metadata.source_url);
        let path = self.reserve_path(manager, item_url, &mut work)?;
        let also_covers = work.metadata.also_covers.clone();
        if let Err(e) = cbz::write_work_in(&path, work, Some(&staging_dir)) {
            return Err(self.fail(item_url, DownloadItemError::Write(format!("{e:#}"))));
        }
        self.commit(item_url, &path, &also_covers);
        index_written_work(&path);
        Ok(path)
    }

    /// スクレイピングの結果を受け取り、失敗なら失敗履歴に記録する。
    fn scraped(
        &mut self,
        item_url: &str,
        result: Result<ScrapedWork, ScraperError>,
    ) -> Result<ScrapedWork, DownloadItemError> {
        result.map_err(|e| {
            let err = match e {
                ScraperError::NotFound(msg) => DownloadItemError::NotFound(msg.to_string()),
                ScraperError::NotYetAvailable { item, reason } => {
                    // 以前は失敗として記録していた(同じ状態を区別できなかった)分も消す。
                    self.clear_failure(item_url);
                    return DownloadItemError::NotYetAvailable {
                        item,
                        reason,
                        saved: None,
                    };
                }
                ScraperError::NothingToDownload { item, reason } => {
                    self.clear_failure(item_url);
                    return DownloadItemError::NothingToDownload { item, reason };
                }
                e => DownloadItemError::Scrape(e.to_string()),
            };
            self.fail(item_url, err)
        })
    }

    /// 同じURLの作品を前に保存した場所(仮に保存したものを含む)。もう無いこともあり、別の
    /// 作品に替わっていることもある。
    fn previous_copies(&self, item_url: &str, source_url: &str) -> Vec<PathBuf> {
        let known = [item_url, source_url].into_iter().filter_map(|url| self.known.get(url));
        let pending = self.pending.get(item_url).and_then(|(_, path)| path.as_ref());
        known.chain(pending).map(PathBuf::from).collect()
    }

    /// `err`を失敗履歴に記録して、そのまま返す。
    fn fail(&mut self, item_url: &str, err: DownloadItemError) -> DownloadItemError {
        self.record_failure(item_url, &err.to_string());
        err
    }

    /// 作品ページに日付が無ければ、一覧で見た日付で補う(保存先フォルダの
    /// テンプレートが日付を使うことがあるため、保存先を決める前に呼ぶ)。
    fn fill_published_at(&self, item_url: &str, work: &mut ScrapedWork) {
        if work.metadata.published_at.is_none() {
            work.metadata.published_at = self.remembered_published_at(item_url);
        }
    }

    /// スクレイピングした作品の保存先を決め、その名前を予約する(このインスタンスの
    /// 他の書き出しが同じ名前を選ばないようにする)。保存先フォルダもここで作る。
    ///
    /// フォルダの作成・読み取りの間も`self`を占有する。[`download_shared`]は、
    /// その部分([`prepare_work_dir`])をロックの外で行い、[`Self::reserve_in`]だけを
    /// ロックの中で呼ぶ。
    fn reserve_path(
        &mut self,
        manager: &PluginManager,
        item_url: &str,
        work: &mut ScrapedWork,
    ) -> Result<PathBuf, DownloadItemError> {
        self.fill_published_at(item_url, work);
        let target = prepare_work_dir(destination_dir(
            &self.output_dir,
            manager,
            None,
            item_url,
            &work.metadata,
        ))
        .map_err(|e| self.fail(item_url, e))?;
        Ok(self.reserve_in(&target, &work.metadata.title, |stem| cbz::output_name(stem, work)))
    }

    /// [`prepare_work_dir`]で用意した保存先フォルダの中で作品の名前を決め、予約する。
    /// メモリ上の処理だけで、ファイルシステムにはアクセスしない。
    fn reserve_in(&mut self, target: &WorkDir, title: &str, to_file_name: impl Fn(&str) -> String) -> PathBuf {
        let used = self.used_names.entry(target.dir.clone()).or_default();
        unique_output_path(&target.dir, title, to_file_name, used, &target.existing)
    }

    /// 一時ファイルを置く作業フォルダ(出力先と同じファイルシステム)。
    pub fn staging_path(&self) -> &Path {
        self.staging.path()
    }

    /// 書き出しが済んだ作品を実行履歴に記録し、失敗履歴から外す。
    ///
    /// 書き出した作品が`WorkMetadata::also_covers`経由で他のURLも実質的に
    /// カバーしている場合(親子の投稿等、1回のダウンロードで
    /// 複数のURL分の内容を1つのcbzにまとめる場合)、それらのURLも同じ保存先
    /// として記録する。これが無いと、グループの各メンバーが(タグ検索結果等から)
    /// 別々に一覧・一括ダウンロードの対象へ入っていた場合、`already_downloaded`/
    /// `is_known`ではそのURLを拾えず、同じ内容が重複してダウンロード・
    /// 保存されてしまう。
    ///
    /// 記録は1つのトランザクションにまとめる。[`download_shared`]は共有の
    /// ロックを握ったままここを呼ぶため、URLごとの書き込みを個別にコミット
    /// (=そのたびにディスクへ同期)すると、その間は同じ出力先へ向かう他の
    /// 作品の保存がすべて待たされる。
    fn commit(&mut self, item_url: &str, path: &Path, also_covers: &[String]) {
        let path_str = path.display().to_string();
        let urls: Vec<&str> = std::iter::once(item_url)
            .chain(
                also_covers
                    .iter()
                    .map(String::as_str)
                    .filter(|alias| *alias != item_url),
            )
            .collect();
        let result = self.rt.block_on(async {
            let txn = self.db.begin().await?;
            for &url in &urls {
                let am = DownloadActiveModel {
                    url: Set(url.to_owned()),
                    path: Set(path_str.clone()),
                };
                Downloads::insert(am)
                    .on_conflict(
                        OnConflict::column(DownloadColumn::Url)
                            .update_column(DownloadColumn::Path)
                            .to_owned(),
                    )
                    .exec(&txn)
                    .await?;
                Failures::delete_by_id(url.to_owned()).exec(&txn).await?;
            }
            txn.commit().await
        });
        if let Err(e) = result {
            eprintln!("警告: ダウンロード履歴の記録に失敗しました: {e}");
        }
        for url in urls {
            self.known.insert(url.to_string(), path_str.clone());
        }
        if let Some(name) = path.file_name() {
            self.existing_file_names.insert(name.to_os_string());
        }
    }

    /// 以前に作品ページを見て取得待ちと記録した作品なら、その理由と、仮に保存した
    /// 本文だけの作品のパス(今も実在するもの)を返す。仮に保存した作品がゴミ箱にあれば、
    /// 作品ページから見直すよう`None`にする。
    fn pending_for(&self, item_url: &str) -> Option<(String, Option<PathBuf>)> {
        let (reason, path) = self.pending.get(item_url)?;
        if path.as_deref().is_some_and(is_in_trash) {
            return None;
        }
        let saved = path.as_deref().map(PathBuf::from).filter(|path| self.file_exists(path));
        Some((reason.clone(), saved))
    }

    /// `item_url`が取得待ちと記録されているか(仮に保存した作品があっても取得済みではない)。
    pub fn is_pending(&self, item_url: &str) -> bool {
        self.pending.contains_key(item_url)
    }

    /// 作品ページを見て、本体がまだ取得元に無かったことを記録する(`path`は仮に保存した
    /// 本文だけの作品)。
    fn record_pending(&mut self, item_url: &str, reason: &str, path: Option<&Path>) {
        let path = path.map(|path| path.display().to_string());
        let am = PendingWorkActiveModel {
            url: Set(item_url.to_string()),
            reason: Set(reason.to_string()),
            path: Set(path.clone()),
        };
        let result = self.rt.block_on(
            PendingWorks::insert(am)
                .on_conflict(
                    OnConflict::column(PendingWorkColumn::Url)
                        .update_columns([PendingWorkColumn::Reason, PendingWorkColumn::Path])
                        .to_owned(),
                )
                .exec(&self.db),
        );
        if let Err(e) = result {
            eprintln!("警告: 取得待ちの作品の記録に失敗しました: {e}");
        }
        self.pending.insert(item_url.to_string(), (reason.to_string(), path));
        // 以前は失敗として記録していた(同じ状態を区別できなかった)分も消す。
        self.clear_failure(item_url);
    }

    /// 取得待ちの記録と、仮に保存した本文だけの作品を消す。本体が取れて作品を
    /// 書き出す直前に呼ぶ。先に消すのは、同じ名前で書き出せるようにするため
    /// (隣の`<作品名>.files/`に落とした外部リンクのファイルを、そのまま引き継ぐ)。
    /// 書き出しに失敗しても、本体は次の実行で改めて取得される。`source_url`は、取れた作品に
    /// プラグインが付けた取得元URL([`remove_pending_work`]の確認に使う)。
    fn drop_pending(&mut self, item_url: &str, source_url: &str) {
        if let Some(path) = self.take_pending(item_url) {
            remove_pending_work(&path, [item_url, source_url]);
        }
    }

    /// [`Self::drop_pending`]のうち、記録を消す部分。仮に保存した本文だけの作品が
    /// あればそのパスを返すので、呼び出し側が[`remove_pending_work`]で消すこと
    /// ([`download_shared`]は、ファイルの削除を共有のロックの外で行う)。
    fn take_pending(&mut self, item_url: &str) -> Option<PathBuf> {
        let (_, path) = self.pending.remove(item_url)?;
        let result = self
            .rt
            .block_on(PendingWorks::delete_by_id(item_url.to_string()).exec(&self.db));
        if let Err(e) = result {
            eprintln!("警告: 取得待ちの作品の記録の削除に失敗しました: {e}");
        }
        // 利用者が削除したものは、復元できるよう残す。
        let path = PathBuf::from(path.filter(|path| !is_in_trash(path))?);
        // 消せなかった場合も、保存先フォルダを読み直したときに実在する名前として
        // 避けられるので、同じ名前を使えるようにしておいてよい。
        if let Some(name) = path.file_name() {
            self.existing_file_names.remove(name);
        }
        if let Some(names) = path.parent().and_then(|dir| self.used_names.get_mut(dir)) {
            names.remove(&file_stem_name(&path).to_lowercase());
        }
        Some(path)
    }

    /// 一覧で見た作品の掲載日時を覚えておく(`(正規化済みの作品URL, 掲載日時)`)。
    /// [`Self::download_one`]は、作品の取得結果に日付が無いとき(作品ページに
    /// 日付が載っていないサイト)にこれで補う。同じURLは新しい値で上書きする
    /// (再掲載で日付が変わった場合など)。
    pub fn remember_published_at<'a>(&self, items: impl IntoIterator<Item = (&'a str, &'a str)>) {
        let models: Vec<ListingPublishedAtActiveModel> = items
            .into_iter()
            .map(|(url, published_at)| ListingPublishedAtActiveModel {
                url: Set(url.to_string()),
                published_at: Set(published_at.to_string()),
            })
            .collect();
        if models.is_empty() {
            return;
        }
        let result = self.rt.block_on(async {
            let txn = self.db.begin().await?;
            // 1行2変数なので、SQLiteのバインド変数の上限(999)に収まるよう分ける。
            for chunk in models.chunks(400) {
                ListingPublishedAt::insert_many(chunk.to_vec())
                    .on_conflict(
                        OnConflict::column(ListingPublishedAtColumn::Url)
                            .update_column(ListingPublishedAtColumn::PublishedAt)
                            .to_owned(),
                    )
                    .exec_without_returning(&txn)
                    .await?;
            }
            txn.commit().await
        });
        if let Err(e) = result {
            eprintln!("警告: 一覧の掲載日時の記録に失敗しました: {e}");
        }
    }

    /// [`Self::remember_published_at`]で覚えた掲載日時。
    pub fn remembered_published_at(&self, item_url: &str) -> Option<String> {
        self.rt
            .block_on(ListingPublishedAt::find_by_id(item_url.to_string()).one(&self.db))
            .ok()?
            .map(|row| row.published_at)
    }

    /// 一覧巡回の「ページキャッシュ」オプション向け: `listing_url`(一覧の
    /// 対象URL)の`page`番目のページについて、過去のクロールで保存された
    /// 一覧があれば返す。
    pub fn cached_listing_page(&self, listing_url: &str, page: u32) -> Option<Vec<CachedListingItem>> {
        let row = self
            .rt
            .block_on(ListingPageCache::find_by_id((listing_url.to_string(), i64::from(page))).one(&self.db))
            .ok()??;
        serde_json::from_str(&row.content_json).ok()
    }

    /// `listing_url`(一覧の対象URL)の`page`番目のページで実際にネットワーク
    /// から取得した一覧を保存する(既存があれば上書き)。空の一覧を渡すと
    /// 「これ以上ページが無い」ことを示す印として保存され、以降キャッシュ
    /// のみでの巡回を終端できる。
    pub fn cache_listing_page(&self, listing_url: &str, page: u32, items: &[CachedListingItem]) {
        let Ok(content_json) = serde_json::to_string(items) else {
            eprintln!("警告: 一覧ページキャッシュのシリアライズに失敗しました");
            return;
        };
        let am = ListingPageCacheActiveModel {
            listing_url: Set(listing_url.to_string()),
            page_number: Set(i64::from(page)),
            content_json: Set(content_json),
        };
        let result = self.rt.block_on(
            ListingPageCache::insert(am)
                .on_conflict(
                    OnConflict::columns([ListingPageCacheColumn::ListingUrl, ListingPageCacheColumn::PageNumber])
                        .update_column(ListingPageCacheColumn::ContentJson)
                        .to_owned(),
                )
                .exec(&self.db),
        );
        if let Err(e) = result {
            eprintln!("警告: 一覧ページキャッシュの保存に失敗しました: {e}");
        }
    }

    /// 過去に失敗して、まだ成功していないURLの一覧を返す(記録順)。
    pub fn failed_urls(&self) -> Vec<String> {
        self.rt
            .block_on(async {
                let stmt = Statement::from_string(
                    self.db.get_database_backend(),
                    "SELECT url FROM failures ORDER BY rowid",
                );
                self.db.query_all_raw(stmt).await
            })
            .map(|rows| {
                rows.iter()
                    .filter_map(|row| row.try_get::<String>("", "url").ok())
                    .collect()
            })
            .unwrap_or_default()
    }

    fn record_failure(&mut self, item_url: &str, error: &str) {
        let am = FailureActiveModel {
            url: Set(item_url.to_string()),
            error: Set(error.to_string()),
        };
        let result = self.rt.block_on(
            Failures::insert(am)
                .on_conflict(
                    OnConflict::column(FailureColumn::Url)
                        .update_column(FailureColumn::Error)
                        .to_owned(),
                )
                .exec(&self.db),
        );
        if let Err(e) = result {
            eprintln!("警告: 失敗履歴の記録に失敗しました: {e}");
        }
    }

    fn clear_failure(&mut self, item_url: &str) {
        let result = self
            .rt
            .block_on(Failures::delete_by_id(item_url.to_string()).exec(&self.db));
        if let Err(e) = result {
            eprintln!("警告: 失敗履歴の削除に失敗しました: {e}");
        }
    }
}

/// ある作品の、履歴に記録されたパスとの照合。
///
/// 記録されたパスは記録した環境の絶対パスで、同じフォルダを別の環境(コンテナ・Windows等)
/// から見ると前の部分が違う。そこで、履歴DBのあるフォルダからの相対パスで終わるかを、
/// パスの要素ごとに比べる。
struct WorkRecord {
    history_dir: PathBuf,
    /// `history_dir`の要素。
    dir: Vec<String>,
    /// `history_dir`から作品までの要素。
    relative: Vec<String>,
}

impl WorkRecord {
    /// `work`が`history_dir`の下に無ければ`None`。
    fn new(work: &Path, history_dir: &Path) -> Option<Self> {
        let relative = work.strip_prefix(history_dir).ok()?;
        Some(Self {
            history_dir: history_dir.to_path_buf(),
            dir: path_elements(&history_dir.to_string_lossy()),
            relative: path_elements(&relative.to_string_lossy()),
        })
    }

    /// `history_dir`の外へ移した作品。どこからの相対パスかを決められないため、記録された
    /// パスの全体が同じときだけ合う。
    fn outside(work: &Path, history_dir: &Path) -> Self {
        Self {
            history_dir: history_dir.to_path_buf(),
            dir: Vec::new(),
            relative: path_elements(&work.to_string_lossy()),
        }
    }

    fn matches(&self, recorded: &str) -> bool {
        let recorded = path_elements(recorded);
        let Some(prefix) = recorded.strip_suffix(self.relative.as_slice()) else {
            return false;
        };
        if recorded.starts_with(&self.dir) {
            return prefix == self.dir;
        }
        !self.has_longer_match(&recorded, prefix.len())
    }

    /// 別の環境のパスでは、`作品.cbz`の行が`site/作品.cbz`を指すこともある。`recorded`の
    /// 前から`end`個目までのどこかから始まる、より長く一致する作品が実際にあるか。
    fn has_longer_match(&self, recorded: &[String], end: usize) -> bool {
        (0..end).any(|start| {
            let longer: PathBuf = recorded[start..].iter().collect();
            longer.is_relative() && self.history_dir.join(longer).exists()
        })
    }

    /// これがフォルダのとき、記録されたパス`recorded`がその中を指していれば、フォルダを`to`へ
    /// 改名した(し終えている)後のパス。別の環境のパスは、`to`の中に実際にある作品だけを直す。
    fn renamed(&self, recorded: &str, to: &Path) -> Option<String> {
        let recorded = path_elements(recorded);
        let moved = |start: usize| {
            let inside = recorded[start..].strip_prefix(self.relative.as_slice())?;
            (!inside.is_empty()).then(|| to.join(inside.iter().collect::<PathBuf>()))
        };
        let path = if recorded.starts_with(&self.dir) {
            moved(self.dir.len())?
        } else {
            let (start, path) =
                (0..recorded.len()).find_map(|start| Some((start, moved(start).filter(|path| path.exists())?)))?;
            if self.has_longer_match(&recorded, start) {
                return None;
            }
            path
        };
        Some(path.display().to_string())
    }
}

/// パスの要素。`\`も区切りとみなし、Windowsの`\\?\`は除く。
fn path_elements(path: &str) -> Vec<String> {
    path.split(['/', '\\'])
        .filter(|element| !matches!(*element, "" | "." | "?"))
        .map(str::to_string)
        .collect()
}

/// `work`のフォルダから`root`までと`outputs`の、履歴DBのある各フォルダのDBと、そこで`work`を
/// 指す行の照合に使うものを、`visit`に渡す。
fn visit_history(
    work: &Path,
    root: &Path,
    outputs: &[PathBuf],
    mut visit: impl AsyncFnMut(&DatabaseConnection, &WorkRecord) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let mut dirs: Vec<&Path> = work
        .ancestors()
        .skip(1)
        .take_while(|dir| dir.starts_with(root))
        .collect();
    for output in outputs {
        if !dirs.contains(&output.as_path()) {
            dirs.push(output);
        }
    }
    dirs.retain(|dir| dir.join(HISTORY_DB_FILE_NAME).is_file());
    if dirs.is_empty() {
        return Ok(());
    }
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_time()
        .build()
        .context("Tokioランタイムの起動に失敗しました")?;
    for dir in dirs {
        let record = WorkRecord::new(work, dir).unwrap_or_else(|| WorkRecord::outside(work, dir));
        rt.block_on(async {
            // ダウンロード中のタスクも同じDBに書き込むため、空くまで待つ。
            let mut options = crate::library::sqlite_file_options(&dir.join(HISTORY_DB_FILE_NAME), |opts| {
                opts.create_if_missing(false)
                    .busy_timeout(std::time::Duration::from_secs(10))
            });
            options.max_connections(1).sqlx_logging(false);
            let db = Database::connect(options).await?;
            let result = visit(&db, &record).await;
            let _ = db.close().await;
            result
        })
        .with_context(|| format!("ダウンロード履歴DBを読み書きできませんでした: {}", dir.display()))?;
    }
    Ok(())
}

/// 1つの履歴DBの、ある作品(かゴミ箱の中)を指す行のURL。
struct HistoryUrls {
    downloads: Vec<String>,
    /// 仮に保存した本文だけの作品としての記録。
    pending: Vec<String>,
}

impl HistoryUrls {
    /// `record`の作品を指す行。
    async fn load(db: &DatabaseConnection, record: &WorkRecord) -> anyhow::Result<Self> {
        // 行が多いので、名前で絞ってから照合する。
        let name = record.relative.last().map_or("", String::as_str);
        Self::select(
            db,
            DownloadColumn::Path.ends_with(name),
            PendingWorkColumn::Path.ends_with(name),
            |path| record.matches(path),
        )
        .await
    }

    /// ゴミ箱の中を指す行。
    async fn load_trashed(db: &DatabaseConnection) -> anyhow::Result<Self> {
        Self::select(
            db,
            DownloadColumn::Path.contains(TRASH_DIR_NAME),
            PendingWorkColumn::Path.contains(TRASH_DIR_NAME),
            is_in_trash,
        )
        .await
    }

    /// 絞り込んだ行のうち、パスが`matches`に合うもの。
    async fn select(
        db: &DatabaseConnection,
        downloads: SimpleExpr,
        pending: SimpleExpr,
        matches: impl Fn(&str) -> bool,
    ) -> anyhow::Result<Self> {
        let mut urls = Self {
            downloads: Vec::new(),
            pending: Vec::new(),
        };
        // 古いバージョンが作ったDBには、まだ無い表がある。
        if has_table(db, "downloads").await? {
            let rows = Downloads::find().filter(downloads).all(db).await?;
            urls.downloads
                .extend(rows.into_iter().filter(|row| matches(&row.path)).map(|row| row.url));
        }
        if has_table(db, "pending_works").await? {
            let rows = PendingWorks::find().filter(pending).all(db).await?;
            urls.pending.extend(
                rows.into_iter()
                    .filter(|row| row.path.as_deref().is_some_and(&matches))
                    .map(|row| row.url),
            );
        }
        Ok(urls)
    }

    /// これらの行のうち、URLが`only`にあるものの保存先を`to`にする。
    async fn repoint(&self, db: &DatabaseConnection, only: &[String], to: &str) -> anyhow::Result<()> {
        let txn = db.begin().await?;
        for url in self.downloads.iter().filter(|url| only.contains(url)) {
            Downloads::update_many()
                .col_expr(DownloadColumn::Path, Expr::value(to))
                .filter(DownloadColumn::Url.eq(url))
                .exec(&txn)
                .await?;
        }
        for url in self.pending.iter().filter(|url| only.contains(url)) {
            PendingWorks::update_many()
                .col_expr(PendingWorkColumn::Path, Expr::value(to))
                .filter(PendingWorkColumn::Url.eq(url))
                .exec(&txn)
                .await?;
        }
        txn.commit().await?;
        Ok(())
    }
}

async fn has_table(db: &DatabaseConnection, name: &str) -> anyhow::Result<bool> {
    let stmt = Statement::from_sql_and_values(
        db.get_database_backend(),
        "SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = ?",
        [name.into()],
    );
    Ok(db.query_one_raw(stmt).await?.is_some())
}

/// 作品`work`を保存先として記録しているURLを、`work`のフォルダから`root`までと、`outputs`
/// (作品を外へ移した後も記録が残る、タスクの出力先)にあるすべての履歴DBから集める。1つの作品が複数のURLを兼ねることがある
/// ([`WorkMetadata::also_covers`])。履歴DBが無くても作らない。
pub fn history_urls_of(work: &Path, root: &Path, outputs: &[PathBuf]) -> anyhow::Result<Vec<String>> {
    let mut found = Vec::new();
    visit_history(work, root, outputs, async |db, record| {
        let urls = HistoryUrls::load(db, record).await?;
        for url in urls.downloads.into_iter().chain(urls.pending) {
            if !found.contains(&url) {
                found.push(url);
            }
        }
        Ok(())
    })?;
    Ok(found)
}

/// 作品を`from`から`to`へ移した(移し終えている)ことを、[`history_urls_of`]と同じ範囲の
/// 履歴DBに反映する。`urls`は、`from`にあったときに[`history_urls_of`]で集めたURL。その後
/// `from`に保存された別の作品の行を変えないよう、`urls`にあり、今も`from`を指す行だけを直す。
///
/// `from`にあるのが同じ取得元の作品(ブロックを解除して取り直したもの)なら、行がどちらの
/// 作品のものか区別できないため、`from`の作品のものとみなして何も変えない。取得元が違う
/// 作品が`urls`のどれかも兼ねている場合は、履歴からは分からず、その行も`to`に変わる。
///
/// 開いている[`BatchDownloader`]には[`BatchDownloader::repoint_known`]で反映する。
pub fn repoint_history(
    from: &Path,
    to: &Path,
    root: &Path,
    outputs: &[PathBuf],
    urls: &[String],
) -> anyhow::Result<()> {
    let urls = repointed_urls(from, to, urls);
    if urls.is_empty() {
        return Ok(());
    }
    let to = to.display().to_string();
    visit_history(from, root, outputs, async |db, record| {
        HistoryUrls::load(db, record).await?.repoint(db, urls, &to).await
    })
}

/// 作品をゴミ箱から`to`へ戻したことを、元の場所`original`について[`history_urls_of`]と同じ
/// 範囲の履歴DBに反映する。`urls`は、削除する前に[`history_urls_of`]で集めたURL。
///
/// `urls`にあり、今もゴミ箱の中を指す行を直す。同じURLを兼ねる別の作品もゴミ箱にあって、
/// 行がそちらを指していても、戻した作品がある以上は取得済みなので、区別しない。取り直して
/// 別の作品を指すようになった行は変えない。
pub fn restore_history(
    original: &Path,
    to: &Path,
    root: &Path,
    outputs: &[PathBuf],
    urls: &[String],
) -> anyhow::Result<()> {
    let to = to.display().to_string();
    visit_history(original, root, outputs, async |db, _| {
        HistoryUrls::load_trashed(db).await?.repoint(db, urls, &to).await
    })
}

/// フォルダを`from`から`to`へ改名した(し終えている)ことを、[`history_urls_of`]と同じ範囲の
/// 履歴DBに反映する。繰り返してもよい。
///
/// 開いている[`BatchDownloader`]には[`BatchDownloader::rename_known`]で反映する。
pub fn rename_folder_in_history(from: &Path, to: &Path, root: &Path, outputs: &[PathBuf]) -> anyhow::Result<()> {
    visit_history(from, root, outputs, async |db, record| {
        // 行が多いので、名前で絞ってから照合する。
        let name = record.relative.last().map_or("", String::as_str);
        // 古いバージョンが作ったDBには、まだ無い表がある。接続は1本なので、先に調べる。
        let (has_downloads, has_pending) = (has_table(db, "downloads").await?, has_table(db, "pending_works").await?);
        let txn = db.begin().await?;
        if has_downloads {
            let rows = Downloads::find()
                .filter(DownloadColumn::Path.contains(name))
                .all(&txn)
                .await?;
            for row in rows {
                if let Some(path) = record.renamed(&row.path, to) {
                    Downloads::update_many()
                        .col_expr(DownloadColumn::Path, Expr::value(path))
                        .filter(DownloadColumn::Url.eq(row.url))
                        .exec(&txn)
                        .await?;
                }
            }
        }
        if has_pending {
            let rows = PendingWorks::find()
                .filter(PendingWorkColumn::Path.contains(name))
                .all(&txn)
                .await?;
            for row in rows {
                if let Some(path) = row.path.and_then(|path| record.renamed(&path, to)) {
                    PendingWorks::update_many()
                        .col_expr(PendingWorkColumn::Path, Expr::value(path))
                        .filter(PendingWorkColumn::Url.eq(row.url))
                        .exec(&txn)
                        .await?;
                }
            }
        }
        txn.commit().await?;
        Ok(())
    })
}

/// `urls`のうち、`from`から`to`へ付け替えてよいもの([`repoint_history`]参照)。
fn repointed_urls<'a>(from: &Path, to: &Path, urls: &'a [String]) -> &'a [String] {
    match crate::library::source_url_of(from) {
        Some(occupant) if urls.contains(&occupant) || crate::library::source_url_of(to).as_ref() == Some(&occupant) => {
            &[]
        }
        _ => urls,
    }
}

/// ライブラリ一覧は「更新」しない限り索引DBしか見ないため、書き出した
/// 作品を索引へ追加しておく。失敗してもダウンロード自体は成功しており、
/// 次回の「更新」で拾われるので警告に留める。
fn index_written_work(path: &Path) {
    if let Err(e) = crate::library::index_written_work(path) {
        eprintln!("警告: ライブラリ索引への追加に失敗しました: {e:#}");
    }
}

/// 取り直した作品にプラグインがシリーズを付けなければ、前に保存した作品`copies`
/// ([`BatchDownloader::previous_copies`])のものを引き継ぐ。利用者が画面で設定したシリーズが、
/// 取り直すと無くなるのを防ぐため。取得元の違う作品からは引き継がない。
fn inherit_series(metadata: &mut WorkMetadata, item_url: &str, copies: &[PathBuf]) {
    let from_plugin = metadata.series.as_deref().and_then(|name| Series::new(name, None));
    if from_plugin.is_some() {
        return;
    }
    let urls = [item_url, &metadata.source_url];
    let found = copies
        .iter()
        .filter(|path| crate::library::source_url_of(path).is_some_and(|url| urls.contains(&url.as_str())))
        .find_map(|path| crate::library::title_and_series(path).ok()?.1);
    if let Some(series) = found {
        metadata.series = Some(series.name);
        metadata.number = series.number;
    }
}

/// 仮に保存した本文だけの作品([`BatchDownloader::take_pending`]が返したもの)を消す。
///
/// 仮の作品がゴミ箱へ移された後などに、同じパスに別の作品が保存されていることがあるため、
/// ページが無く、埋め込まれた取得元URLが`urls`のどれかと同じときだけ消す。`urls`は、
/// ダウンロードするURLと、今回プラグインが作品に付けた取得元URL([`save_pending`]は後者を
/// 埋め込み、前者と同じとは限らない)。
fn remove_pending_work(path: &Path, urls: [&str; 2]) {
    // 確かめてから消すまでの間に、別の作品と入れ替わらないようにする。
    let _lock = crate::page_edit::lock_works();
    if !cbz::is_occupied(path) {
        return;
    }
    let is_body_only = crate::library::page_listing(path).is_ok_and(|listing| listing.names.is_empty());
    let is_same_source = crate::library::source_url_of(path).is_some_and(|url| urls.contains(&url.as_str()));
    if !is_body_only || !is_same_source {
        eprintln!(
            "警告: 仮に保存した作品と確かめられないため、消さずに残します: {}",
            path.display()
        );
        return;
    }
    if let Err(e) = std::fs::remove_file(path) {
        eprintln!("警告: 仮に保存した作品を消せませんでした({}): {e}", path.display());
    }
}

/// 作品の保存先フォルダ([`prepare_work_dir`]の結果)。
struct WorkDir {
    dir: PathBuf,
    /// フォルダ内に既にあるファイル・フォルダの名前。
    existing: HashSet<std::ffi::OsString>,
}

/// 作品の保存先フォルダ(まだ作らない)。
///
/// `folder`(ライブラリ直下のフォルダ。[`crate::user_folder`])があれば、その中の作者ごとの
/// フォルダ。無ければ、`output_dir`の下の、テンプレートで決まるフォルダ(既定は
/// `<ドメイン>/<作者>`。`folder_template`参照)。同じ取得元サイトの作品を
/// まとめ、`output_dir`直下がサイト数×作品数で埋まらないようにする。
///
/// `item_url`が空(手元のファイルから登録した、取得元の無い作品)なら、変数`domain`は
/// 空にする(テンプレートのその階層は省かれる)。
pub fn destination_dir(
    output_dir: &Path,
    manager: &PluginManager,
    folder: Option<&str>,
    item_url: &str,
    metadata: &WorkMetadata,
) -> PathBuf {
    if let Some(folder) = folder {
        return output_dir
            .join(folder)
            .join(folder_template::render("{author}", "", metadata));
    }
    let domain = if item_url.is_empty() {
        String::new()
    } else {
        domain_of(item_url)
    };
    output_dir.join(folder_template::render(
        &manager.folder_template_for(item_url),
        &domain,
        metadata,
    ))
}

/// 保存済みの作品`work`を移す先。`folder`は[`destination_dir`]と同じ。同じ名前があれば、番号を
/// 付ける。もうその場所にあれば`work`のまま。
///
/// 壊れて読めない作品は、作者も取得元も無いものとする。
pub fn relocation_target(work: &Path, output_dir: &Path, manager: &PluginManager, folder: Option<&str>) -> PathBuf {
    let metadata = crate::library::embedded_metadata(work).unwrap_or_else(|_| WorkMetadata::new("", ""));
    let dir = destination_dir(output_dir, manager, folder, &metadata.source_url, &metadata);
    let target = dir.join(work.file_name().unwrap_or_default());
    if target == work {
        target
    } else {
        crate::trash::free_restore_path(&target)
    }
}

/// スクレイピングした作品の保存先フォルダ([`destination_dir`])を作り、中に既にある名前を読む。
/// `BatchDownloader`の状態に触れない(ファイルシステムへのアクセスだけの)ため、
/// [`download_shared`]は共有のロックを外したままここを呼ぶ。作者名などはスクレイピング
/// して初めて分かるため、保存先はここで決まる。
fn prepare_work_dir(dir: PathBuf) -> Result<WorkDir, DownloadItemError> {
    if let Err(e) = std::fs::create_dir_all(&dir) {
        return Err(DownloadItemError::Write(format!(
            "保存先フォルダの作成に失敗しました({}): {e}",
            dir.display()
        )));
    }
    // 保存先フォルダ内の実際のファイル名は、このプロセス自身が
    // `dir`を組み立てて直接読むため(cross-environment差の無い
    // 内部状態)、`existing_file_names`と違って都度読み直しても問題ない。
    let existing = std::fs::read_dir(&dir)
        .map(|entries| entries.filter_map(|e| Some(e.ok()?.file_name())).collect())
        .unwrap_or_default();
    Ok(WorkDir { dir, existing })
}

/// [`download_shared`]の結果。
#[derive(Debug, PartialEq)]
pub enum SharedDownload {
    /// 新しくダウンロードして書き出した。
    Downloaded(PathBuf),
    /// ダウンロード済みだった(別の実行が先にダウンロードした場合を含む)。
    AlreadyDownloaded(PathBuf),
    /// 同じURLを別の実行がダウンロードし終えるのを待っている間に、中断を求められた。
    Cancelled,
    /// 削除した作品([`ProgressReporter::is_blocked`])だったので、何も置かなかった。
    Blocked,
}

/// 同じURLを別の実行がダウンロード中のとき、終わったかを見直す間隔。
const IN_FLIGHT_RECHECK: std::time::Duration = std::time::Duration::from_millis(200);

/// 複数スレッドで共有する`downloader`を使って1件をダウンロードする
/// ([`BatchDownloader::download_one`]の、並行に呼べる版)。
///
/// ロックを握るのは履歴の確認・保存先の予約・履歴の記録の短い区間だけで、
/// スクレイピング(通信)とcbzの書き出しの間は外す。こうすることで、同じ
/// 出力先へ向かう複数の作品を並行にダウンロードできる。
///
/// 二重ダウンロードは次のように防ぐ。
/// - 同じURLは、ダウンロード中の印([`BatchDownloader::in_flight`])を付けた
///   1つの呼び出しだけがダウンロードし、他は終わるまで待ってから履歴を見る。
/// - 別のURLでも、先に書き出された作品が`also_covers`でこのURLを含んでいた場合
///   (親子の投稿等)は、スクレイピング後に履歴を見直して、
///   書き出さずに[`SharedDownload::AlreadyDownloaded`]とする。そうした作品が
///   まだ書き出し中([`BatchDownloader::writing`])なら、記録されるまで待つ。
///
/// `force`なら履歴を見ずに常にダウンロードする(同じURLの同時ダウンロードは防ぐ)。
///
/// 利用者が削除した作品([`ProgressReporter::is_blocked`])は、`item_url`だけでなく、取得して
/// 分かる取得元URLと`also_covers`も確かめ、当てはまれば何も置かずに
/// [`SharedDownload::Blocked`]とする。取得や書き出しの間に削除されても書き戻さないよう、
/// 置く直前にも確かめる。
///
/// `listed_unavailable`は、一覧で取得待ちと分かっていたか([`crate::model::WorkSummary::unavailable`])。
/// 以前に作品ページを見て取得待ちと記録した作品なら、作品ページを開かずに取得待ちとする。
/// 作品の本体がまだ取得元に無かった場合は[`DownloadItemError::NotYetAvailable`]を返し、
/// 本文に外部リンクがあれば本文だけの作品を仮に保存する([`save_pending`])。
pub fn download_shared(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    item_url: &str,
    force: bool,
    listed_unavailable: bool,
    progress: &dyn ProgressReporter,
) -> Result<SharedDownload, DownloadItemError> {
    let lock = || downloader.lock().unwrap_or_else(PoisonError::into_inner);

    let staging_dir = loop {
        let mut guard = lock();
        if !force && let Some(existing) = guard.already_downloaded(item_url) {
            return Ok(SharedDownload::AlreadyDownloaded(existing));
        }
        if guard.in_flight.insert(item_url.to_string()) {
            break guard.staging.path().to_path_buf();
        }
        drop(guard);
        if progress.should_cancel() {
            return Ok(SharedDownload::Cancelled);
        }
        std::thread::sleep(IN_FLIGHT_RECHECK);
    };
    // 途中で失敗・panicしても、ダウンロード中の印は必ず外す。
    let _claim = InFlight {
        downloader,
        url: item_url,
    };

    if !force
        && listed_unavailable
        && let Some((reason, saved)) = lock().pending_for(item_url)
    {
        return Err(DownloadItemError::NotYetAvailable {
            item: item_url.to_string(),
            reason,
            saved,
        });
    }

    let scraped = match manager.scrape_or_pending(item_url, Some(&staging_dir), progress) {
        Ok(Scraped::Work(work)) => Ok(work),
        Ok(Scraped::Pending { metadata, item, reason }) => {
            let work = PendingBody { metadata, item, reason };
            return save_pending(downloader, manager, item_url, work, &staging_dir, progress);
        }
        Err(e) => Err(e),
    };
    // 取得している間に削除されたものは、失敗も記録しない。
    if scraped.is_err() && progress.is_blocked(item_url) {
        return Ok(SharedDownload::Blocked);
    }
    let mut work = lock().scraped(item_url, scraped)?;
    let copies = lock().previous_copies(item_url, &work.metadata.source_url);
    inherit_series(&mut work.metadata, item_url, &copies);
    let also_covers = work.metadata.also_covers.clone();
    let is_blocked = blocked_check(manager, progress, item_url, &work.metadata);
    // `Writing`は、書き出して履歴に記録し終えるまで持っておく。
    let mut target: Option<(WorkDir, Writing)> = None;
    let path = loop {
        if is_blocked() {
            return Ok(SharedDownload::Blocked);
        }
        let mut guard = lock();
        // このURLもカバーする作品を別の呼び出しが書き出し中なら、それが履歴に
        // 記録される(または失敗する)のを待ってから履歴を見る。
        if !guard.writing.contains_key(item_url) {
            if !force && let Some(existing) = guard.already_downloaded(item_url) {
                return Ok(SharedDownload::AlreadyDownloaded(existing));
            }
            let Some((target, _)) = &target else {
                // 仮に保存した作品の削除と、保存先フォルダの作成・中身の読み取りは
                // ロックを外して行い、終わったらもう一度履歴を確かめてから名前を
                // 予約する(出力先がWSL2の9p等で遅い場合に、同じ出力先へ向かう
                // 他の作品の保存をこの待ちに巻き込まないため)。外している間に他の
                // 呼び出しが同じフォルダへ書き出しても、その名前は予約済み
                // (`used_names`)なので衝突しない。仮の作品は、同じ名前で書き出せる
                // よう、フォルダの中身を読む前に消す。
                let pending = guard.take_pending(item_url);
                guard.fill_published_at(item_url, &mut work);
                let output_dir = guard.output_dir.clone();
                drop(guard);
                if let Some(pending) = pending {
                    remove_pending_work(&pending, [item_url, &work.metadata.source_url]);
                }
                let dir = destination_dir(&output_dir, manager, None, item_url, &work.metadata);
                let writing = Writing::begin(&dir);
                let dir = prepare_work_dir(dir).map_err(|e| lock().fail(item_url, e))?;
                target = Some((dir, writing));
                continue;
            };
            let path = guard.reserve_in(target, &work.metadata.title, |stem| cbz::output_name(stem, &work));
            for alias in also_covers.iter().filter(|alias| *alias != item_url) {
                guard.writing.insert(alias.clone(), item_url.to_string());
            }
            break path;
        }
        drop(guard);
        if progress.should_cancel() {
            return Ok(SharedDownload::Cancelled);
        }
        std::thread::sleep(IN_FLIGHT_RECHECK);
    };

    match cbz::write_work_unless(&path, work, Some(&staging_dir), &is_blocked) {
        Ok(true) => {}
        Ok(false) => return Ok(SharedDownload::Blocked),
        Err(e) => return Err(lock().fail(item_url, DownloadItemError::Write(format!("{e:#}")))),
    }
    lock().commit(item_url, &path, &also_covers);
    index_written_work(&path);
    Ok(SharedDownload::Downloaded(path))
}

/// [`store_shared`]の失敗。
#[derive(Debug)]
pub(crate) enum StoreError {
    /// 同じURLの作品が既にある。
    AlreadySaved(PathBuf),
    /// 同じURLを別の実行がダウンロード中。
    InProgress,
    /// 指定されたフォルダが無い。
    FolderMissing,
    Write(String),
}

/// 手元のファイルから作った作品を、[`download_shared`]と同じ保存先・名前の決め方で
/// 保存する。`item_url`(取得元が無ければ空)があれば履歴にも記録し、タスクが同じ
/// 作品を重ねてダウンロードしないようにする。`folder`は[`destination_dir`]と同じ。
///
/// `write`は、決まった保存先(まだ何も無い)と作業フォルダを受け取って書き出す。
pub(crate) fn store_shared(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    item_url: &str,
    folder: Option<&str>,
    metadata: &WorkMetadata,
    to_file_name: impl Fn(&str) -> String,
    write: impl FnOnce(&Path, &Path) -> anyhow::Result<()>,
) -> Result<PathBuf, StoreError> {
    let lock = || downloader.lock().unwrap_or_else(PoisonError::into_inner);

    let (output_dir, staging_dir) = {
        let mut guard = lock();
        if !item_url.is_empty() {
            if !guard.is_gone(item_url)
                && let Some(existing) = guard.already_downloaded(item_url)
            {
                return Err(StoreError::AlreadySaved(existing));
            }
            if guard.writing.contains_key(item_url) || !guard.in_flight.insert(item_url.to_string()) {
                return Err(StoreError::InProgress);
            }
        }
        (guard.output_dir.clone(), guard.staging.path().to_path_buf())
    };
    let _claim = (!item_url.is_empty()).then(|| InFlight {
        downloader,
        url: item_url,
    });

    let dir = destination_dir(&output_dir, manager, folder, item_url, metadata);
    // 書き出して履歴に記録し終えるまで持っておく。
    let _writing = Writing::begin(&dir);
    // 外された・改名されたフォルダを、目印の無いまま作り直さない。
    if let Some(folder) = folder {
        require_folder(&output_dir, folder).map_err(|e| match e {
            FolderError::NotFound(_) => StoreError::FolderMissing,
            e => StoreError::Write(e.to_string()),
        })?;
    }
    let target = prepare_work_dir(dir).map_err(|e| StoreError::Write(e.to_string()))?;
    let path = lock().reserve_in(&target, &metadata.title, to_file_name);
    write(&path, &staging_dir).map_err(|e| StoreError::Write(format!("{e:#}")))?;
    if !item_url.is_empty() {
        lock().commit(item_url, &path, &[]);
    }
    index_written_work(&path);
    Ok(path)
}

/// この作品を指すURL(`item_url`と、取得して分かった取得元URL・`also_covers`)のどれかが
/// 削除した作品のものかを調べる関数を作る。正規化はプラグインを呼ぶので先に済ませておき、
/// 返す関数はロックを取ったまま呼べるようにする。
fn blocked_check<'a>(
    manager: &PluginManager,
    progress: &'a dyn ProgressReporter,
    item_url: &str,
    metadata: &WorkMetadata,
) -> impl Fn() -> bool + 'a {
    let urls: Vec<String> = [item_url, metadata.source_url.as_str()]
        .into_iter()
        .chain(metadata.also_covers.iter().map(String::as_str))
        .filter(|url| !url.is_empty())
        .map(|url| manager.canonicalize(url))
        .collect();
    move || urls.iter().any(|url| progress.is_blocked(url))
}

/// [`Scraped::Pending`]の中身。
struct PendingBody {
    metadata: WorkMetadata,
    item: String,
    reason: String,
}

/// 作品の本体がまだ取得元に無かった場合([`Scraped::Pending`])に、取得待ちと記録する。
/// 本文に外部のファイル共有サービスへのリンクがあれば、それを落とせるよう本文だけの
/// 作品を仮に保存する(以前に保存したものが残っていればそのまま使う)。仮の作品は
/// 取得済みとしないので、本体が取り込まれたら作り直される。
fn save_pending(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    item_url: &str,
    PendingBody { metadata, item, reason }: PendingBody,
    staging_dir: &Path,
    progress: &dyn ProgressReporter,
) -> Result<SharedDownload, DownloadItemError> {
    let lock = || downloader.lock().unwrap_or_else(PoisonError::into_inner);
    let is_blocked = blocked_check(manager, progress, item_url, &metadata);
    if is_blocked() {
        return Ok(SharedDownload::Blocked);
    }
    let links = crate::debrid::hoster_links(
        metadata.links.iter().map(String::as_str),
        metadata.description.as_deref(),
    );
    let mut guard = lock();
    let saved = guard.pending_for(item_url).and_then(|(_, saved)| saved);
    if links.is_empty() || saved.is_some() {
        guard.record_pending(item_url, &reason, saved.as_deref());
        return Err(DownloadItemError::NotYetAvailable { item, reason, saved });
    }
    let mut work = ScrapedWork {
        metadata,
        pages: Vec::new(),
    };
    guard.fill_published_at(item_url, &mut work);
    let dir = destination_dir(&guard.output_dir, manager, None, item_url, &work.metadata);
    drop(guard);
    // 書き出して履歴に記録し終えるまで持っておく。
    let _writing = Writing::begin(&dir);
    let path = lock().reserve_path(manager, item_url, &mut work)?;
    match cbz::write_work_unless(&path, work, Some(staging_dir), &is_blocked) {
        Ok(true) => {}
        Ok(false) => return Ok(SharedDownload::Blocked),
        Err(e) => return Err(lock().fail(item_url, DownloadItemError::Write(format!("{e:#}")))),
    }
    lock().record_pending(item_url, &reason, Some(&path));
    index_written_work(&path);
    Err(DownloadItemError::NotYetAvailable {
        item,
        reason,
        saved: Some(path),
    })
}

/// [`download_shared`]が付けたダウンロード中の印を、破棄時に外す。
struct InFlight<'a> {
    downloader: &'a Mutex<BatchDownloader>,
    url: &'a str,
}

impl Drop for InFlight<'_> {
    fn drop(&mut self) {
        let mut guard = self.downloader.lock().unwrap_or_else(PoisonError::into_inner);
        guard.in_flight.remove(self.url);
        guard.writing.retain(|_, owner| owner != self.url);
    }
}

impl Drop for BatchDownloader {
    fn drop(&mut self) {
        let _ = self.rt.block_on(self.db.close_by_ref());
    }
}

/// 旧スキーマ(`listing_url`列が無く、`page_number`のみが主キー)の
/// `listing_page_cache`テーブルが残っていれば削除する。単なるキャッシュで
/// 消えても実害が無い一方、そのまま残すと`listing_url`列が無い行と新スキーマの
/// `INSERT`が噛み合わず初期化に失敗するため、新スキーマの`CREATE TABLE`より前に
/// 呼ぶ(テーブルが元から存在しない/既に新スキーマの場合は何もしない)。
async fn drop_legacy_listing_page_cache_table(db: &DatabaseConnection) -> anyhow::Result<()> {
    let stmt = Statement::from_string(db.get_database_backend(), "PRAGMA table_info(listing_page_cache)");
    let rows = db
        .query_all_raw(stmt)
        .await
        .context("一覧ページキャッシュDBのスキーマ確認に失敗しました")?;
    let is_legacy_schema = !rows.is_empty()
        && !rows.iter().any(|row| {
            row.try_get::<String>("", "name")
                .is_ok_and(|name| name == "listing_url")
        });
    if is_legacy_schema {
        db.execute_unprepared("DROP TABLE listing_page_cache")
            .await
            .context("旧スキーマの一覧ページキャッシュテーブルの削除に失敗しました")?;
    }
    Ok(())
}

/// 旧バージョン(TSVマニフェスト)からの移行。DBがまだ空で、かつ旧
/// マニフェストファイルが存在する場合のみ、その内容をDBへ取り込む。
async fn migrate_legacy_tsv_manifest(db: &DatabaseConnection, output_dir: &Path) {
    let legacy_path = output_dir.join(".comic-scraper-downloaded.tsv");
    let Ok(content) = std::fs::read_to_string(&legacy_path) else {
        return;
    };
    let count = Downloads::find().count(db).await.unwrap_or(0);
    if count > 0 {
        return;
    }

    for (url, path) in content.lines().filter_map(|line| line.split_once('\t')) {
        let am = DownloadActiveModel {
            url: Set(url.to_string()),
            path: Set(path.to_string()),
        };
        let result = Downloads::insert(am)
            .on_conflict(
                OnConflict::column(DownloadColumn::Url)
                    .update_column(DownloadColumn::Path)
                    .to_owned(),
            )
            .exec(db)
            .await;
        if let Err(e) = result {
            eprintln!("警告: 旧ダウンロード履歴の移行に失敗しました ({url}): {e}");
        }
    }
}

/// `item_url`のホスト名から、保存先のテンプレートの変数`domain`
/// ([`folder_template`]参照)の値を決める。
///
/// パースできない(通常起こらない)場合は`"unknown"`にフォールバックする。
/// [`sanitize_filename`]も通すのは、IPv6ホスト(`[::1]`等)のようにファイル名に
/// 使えない文字を含みうるドメインへの保険。
pub fn domain_of(item_url: &str) -> String {
    let host = url::Url::parse(item_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".to_string());
    sanitize_filename(&host)
}

/// [`scan_existing_file_names`]が`output_dir`から辿る階層の深さ(保存先の
/// テンプレートで作れる階層の上限)。
const SCAN_DEPTH: usize = folder_template::MAX_DEPTH;

/// `output_dir`直下と、その下のフォルダ([`folder_template`]で決まる
/// 保存先フォルダ)のファイル名をまとめて読み込む
/// ([`BatchDownloader::existing_file_names`]参照)。
fn scan_existing_file_names(output_dir: &Path) -> HashSet<std::ffi::OsString> {
    let mut names = HashSet::new();
    collect_file_names(output_dir, SCAN_DEPTH, &mut names);
    names
}

fn collect_file_names(dir: &Path, depth: usize, names: &mut HashSet<std::ffi::OsString>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let name = entry.file_name();
        // `.`始まりは書き出し中の一時フォルダなど(作品ではない)。
        let hidden = name.to_str().is_some_and(|n| n.starts_with('.'));
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir && !hidden && depth > 0 {
            collect_file_names(&entry.path(), depth - 1, names);
        }
        names.insert(name);
    }
}

/// 作品のパス(cbz・作品フォルダ)から、`unique_output_path` の衝突判定に使う
/// 名前部分を取り出す。作品フォルダは拡張子を持たないため、名前に`.`を含んで
/// いても(`作品 v1.2`)そのまま使う。
fn file_stem_name(path: &Path) -> String {
    let is_cbz = path.extension().and_then(|e| e.to_str()) == Some("cbz");
    let name = if is_cbz { path.file_stem() } else { path.file_name() };
    name.and_then(|s| s.to_str()).unwrap_or_default().to_string()
}

/// 作品タイトルをファイル名として使えるよう安全な文字列に変換し、
/// 同名衝突があれば連番を付けて一意な出力パスを組み立てる。`to_file_name`は
/// 名前(拡張子なし)から実際のファイル名/フォルダ名を作る
/// ([`cbz::output_name`])。
///
/// `used`(このバッチ内で既に選んだ名前)だけでなく、実際にそのパスに
/// ファイルが存在するかも見る。`used`は履歴DBがヒットした場合
/// (`already_downloaded`)にしか埋まらないため、これが無いと履歴DBを
/// 消した場合や`--force`指定時に、既存の(無関係な)同名cbzを黙って
/// 上書きしてしまう。`作品.cbz`と作品フォルダ`作品`が並ぶと紛らわしいため、
/// どちらの形式で既にあっても、その名前は使わない。
fn unique_output_path(
    dir: &Path,
    title: &str,
    to_file_name: impl Fn(&str) -> String,
    used: &mut HashSet<String>,
    existing_file_names: &HashSet<std::ffi::OsString>,
) -> PathBuf {
    let base = sanitize_filename(title);
    // 大文字小文字を区別しないファイルシステム(NTFS・SMB・macOS)では`ABC`と
    // `abc`が同じパスを指すため、衝突判定は小文字にそろえて行う。
    let existing: HashSet<String> = existing_file_names
        .iter()
        .map(|name| name.to_string_lossy().to_lowercase())
        .collect();
    let mut name = base.clone();
    let mut n = 2;
    loop {
        let exists = |file_name: &str| existing.contains(&file_name.to_lowercase());
        let file_name = to_file_name(&name);
        if !exists(&name) && !exists(&format!("{name}.cbz")) && !exists(&file_name) && used.insert(name.to_lowercase())
        {
            return dir.join(file_name);
        }
        name = format!("{base} ({n})");
        n += 1;
    }
}

/// [`sanitize_filename`]が返す名前の最大バイト数(UTF-8)。ext4等の上限は
/// 1要素255バイトで、ここに連番(` (2)`)・拡張子(`.cbz`)・書き出し中の
/// 一時名(`.{name}.{pid}.{n}.tmp`)が足されるため、その分の余裕を残す。
const MAX_FILE_NAME_BYTES: usize = 200;

/// Windows(NTFS・SMB)で、拡張子の有無によらずファイル名に使えない予約名。
const WINDOWS_RESERVED_NAMES: &[&str] = &[
    "CON", "PRN", "AUX", "NUL", "COM1", "COM2", "COM3", "COM4", "COM5", "COM6", "COM7", "COM8", "COM9", "LPT1", "LPT2",
    "LPT3", "LPT4", "LPT5", "LPT6", "LPT7", "LPT8", "LPT9",
];

/// `name`を、どのファイルシステムでも1要素のファイル名/フォルダ名として
/// 使える文字列にする。出力先がLinuxでも、Windowsドライブのマウントや
/// NASに置かれうるため、最も制約の厳しいWindowsの規則に合わせる。
pub(crate) fn sanitize_filename(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    // 先頭の`.`は落とす。`.`始まりの作品フォルダは隠しフォルダとして
    // ライブラリの走査から外れ、保存できても一覧に出なくなるため。
    let trimmed = cleaned.trim_start_matches(|c: char| c == '.' || c.is_whitespace());
    // 長さは文字数ではなくバイト数で切る(日本語は1文字3バイト)。
    let mut end = trimmed.len().min(MAX_FILE_NAME_BYTES);
    while !trimmed.is_char_boundary(end) {
        end -= 1;
    }
    // 末尾の`.`・空白はWindowsが黙って落とすため、切り詰めた後に除く。
    let trimmed = trimmed[..end].trim_end_matches(|c: char| c == '.' || c.is_whitespace());
    if trimmed.is_empty() {
        return "untitled".to_string();
    }
    let stem = trimmed.split('.').next().unwrap_or(trimmed).trim_end();
    if WINDOWS_RESERVED_NAMES.iter().any(|r| r.eq_ignore_ascii_case(stem)) {
        format!("_{trimmed}")
    } else {
        trimmed.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// テスト用の空フォルダ。後片付けの削除は失敗しても無視する(`.ok()`)。
    /// `BatchDownloader::try_new`が開く出力先の索引DBは、プロセス全体で接続を使い
    /// 回して閉じないため、Windowsではテスト中に消せない。
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn insert_row(downloader: &BatchDownloader, url: &str, path: &Path) {
        downloader
            .rt
            .block_on(
                DownloadActiveModel {
                    url: Set(url.to_string()),
                    path: Set(path.display().to_string()),
                }
                .insert(&downloader.db),
            )
            .unwrap();
    }

    #[test]
    fn already_downloaded_round_trips_through_sqlite() {
        let dir = temp_dir("roundtrip");
        let cbz_path = dir.join("作品.cbz");
        std::fs::write(&cbz_path, b"dummy").unwrap();

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert!(downloader.already_downloaded("https://example.com/a").is_none());
        insert_row(&downloader, "https://example.com/a", &cbz_path);
        drop(downloader);

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(downloader.already_downloaded("https://example.com/a"), Some(cbz_path));

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_work_saved_body_only_while_pending_is_not_known_and_survives_reopening() {
        let dir = temp_dir("pending");
        let saved = dir.join("creators.example").join("作者").join("投稿.cbz");
        std::fs::create_dir_all(saved.parent().unwrap()).unwrap();
        std::fs::write(&saved, b"dummy").unwrap();
        let url = "https://creators.example/beta/user/1/post/2";

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        // 仮に保存した作品もcbzに埋め込まれたURLから取得済みとして拾われる(ここでは
        // 履歴の行で代わりにする)が、取得待ちと記録されていれば取得済みとしない。
        insert_row(&downloader, url, &saved);
        downloader.record_pending(url, "まだ", Some(&saved));
        drop(downloader);

        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert!(!downloader.is_known(url));
        assert!(downloader.is_pending(url));
        assert_eq!(
            downloader.pending_for(url),
            Some(("まだ".to_string(), Some(saved.clone())))
        );
        assert_eq!(
            downloader.pending_for("https://creators.example/beta/user/1/post/3"),
            None
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_pending_work_without_a_saved_file_reports_no_path() {
        let dir = temp_dir("pending-nofile");
        let url = "https://creators.example/beta/user/1/post/2";
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        downloader.record_pending(url, "まだ", None);
        // 仮に保存した作品が後から消された場合も、パスは返さない(作り直させる)。
        downloader.record_pending(
            "https://creators.example/beta/user/1/post/3",
            "まだ",
            Some(&dir.join("消えた.cbz")),
        );
        assert_eq!(downloader.pending_for(url), Some(("まだ".to_string(), None)));
        assert_eq!(
            downloader.pending_for("https://creators.example/beta/user/1/post/3"),
            Some(("まだ".to_string(), None))
        );
        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `path`に、取得元URLが`url`の作品を書き出す。
    fn write_saved(path: &Path, url: &str, pages: &[&[u8]]) {
        let work = ScrapedWork {
            metadata: WorkMetadata::new("投稿", url),
            pages: pages
                .iter()
                .enumerate()
                .map(|(i, bytes)| crate::model::PageImage::in_memory(i as u32, "a.png", bytes.to_vec()))
                .collect(),
        };
        cbz::write_work(path, work).unwrap();
    }

    #[test]
    fn a_downloaded_again_work_inherits_the_series() {
        let dir = temp_dir("inherit-series");
        let url = "https://example.com/post/1";
        let (saved, other) = (dir.join("前.cbz"), dir.join("別.cbz"));
        let write = |path: &Path, url: &str, name: &str| {
            let metadata = WorkMetadata::new("投稿", url).series(Some(name.into()), Some("2".into()));
            let pages = Vec::new();
            cbz::write_work(path, ScrapedWork { metadata, pages }).unwrap();
        };
        write(&saved, url, "連載");
        write(&other, "https://example.com/post/2", "別の連載");

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        // 履歴のパスに別の作品が置かれていることもある。
        downloader.known.insert(url.to_string(), other.display().to_string());
        downloader.record_pending(url, "まだ", Some(&saved));
        let inherited = |plugin: Option<&str>| {
            let mut metadata = WorkMetadata::new("投稿", url).series(plugin.map(str::to_string), None);
            let copies = downloader.previous_copies(url, url);
            inherit_series(&mut metadata, url, &copies);
            (metadata.series, metadata.number)
        };
        let expected = |name: &str, number: Option<&str>| (Some(name.to_string()), number.map(str::to_string));
        assert_eq!(inherited(None), expected("連載", Some("2")));
        assert_eq!(inherited(Some(" ")), expected("連載", Some("2")));
        assert_eq!(inherited(Some("新")), expected("新", None), "プラグインの値を優先する");

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn drop_pending_removes_the_body_only_work_so_the_full_one_can_take_its_name() {
        let url = "https://creators.example/beta/user/1/post/2";
        // プラグインが作品に付ける取得元URLは、ダウンロードするURLと違うことがある。
        let source_url = "https://creators.example/post/2?from=beta";
        for (i, embedded) in [url, source_url].into_iter().enumerate() {
            // 索引DBが開いたままで、Windowsでは前の回のフォルダが残る([`temp_dir`]参照)ため、回ごとに分ける。
            let dir = temp_dir(&format!("drop-pending-{i}"));
            let work_dir = dir.join("creators.example").join("作者");
            let saved = work_dir.join("投稿.cbz");
            write_saved(&saved, embedded, &[]);
            // 外部リンクから落としたファイルは、作り直した作品へ引き継ぐ。
            std::fs::create_dir_all(work_dir.join("投稿.files")).unwrap();

            let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
            downloader.record_pending(url, "まだ", Some(&saved));
            downloader
                .used_names
                .entry(work_dir.clone())
                .or_default()
                .insert("投稿".to_string());

            downloader.drop_pending(url, source_url);
            assert!(!saved.exists());
            assert!(work_dir.join("投稿.files").is_dir());
            assert!(!downloader.is_pending(url));
            assert!(
                !downloader.used_names[&work_dir].contains("投稿"),
                "同じ名前で書き出せる"
            );
            drop(downloader);
            let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
            assert!(!downloader.is_pending(url), "DBからも消える");

            drop(downloader);
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn drop_pending_leaves_a_work_that_took_the_place_of_the_trashed_one() {
        let url = "https://creators.example/beta/user/1/post/2";
        let other = "https://creators.example/beta/user/1/post/3";
        let occupants: [&dyn Fn(&Path); 4] = [
            &|path| write_saved(path, other, &[b"page"]),
            &|path| write_saved(path, other, &[]),
            // 取得元が同じでも、ページがあれば仮に保存したものではない。
            &|path| write_saved(path, url, &[b"page"]),
            &|path| std::fs::write(path, b"unreadable").unwrap(),
        ];
        for (i, occupy) in occupants.into_iter().enumerate() {
            // 索引DBが開いたままで、Windowsでは前の回のフォルダが残る([`temp_dir`]参照)ため、回ごとに分ける。
            let dir = temp_dir(&format!("drop-pending-other-{i}"));
            let saved = dir.join("投稿.cbz");
            write_saved(&saved, url, &[]);
            let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
            downloader.record_pending(url, "まだ", Some(&saved));

            let trash = dir.join(crate::trash::TRASH_DIR_NAME).join("id1");
            crate::trash::move_to_trash(&saved, &trash).unwrap();
            occupy(&saved);
            let before = std::fs::read(&saved).unwrap();
            downloader.drop_pending(url, url);
            assert_eq!(std::fs::read(&saved).ok(), Some(before));
            assert!(!downloader.is_pending(url));
            assert!(trash.join("work/投稿.cbz").is_file());

            drop(downloader);
            std::fs::remove_dir_all(&dir).ok();
        }
    }

    #[test]
    fn is_known_round_trips_and_respects_missing_files() {
        let dir = temp_dir("is-known");
        let cbz_path = dir.join("作品.cbz");
        std::fs::write(&cbz_path, b"dummy").unwrap();

        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert!(!downloader.is_known("https://example.com/a"), "未記録のURLはfalse");
        insert_row(&downloader, "https://example.com/a", &cbz_path);
        drop(downloader);

        // 履歴キャッシュは起動時に1回読み込むため、DBへの反映を確認するには
        // インスタンスを作り直す必要がある(通常の実行では書き込みは
        // download_one経由でキャッシュも同時に更新されるため問題にならない)。
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert!(
            downloader.is_known("https://example.com/a"),
            "記録済み+ファイル現存ならtrue"
        );

        // ファイル存在チェックは読み込んだディレクトリ一覧のスナップショット
        // で行うため、明示的に `refresh_existing_file_names` を呼ぶまでは
        // 削除に追従しない(Web版のレジストリ経由で使い回されるインスタンスの
        // ために、起動時の1回きりではなく明示的な再読み込み手段にしている)。
        std::fs::remove_file(&cbz_path).unwrap();
        assert!(
            downloader.is_known("https://example.com/a"),
            "再読み込みするまではスナップショットのままtrue"
        );
        downloader.refresh_existing_file_names();
        assert!(
            !downloader.is_known("https://example.com/a"),
            "refresh_existing_file_namesでファイル削除が反映されfalse"
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn commit_marks_group_aliases_as_downloaded_to_the_same_path_and_clears_their_failures() {
        // 親子の投稿のように、1件のダウンロードが複数のURL分の
        // 内容をまとめてカバーする場合(`WorkMetadata::also_covers`)、それらの
        // URLも同じ保存先として記録され、後から別々に一覧・一括ダウンロードの
        // 対象に入っても重複ダウンロードされない(already_downloaded/is_known
        // で拾えるようになる)ことを確認する。
        let dir = temp_dir("group-aliases");
        let cbz_path = dir.join("作品.cbz");
        std::fs::write(&cbz_path, b"dummy").unwrap();

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        downloader.record_failure("https://example.com/primary", "boom");
        downloader.record_failure("https://example.com/sibling-1", "boom");
        downloader.record_failure("https://example.com/unrelated", "boom");
        let also_covers = vec![
            "https://example.com/primary".to_string(),
            "https://example.com/sibling-1".to_string(),
            "https://example.com/sibling-2".to_string(),
        ];
        downloader.commit("https://example.com/primary", &cbz_path, &also_covers);

        for url in [
            "https://example.com/primary",
            "https://example.com/sibling-1",
            "https://example.com/sibling-2",
        ] {
            assert_eq!(downloader.already_downloaded(url), Some(cbz_path.clone()), "{url}");
        }
        assert_eq!(
            downloader.failed_urls(),
            vec!["https://example.com/unrelated".to_string()],
            "記録したURLの失敗履歴だけが消える"
        );

        // sqliteにも記録され、再読み込み後も残ること。
        drop(downloader);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(
            downloader.already_downloaded("https://example.com/sibling-1"),
            Some(cbz_path)
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn remembered_published_at_is_overwritten_and_survives_reopening() {
        let dir = temp_dir("listing-published-at");
        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        let a = "https://example.com/a";
        assert_eq!(downloader.remembered_published_at(a), None);

        // バインド変数の上限を超える件数でも記録できる(チャンクに分ける)。
        let many: Vec<(String, String)> = (0..1000)
            .map(|i| {
                (
                    format!("https://example.com/{i}"),
                    "2018-06-30T21:30:00+09:00".to_string(),
                )
            })
            .collect();
        downloader.remember_published_at(many.iter().map(|(u, d)| (u.as_str(), d.as_str())));
        downloader.remember_published_at([(a, "2021-02-15T19:41:33+09:00")]);
        // 再掲載などで日付が変わったら新しい値にする。
        downloader.remember_published_at([(a, "2025-02-02T20:24:00+09:00")]);
        drop(downloader);

        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(
            downloader.remembered_published_at(a).as_deref(),
            Some("2025-02-02T20:24:00+09:00")
        );
        assert_eq!(
            downloader.remembered_published_at("https://example.com/999").as_deref(),
            Some("2018-06-30T21:30:00+09:00")
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cached_listing_page_round_trips_and_is_none_when_absent() {
        let dir = temp_dir("listing-page-cache");
        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        let listing_url = "https://example.com/search?q=a";

        assert!(
            downloader.cached_listing_page(listing_url, 1).is_none(),
            "未保存のページはNone"
        );

        let items = vec![CachedListingItem {
            url: "https://example.com/a".to_string(),
            title: "作品A".to_string(),
            thumbnail_url: Some("https://example.com/a.jpg".to_string()),
            author: None,
            description: None,
            published_at: None,
        }];
        downloader.cache_listing_page(listing_url, 1, &items);
        assert_eq!(downloader.cached_listing_page(listing_url, 1), Some(items));

        // 空の一覧も「これ以上ページが無い」印として保存できる。
        downloader.cache_listing_page(listing_url, 2, &[]);
        assert_eq!(downloader.cached_listing_page(listing_url, 2), Some(vec![]));

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn cached_listing_page_does_not_leak_between_different_listing_urls() {
        // 同じ出力先フォルダ(=同じDBファイル)へ向く別タスク(別URL)が、
        // ページ番号だけでキャッシュを共有してしまわないことの回帰テスト。
        let dir = temp_dir("listing-page-cache-isolation");
        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();

        let items_a = vec![CachedListingItem {
            url: "https://example.com/a".to_string(),
            title: "作品A".to_string(),
            thumbnail_url: None,
            author: None,
            description: None,
            published_at: None,
        }];
        downloader.cache_listing_page("https://example.com/search?q=a", 1, &items_a);

        assert!(
            downloader
                .cached_listing_page("https://example.com/search?q=b", 1)
                .is_none(),
            "別URLの1ページ目のキャッシュを誤って再利用してはならない"
        );
        assert_eq!(
            downloader.cached_listing_page("https://example.com/search?q=a", 1),
            Some(items_a)
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_legacy_listing_page_cache_table_is_replaced_with_the_new_schema() {
        // 旧バージョン(`page_number`のみ主キー、`listing_url`列なし)のテーブルが
        // 残っていても初期化に失敗せず、新スキーマとして使えること。
        let dir = temp_dir("listing-page-cache-legacy-migration");
        let db_path = dir.join(".comic-scraper-downloaded.sqlite3");
        {
            let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
            downloader.rt.block_on(async {
                downloader
                    .db
                    .execute_unprepared("DROP TABLE listing_page_cache")
                    .await
                    .unwrap();
                downloader
                    .db
                    .execute_unprepared(
                        "CREATE TABLE listing_page_cache (page_number INTEGER PRIMARY KEY, content_json TEXT NOT NULL)",
                    )
                    .await
                    .unwrap();
                downloader
                    .db
                    .execute_unprepared("INSERT INTO listing_page_cache (page_number, content_json) VALUES (1, '[]')")
                    .await
                    .unwrap();
            });
        }
        assert!(db_path.exists());

        let downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert!(
            downloader
                .cached_listing_page("https://example.com/search?q=a", 1)
                .is_none(),
            "旧スキーマの行はテーブルごと作り直され引き継がれない"
        );
        let items = vec![CachedListingItem {
            url: "https://example.com/a".to_string(),
            title: "作品A".to_string(),
            thumbnail_url: None,
            author: None,
            description: None,
            published_at: None,
        }];
        downloader.cache_listing_page("https://example.com/search?q=a", 1, &items);
        assert_eq!(
            downloader.cached_listing_page("https://example.com/search?q=a", 1),
            Some(items)
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn failure_is_recorded_and_cleared() {
        let dir = temp_dir("failure");
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();

        downloader.record_failure("https://example.com/a", "boom");
        assert_eq!(downloader.failed_urls(), vec!["https://example.com/a".to_string()]);

        downloader.clear_failure("https://example.com/a");
        assert!(downloader.failed_urls().is_empty());

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn nothing_to_download_is_not_a_failure_and_clears_an_earlier_one() {
        let dir = temp_dir("nothing-to-download");
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        let url = "https://example.com/a";
        downloader.record_failure(url, "以前の失敗");

        let err = downloader
            .scraped(
                url,
                Err(ScraperError::NothingToDownload {
                    item: "投稿 'a'".into(),
                    reason: "投票だけの投稿です".into(),
                }),
            )
            .unwrap_err();
        assert!(matches!(err, DownloadItemError::NothingToDownload { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "投稿 'a' に取得するものはありません(投票だけの投稿です)"
        );
        assert!(downloader.failed_urls().is_empty(), "失敗履歴には残さない");

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn not_yet_available_is_not_a_failure_and_clears_an_earlier_one() {
        let dir = temp_dir("not-yet-available");
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        let url = "https://example.com/a";
        downloader.record_failure(url, "以前の失敗");
        let not_yet = || {
            Err(ScraperError::NotYetAvailable {
                item: "投稿 'a'".into(),
                reason: "まだ取り込まれていません".into(),
            })
        };

        let err = downloader.scraped(url, not_yet()).unwrap_err();
        assert!(matches!(err, DownloadItemError::NotYetAvailable { .. }), "{err:?}");
        assert_eq!(
            err.to_string(),
            "投稿 'a' はまだ取得できません(まだ取り込まれていません)"
        );
        assert!(downloader.failed_urls().is_empty(), "失敗履歴には残さない");

        let err = downloader
            .scraped(url, Err(ScraperError::Parse("x".into())))
            .unwrap_err();
        assert!(matches!(err, DownloadItemError::Scrape(_)));
        assert_eq!(
            downloader.failed_urls(),
            vec![url.to_string()],
            "ほかの失敗は従来どおり記録する"
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn domain_of_extracts_the_host_and_falls_back_to_unknown() {
        assert_eq!(domain_of("https://board.example/posts/1"), "board.example");
        assert_eq!(domain_of("https://example.com:8080/x"), "example.com");
        assert_eq!(domain_of("not a url"), "unknown");
    }

    #[test]
    fn unique_output_path_does_not_reuse_a_name_whose_file_already_exists() {
        let dir = temp_dir("unique-name");
        // 履歴DB上は何も知らない(usedは空)状態でも、起動時に読み込んだ
        // ディレクトリ一覧に既に同名のファイルがあれば、それを上書きする
        // 名前を返してはならない。
        std::fs::write(dir.join("作品.cbz"), b"existing").unwrap();

        let mut used = HashSet::new();
        let existing_file_names: HashSet<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        let path = unique_output_path(&dir, "作品", |s| format!("{s}.cbz"), &mut used, &existing_file_names);
        assert_eq!(path, dir.join("作品 (2).cbz"));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// cbzと作品フォルダは名前(拡張子を除いた部分)を共有しないこと。
    #[test]
    fn unique_output_path_does_not_share_a_name_between_cbz_and_work_folders() {
        let existing: HashSet<std::ffi::OsString> = ["作品.cbz".into(), "動画".into()].into_iter().collect();
        let mut used = HashSet::new();

        let folder = unique_output_path(Path::new("/lib"), "作品", |s| s.to_string(), &mut used, &existing);
        assert_eq!(
            folder,
            Path::new("/lib").join("作品 (2)"),
            "同名のcbzがあれば作品フォルダも別名にする"
        );
        let cbz = unique_output_path(Path::new("/lib"), "動画", |s| format!("{s}.cbz"), &mut used, &existing);
        assert_eq!(
            cbz,
            Path::new("/lib").join("動画 (2).cbz"),
            "同名の作品フォルダがあればcbzも別名にする"
        );
    }

    #[test]
    fn unique_output_path_treats_names_differing_only_in_case_as_the_same() {
        let existing: HashSet<std::ffi::OsString> = ["ABC.cbz".into()].into_iter().collect();
        let mut used = HashSet::new();

        let first = unique_output_path(Path::new("/lib"), "abc", |s| format!("{s}.cbz"), &mut used, &existing);
        assert_eq!(first, Path::new("/lib").join("abc (2).cbz"));
        let second = unique_output_path(
            Path::new("/lib"),
            "Abc (2)",
            |s| format!("{s}.cbz"),
            &mut used,
            &existing,
        );
        assert_eq!(second, Path::new("/lib").join("Abc (2) (2).cbz"));
    }

    #[test]
    fn sanitize_filename_replaces_characters_that_are_invalid_on_any_filesystem() {
        assert_eq!(sanitize_filename("a/b\\c:d*e?f\"g<h>i|j\tk"), "a_b_c_d_e_f_g_h_i_j_k");
        assert_eq!(sanitize_filename("  作品 v1.2. . "), "作品 v1.2");
        assert_eq!(sanitize_filename("..."), "untitled");
        assert_eq!(sanitize_filename(""), "untitled");
    }

    #[test]
    fn sanitize_filename_strips_leading_dots_so_work_folders_are_not_hidden() {
        assert_eq!(sanitize_filename(".hack//SIGN"), "hack__SIGN");
        assert_eq!(sanitize_filename(" ..作品"), "作品");
    }

    #[test]
    fn sanitize_filename_limits_the_length_in_bytes_not_characters() {
        let name = sanitize_filename(&"あ".repeat(300));
        assert_eq!(name, "あ".repeat(MAX_FILE_NAME_BYTES / 3));

        // 切り詰めた位置が空白・`.`なら、それも落とす。
        let title = format!("{} .tail", "a".repeat(MAX_FILE_NAME_BYTES - 2));
        assert_eq!(sanitize_filename(&title), "a".repeat(MAX_FILE_NAME_BYTES - 2));
    }

    #[test]
    fn sanitize_filename_avoids_windows_reserved_device_names() {
        assert_eq!(sanitize_filename("CON"), "_CON");
        assert_eq!(sanitize_filename("nul.txt"), "_nul.txt");
        assert_eq!(sanitize_filename("com1 .x"), "_com1 .x");
        assert_eq!(sanitize_filename("CONSOLE"), "CONSOLE");
        assert_eq!(sanitize_filename("COM10"), "COM10");
    }

    #[test]
    fn file_stem_name_keeps_dots_in_work_folder_names() {
        assert_eq!(file_stem_name(Path::new("/lib/作品 v1.2.cbz")), "作品 v1.2");
        assert_eq!(file_stem_name(Path::new("/lib/作品 v1.2")), "作品 v1.2");
    }

    #[test]
    fn migrates_legacy_tsv_manifest_on_first_run() {
        let dir = temp_dir("migrate");
        let cbz_path = dir.join("旧作品.cbz");
        std::fs::write(&cbz_path, b"dummy").unwrap();
        std::fs::write(
            dir.join(".comic-scraper-downloaded.tsv"),
            format!("https://example.com/legacy\t{}\n", cbz_path.display()),
        )
        .unwrap();

        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(
            downloader.already_downloaded("https://example.com/legacy"),
            Some(cbz_path)
        );

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `downloads`テーブルに記録が無くても(=別環境でダウンロードされて
    /// 絶対パスが食い違う、または手動でコピーされてきた)、cbzに埋め込まれた
    /// URLが一致すれば`already_downloaded`/`is_known`が拾えること
    /// (`known`のstruct doc、[`crate::library::source_url_index`]参照)。
    #[test]
    fn already_downloaded_is_recognized_from_the_url_embedded_in_the_cbz_even_without_a_manifest_row() {
        use crate::model::{PageImage, ScrapedWork, WorkMetadata};

        let dir = temp_dir("embedded-url");
        let cbz_path = dir.join("作品.cbz");
        let work = ScrapedWork {
            metadata: WorkMetadata {
                title: "作品".to_string(),
                author: None,
                source_url: "https://example.com/embedded".to_string(),
                tags: vec![],
                ..Default::default()
            },
            pages: vec![PageImage::in_memory(0, "001.jpg", vec![0u8; 4])],
        };
        crate::cbz::write_cbz(&cbz_path, &work).unwrap();

        // `downloads`テーブルへは一切書き込んでいない(=別環境で保存された
        // 想定)。それでも埋め込みURLから拾えること。
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(
            downloader.already_downloaded("https://example.com/embedded"),
            Some(cbz_path.clone())
        );
        assert!(downloader.is_known("https://example.com/embedded"));

        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn write_history(dir: &Path, rows: &[(&str, &str)]) {
        std::fs::create_dir_all(dir).unwrap();
        let downloader = BatchDownloader::try_new(dir.to_path_buf()).unwrap();
        for (url, path) in rows {
            insert_row(&downloader, url, Path::new(path));
        }
    }

    #[test]
    fn history_urls_include_aliases_of_the_work() {
        let dir = temp_dir("history-urls");
        let site = dir.join("site");
        for folder in ["other", "mysite", "site"] {
            std::fs::create_dir_all(dir.join(folder)).unwrap();
        }
        let work = site.join("作品.cbz");
        for path in [
            &work,
            &dir.join("作品.cbz"),
            &dir.join("other/作品.cbz"),
            &dir.join("mysite/作品.cbz"),
        ] {
            std::fs::write(path, b"dummy").unwrap();
        }
        let here = work.display().to_string();
        write_history(
            &dir,
            &[
                ("https://example.com/a", &here),
                ("https://example.com/alias", &here),
                ("https://example.com/windows", r"D:\lib\site\作品.cbz"),
                ("https://example.com/relative", "output/site/作品.cbz"),
                (
                    "https://example.com/other",
                    &dir.join("other/作品.cbz").display().to_string(),
                ),
                ("https://example.com/top", &dir.join("作品.cbz").display().to_string()),
                (
                    "https://example.com/longer",
                    &site.join("別の作品.cbz").display().to_string(),
                ),
                ("https://example.com/mysite", r"D:\lib\mysite\作品.cbz"),
            ],
        );
        // 出力先を下のフォルダにしたタスクの履歴も見る。仮に保存した作品の記録も含める。
        write_history(&site, &[("https://example.com/sub", &here)]);
        let mut downloader = BatchDownloader::try_new(site.clone()).unwrap();
        downloader.record_pending("https://example.com/pending", "まだ", Some(&work));
        drop(downloader);

        let mut urls = history_urls_of(&work, &dir, &[]).unwrap();
        urls.sort();
        assert_eq!(
            urls,
            ["a", "alias", "pending", "relative", "sub", "windows"].map(|name| format!("https://example.com/{name}"))
        );
        // 直下の作品は、下のフォルダにある同じ名前の作品の行と取り違えない。
        assert_eq!(
            history_urls_of(&dir.join("作品.cbz"), &dir, &[]).unwrap(),
            ["https://example.com/top"]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn looking_up_history_does_not_create_a_database() {
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("site/作品.cbz");
        assert!(history_urls_of(&work, dir.path(), &[]).unwrap().is_empty());
        repoint_history(
            &work,
            &dir.path().join("site/作品 (2).cbz"),
            dir.path(),
            &[],
            &["https://example.com/a".to_string()],
        )
        .unwrap();
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn repointed_history_stays_known() {
        let dir = temp_dir("repoint-history");
        let (from, to) = (dir.join("site/作品.cbz"), dir.join("site/作品 (2).cbz"));
        std::fs::create_dir_all(from.parent().unwrap()).unwrap();
        std::fs::write(&to, b"dummy").unwrap();
        let (url, pending, other) = (
            "https://example.com/a",
            "https://example.com/pending",
            "https://example.com/other",
        );
        write_history(
            &dir,
            &[
                (url, r"D:\lib\site\作品.cbz"),
                (other, &dir.join("作品.cbz").display().to_string()),
            ],
        );
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        downloader.record_pending(pending, "まだ", Some(&from));
        assert!(!downloader.is_known(url));

        let urls = history_urls_of(&from, &dir, &[]).unwrap();
        repoint_history(&from, &to, &dir, &[], &urls).unwrap();
        downloader.repoint_known(&from, &to, &urls);
        downloader.refresh_existing_file_names();
        assert!(downloader.is_known(url));
        assert!(!downloader.is_known(other));
        assert_eq!(downloader.pending_for(pending).unwrap().1, Some(to.clone()));

        // 履歴を読み直しても同じ。
        drop(downloader);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        assert_eq!(downloader.already_downloaded(url), Some(to.clone()));
        assert!(!downloader.is_known(other));
        assert_eq!(downloader.pending_for(pending).unwrap().1, Some(to));
        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 出力先が正規化されていないパスでも、正規化された作品のパスと照合できる。
    #[cfg(unix)]
    #[test]
    fn repointing_works_when_the_output_dir_is_not_canonical() {
        let dir = temp_dir("repoint-link");
        let (real, link) = (dir.join("real"), dir.join("link"));
        std::fs::create_dir(&real).unwrap();
        std::os::unix::fs::symlink(&real, &link).unwrap();
        let real = real.canonicalize().unwrap();
        let (from, to) = (real.join("作品.cbz"), real.join("作品 (2).cbz"));
        std::fs::write(&to, b"dummy").unwrap();
        let url = "https://example.com/a";
        write_history(&link, &[(url, &link.join("作品.cbz").display().to_string())]);
        let mut downloader = BatchDownloader::try_new(link).unwrap();
        assert!(!downloader.is_known(url));
        downloader.repoint_known(&from, &to, &[url.to_string()]);
        assert!(downloader.is_known(url));
        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// `from`(削除された後に別の作品が保存されたパス)から`to`へ復元したときの、付け替え。
    /// `rows`は`from`を指す行、`urls`は削除時に集めたURL。`to`へ移った行を返す。
    fn repointed(occupant_web: Option<&str>, restored_web: &str, rows: &[&str], urls: &[&str]) -> Vec<String> {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().to_path_buf();
        let (from, to) = (dir.join("作品.cbz"), dir.join("作品 (2).cbz"));
        if let Some(web) = occupant_web {
            write_saved(&from, web, &[b"new"]);
        }
        write_saved(&to, restored_web, &[b"old"]);
        let recorded = from.display().to_string();
        write_history(
            &dir,
            &rows.iter().map(|url| (*url, recorded.as_str())).collect::<Vec<_>>(),
        );
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        // 索引から補われた分は除き、履歴の行だけを比べる。
        downloader.known = rows.iter().map(|url| (String::from(*url), recorded.clone())).collect();

        let urls: Vec<String> = urls.iter().map(|url| String::from(*url)).collect();
        repoint_history(&from, &to, &dir, &[], &urls).unwrap();
        downloader.repoint_known(&from, &to, &urls);

        let mut moved = history_urls_of(&to, &dir, &[]).unwrap();
        moved.sort();
        let to = to.display().to_string();
        let mut known: Vec<String> = downloader
            .known
            .iter()
            .filter(|(_, path)| **path == to)
            .map(|(url, _)| url.clone())
            .collect();
        known.sort();
        assert_eq!(known, moved, "メモリ上の履歴も同じになる");
        moved
    }

    /// 削除した後に同じ名前で保存された別の作品の履歴は、付け替えない。
    #[test]
    fn repointing_leaves_every_row_of_the_work_that_took_the_name() {
        let (old, old_alias) = ("https://example.com/old", "https://example.com/old-alias");
        let (new, new_alias) = ("https://example.com/new", "https://example.com/new-alias");
        let rows = [old, old_alias, new, new_alias];
        assert_eq!(
            repointed(Some(new), old, &rows, &[old, old_alias]),
            [old, old_alias],
            "別のURLも兼ねる作品"
        );
        assert_eq!(
            repointed(Some("https://example.com/web"), old, &rows, &[old, old_alias]),
            [old, old_alias],
            "ダウンロードしたURLと、埋め込まれた取得元URLが違う作品"
        );
    }

    /// ブロックを解除して同じ作品を取り直していれば、行はどちらの作品のものか区別できない。
    #[test]
    fn repointing_leaves_the_rows_to_a_new_copy_of_the_same_work() {
        let (url, alias, web) = (
            "https://example.com/a",
            "https://example.com/alias",
            "https://example.com/web",
        );
        let none: [&str; 0] = [];
        assert_eq!(repointed(Some(url), url, &[url, alias], &[url, alias]), none);
        assert_eq!(repointed(Some(web), web, &[url, alias], &[url, alias]), none);
    }

    /// 履歴に無く、埋め込まれたURLから取得済みとみなしていた作品。
    #[test]
    fn repointing_moves_a_work_known_only_by_its_embedded_url() {
        let dir = temp_dir("repoint-embedded");
        let (from, to) = (dir.join("作品.cbz"), dir.join("作品 (2).cbz"));
        let url = "https://example.com/a";
        write_saved(&from, url, &[b"p"]);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        std::fs::rename(&from, &to).unwrap();
        downloader.repoint_known(&from, &to, &[]);
        downloader.refresh_existing_file_names();
        assert!(downloader.is_known(url));
        drop(downloader);
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 作品がゴミ箱にある間に作られたインスタンスは、埋め込まれたURLを知らない。復元したら
    /// 取得済みとみなす。
    #[test]
    fn repointing_learns_the_embedded_url_of_a_restored_work() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("library");
        std::fs::create_dir(&dir).unwrap();
        let url = "https://example.com/a";
        for (from, to) in [("作品.cbz", "作品.cbz"), ("作品.cbz", "作品 (2).cbz")] {
            let (from, to) = (dir.join(from), dir.join(to));
            let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
            assert!(!downloader.is_known(url));
            write_saved(&to, url, &[b"p"]);
            downloader.repoint_known(&from, &to, &[]);
            assert_eq!(downloader.already_downloaded(url), Some(to.clone()));
            std::fs::remove_file(&to).unwrap();
        }

        // 既に知っているURLと、取得待ちのURLは変えない。
        let (kept, to) = (dir.join("別.cbz"), dir.join("作品.cbz"));
        write_saved(&kept, url, &[b"p"]);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        write_saved(&to, url, &[b"p"]);
        downloader.repoint_known(&to, &to, &[]);
        assert_eq!(downloader.already_downloaded(url), Some(kept));
        let pending = "https://example.com/pending";
        let body = dir.join("本文だけ.cbz");
        write_saved(&body, pending, &[]);
        downloader.record_pending(pending, "まだ", Some(&body));
        downloader.repoint_known(&body, &body, &[]);
        assert!(!downloader.is_known(pending));

        // 別の出力先の作品は関係ない。
        let outside = root.path().join("外.cbz");
        write_saved(&outside, "https://example.com/outside", &[b"p"]);
        downloader.repoint_known(&outside, &outside, &[]);
        assert!(!downloader.is_known("https://example.com/outside"));
    }

    /// 別の環境(コンテナ等)で記録したパスも、改名したフォルダの中の作品なら直す。
    #[test]
    fn a_renamed_folder_is_found_in_paths_recorded_elsewhere() {
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().to_path_buf();
        let (from, to) = (dir.join("F"), dir.join("G"));
        write_saved(&to.join("作品.cbz"), "", &[b"p"]);
        // フォルダの名前と同じ作者の、フォルダの外の作品。
        write_saved(&dir.join("site").join("F").join("作品.cbz"), "", &[b"p"]);
        let record = WorkRecord::new(&from, &dir).unwrap();
        let native = |path: PathBuf| Some(path.display().to_string());
        assert_eq!(
            record.renamed(&from.join("無い.cbz").display().to_string(), &to),
            native(to.join("無い.cbz"))
        );
        assert_eq!(
            record.renamed("/app/output/F/作品.cbz", &to),
            native(to.join("作品.cbz"))
        );
        assert_eq!(
            record.renamed(r"D:\output\F\作品.cbz", &to),
            native(to.join("作品.cbz"))
        );
        for unrelated in [
            "/app/output/site/F/作品.cbz",
            "/app/output/F/無い.cbz",
            "/app/output/F2/作品.cbz",
            &dir.join("site/F/作品.cbz").display().to_string(),
            &from.display().to_string(),
        ] {
            assert_eq!(record.renamed(unrelated, &to), None, "{unrelated}");
        }
        let outside = WorkRecord::outside(&from, &dir.join("tasks"));
        assert_eq!(
            outside.renamed(&from.join("a.cbz").display().to_string(), &to),
            native(to.join("a.cbz"))
        );
        assert_eq!(outside.renamed("/app/output/F/作品.cbz", &to), None);
    }

    #[test]
    fn without_a_folder_the_destination_is_unchanged() {
        let manager = PluginManager::empty(
            crate::concurrency::DomainLimits::unlimited(),
            crate::http::HttpOptions::default(),
        )
        .unwrap();
        let of = |folder, url: &str, author: Option<&str>| {
            let metadata = WorkMetadata::new("作品", url).author(author.map(str::to_string));
            destination_dir(Path::new("out"), &manager, folder, url, &metadata)
        };
        let (out, url) = (Path::new("out"), "https://example.com/1");
        assert_eq!(of(None, url, Some("作者")), out.join("example.com").join("作者"));
        assert_eq!(of(None, "", Some("作者")), out.join("作者"));
        assert_eq!(of(None, "", None), out);
        assert_eq!(of(Some("F"), url, Some("作者")), out.join("F").join("作者"));
        assert_eq!(of(Some("F"), url, None), out.join("F"));
    }

    /// 手元のファイルからの登録は、記録された作品がもう無ければ断らない。保存先のドライブが
    /// 外れているだけのときは、無くなったとはみなさない。
    #[test]
    fn storing_is_refused_only_while_the_recorded_work_exists() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().join("library");
        std::fs::create_dir(&dir).unwrap();
        let manager = PluginManager::empty(
            crate::concurrency::DomainLimits::unlimited(),
            crate::http::HttpOptions::default(),
        )
        .unwrap();
        let downloader = Mutex::new(BatchDownloader::try_new(dir.clone()).unwrap());
        let url = "https://example.com/1";
        let store = || {
            store_shared(
                &downloader,
                &manager,
                url,
                None,
                &WorkMetadata::new("作品", url),
                |stem| format!("{stem}.cbz"),
                |path, _| {
                    write_saved(path, url, &[b"p"]);
                    Ok(())
                },
            )
        };
        let first = store().unwrap();
        assert!(matches!(store(), Err(StoreError::AlreadySaved(path)) if path == first));

        #[cfg(unix)]
        {
            let away = temp.path().join("away");
            std::fs::rename(&dir, &away).unwrap();
            std::fs::create_dir(&dir).unwrap();
            assert!(
                matches!(store(), Err(StoreError::AlreadySaved(_))),
                "ドライブが外れている"
            );
            std::fs::remove_dir(&dir).unwrap();
            std::fs::rename(&away, &dir).unwrap();
        }

        std::fs::remove_file(&first).unwrap();
        let second = store().unwrap();
        assert!(second.is_file());
        assert!(matches!(store(), Err(StoreError::AlreadySaved(path)) if path == second));
    }

    /// 削除した作品の履歴はゴミ箱を指すので、取得済みとはみなさない。別の作品が同じ名前で
    /// 保存されていても同じ。
    #[test]
    fn history_in_the_trash_is_not_known_until_it_is_restored() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let site = dir.join("site");
        std::fs::create_dir(&site).unwrap();
        let (work, trash_dir) = (site.join("作品.cbz"), dir.join(".fetchtrove-trash/1"));
        let (url, alias, copied) = (
            "https://example.com/1",
            "https://example.com/alias",
            "https://example.com/copied",
        );
        let pending = "https://example.com/pending";
        write_saved(&work, url, &[b"p"]);
        // `copied`は、単独でも保存してある。
        let copy = dir.join("写し.cbz");
        write_saved(&copy, copied, &[b"p"]);
        // 出力先を下のフォルダにしたタスクの履歴も直す。
        let here = work.display().to_string();
        write_history(&dir, &[(url, &here), (alias, &here), (copied, &here)]);
        write_history(&site, &[(alias, &here)]);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        for known in [url, alias, copied] {
            downloader.known.insert(known.to_string(), here.clone());
        }
        downloader.record_pending(pending, "まだ", Some(&work));

        let urls = history_urls_of(&work, &dir, &[]).unwrap();
        crate::trash::move_to_trash(&work, &trash_dir).unwrap();
        crate::library::unindex_work(&work).unwrap();
        write_saved(&work, "https://example.com/2", &[b"other"]);
        let trashed = crate::trash::trashed_path(&trash_dir, &work);
        repoint_history(&work, &trashed, &dir, &[], &urls).unwrap();
        downloader.trash_known(&work, &trashed, &urls);

        let check = |downloader: &BatchDownloader| {
            assert!(!downloader.is_known(url) && !downloader.is_known(alias));
            assert!(downloader.is_known(copied), "別に保存してある");
            assert!(downloader.pending_for(pending).is_none(), "作品ページを見直す");
        };
        check(&downloader);
        downloader.refresh_existing_file_names();
        check(&downloader);
        check(&BatchDownloader::try_new(dir.clone()).unwrap());
        assert!(!BatchDownloader::try_new(site.clone()).unwrap().is_known(alias));

        let restored = site.join("作品 (2).cbz");
        crate::trash::restore_from_trash(&trash_dir, &restored).unwrap();
        restore_history(&work, &restored, &dir, &[], &urls).unwrap();
        downloader.repoint_known(&work, &restored, &urls);
        let mut site_downloader = BatchDownloader::try_new(site).unwrap();
        assert_eq!(site_downloader.already_downloaded(alias), Some(restored.clone()));
        for mut downloader in [downloader, BatchDownloader::try_new(dir.clone()).unwrap()] {
            for known in [url, alias] {
                assert_eq!(downloader.already_downloaded(known), Some(restored.clone()));
            }
            assert_eq!(downloader.already_downloaded(copied), Some(copy.clone()));
            assert_eq!(downloader.pending_for(pending).unwrap().1, Some(restored.clone()));
        }
    }

    /// 取得待ちの仮の作品を削除した後に本体が取れても、ゴミ箱の中のものは消さない。
    #[test]
    fn a_trashed_body_only_work_is_not_removed_when_the_body_arrives() {
        let temp = tempfile::tempdir().unwrap();
        let dir = temp.path().canonicalize().unwrap();
        let (work, trash_dir) = (dir.join("投稿.cbz"), dir.join(".fetchtrove-trash/1"));
        let url = "https://example.com/1";
        write_saved(&work, url, &[]);
        let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
        downloader.record_pending(url, "まだ", Some(&work));
        crate::trash::move_to_trash(&work, &trash_dir).unwrap();
        let trashed = crate::trash::trashed_path(&trash_dir, &work);
        downloader.trash_known(&work, &trashed, &[url.to_string()]);

        downloader.drop_pending(url, url);
        assert!(!downloader.is_pending(url));
        assert!(trashed.is_file());
    }
}
