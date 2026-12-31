//! `plugins/` ディレクトリ内のスクレイパープラグイン(`.wasm`)を読み込み、
//! 実際のHTTPリクエストを伴う収集処理を駆動するモジュール。
//!
//! # 役割分担
//!
//! プラグイン(Extism上のWebAssemblyプラグイン)の仕事はHTML等の
//! **解析だけ**で、リクエストは自分では投げない。プラグインが呼べるホスト関数は
//! `fetch`(URLの取得)だけで、HTTPは[`crate::http::Fetcher`]が行う。一覧の
//! 巡回(ページ送り・キャッシュ・打ち切り)、画像のダウンロード、進捗の報告も
//! このモジュールの仕事(プロトコルの詳細は`scraper-plugin-protocol`の
//! クレートドキュメント参照)。wasmの実行自体は[Extism](https://extism.org/)の
//! Rustホストランタイム(`extism`クレート、内部でwasmtimeを使用)に任せている。
//!
//! # インスタンス
//!
//! プラグインはサーバー起動時に全部読み込んでコンパイルしておき([`CompiledPlugin`]、
//! ロード時にプラグインから対応ドメインの一覧も読み出す)、1回の作業(一覧の展開/
//! 1作品のスクレイプ)ごとに`Plugin::new_from_compiled`で**新しいインスタンス**を
//! 安価に作って実行する。インスタンスは作業をまたいで状態を持たず、スレッド間で
//! 共有もしないため、ロックは不要で、複数のワーカースレッドが同じプラグインを
//! 並行して実行できる(HTTP待ちで止まるのはその作業のインスタンスだけ)。
//! ホスト関数`fetch`が使う「この作業だけの文脈」は`Plugin::call_with_host_context`で
//! 呼び出しごとに差し込む(コンパイル時に全インスタンスで共有される`UserData`は
//! 使わない)。プラグインがtrapした場合はその作業がエラーになるだけで、他の作業には
//! 影響しない。
//!
//! # 置き場所と、実行中の追加・削除
//!
//! 配布物に同梱したもの(`plugins/`)と、Web UIから導入したもの(データフォルダの
//! [`INSTALLED_DIR_NAME`])の2か所から読み込む。分けているのは、`plugins/`が本体の更新で
//! 丸ごと入れ替わり、環境によっては書き込めないため。同じ名前のプラグインが両方にあれば、
//! 導入したものを使う(読み込めなければ同梱のものに戻る)。
//!
//! 導入・削除は再起動無しで反映する。読み込んだ一式([`Loaded`])を丸ごと差し替えるだけで、
//! 実行中の作業は手元の`Arc`が指す古いプラグインのまま完走する。

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::SystemTime;

use extism::convert::Json;
use extism::{CompiledPlugin, Manifest, PTR, Plugin, PluginBuilder, UserData, Wasm};
use scraper_plugin_protocol::{
    Downloader, ImageRef, Op, Outcome, PROTOCOL_VERSION, Page, PageInput, PagedList, ParsePageInput, PluginInfo,
    RunInput, RunResult, ScraperError, WorkMetadata, WorkSummary, domain_matches, domain_pattern_specificity,
};
use serde::{Deserialize, Serialize};

use crate::concurrency::{DomainLimits, DomainRule};
use crate::http::{Fetcher, HttpOptions};
use crate::model::{PageData, PageImage, ScrapedWork};
use crate::reporter::ProgressReporter;

/// プラグイン1つあたりのwasm線形メモリの上限(暴走したプラグインでホストが
/// メモリを使い切らないようにする)。PDF等の大きな本文を渡す余裕を見て大きめ
/// (`1 << 30`バイトに相当。Extismのメモリ上限は64KiBページ単位で指定する)。
const MAX_PLUGIN_MEMORY_PAGES: u32 = 1 << 14;

/// ロード済みのwasmプラグイン1つ(コンパイル済みテンプレート)。
struct WasmPlugin {
    info: PluginInfo,
    path: PathBuf,
    /// 読み込んだファイルの更新時刻とサイズ。変わっていなければ、読み込み直しのときに
    /// (重い)コンパイルをせずに使い回す。
    stamp: Option<(SystemTime, u64)>,
    /// Web UIから導入したものなら、その導入元の記録。同梱のものは`None`。
    installed: Option<InstallRecord>,
    compiled: CompiledPlugin,
}

/// Web UIから導入したプラグインを置く、データフォルダ直下のフォルダの名前。配布物の
/// `plugins/`と別の名前にしているのは、Windowsの既定ではデータフォルダが実行ファイルの
/// フォルダと同じになるため。
pub const INSTALLED_DIR_NAME: &str = "installed-plugins";

/// 導入したプラグインの記録(`.wasm`の隣の同名の`.json`)。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct InstallRecord {
    /// 導入元のGitHubリポジトリ(`owner/name`)。ファイルから追加したものは`None`。
    pub repo: Option<String>,
    /// 導入した版(リリースのタグ)。ファイルから追加したものは`None`。
    pub version: Option<String>,
    /// 導入元のリリースに添付されていたファイル名。1つのリポジトリに複数のプラグインが
    /// あるとき、更新で同じものを選ぶために使う。ファイルから追加したものと、この項目が
    /// できる前に導入したものは`None`。
    #[serde(default)]
    pub asset: Option<String>,
}

/// ロードに失敗したプラグイン。
#[derive(Debug, Clone)]
pub struct PluginLoadError {
    pub path: PathBuf,
    pub message: String,
    /// Web UIから導入したものなら、その名前と記録(画面から更新・削除できるように)。
    pub installed: Option<(String, InstallRecord)>,
}

/// プラグインを導入できなかった理由。
#[derive(Debug)]
pub enum InstallError {
    /// 同じ名前のプラグインが、別の導入元から入っている(置き換えるには確認が要る)。
    Conflict(String),
    /// プラグインとして読み込めない・名前が使えないなど、渡されたファイルの問題。
    Invalid(String),
    /// 保存できないなど、サーバー側の問題。
    Io(String),
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Conflict(message) | Self::Invalid(message) | Self::Io(message)) = self;
        f.write_str(message)
    }
}

/// 読み込んだプラグインの一式。
#[derive(Default)]
struct Loaded {
    plugins: Vec<Arc<WasmPlugin>>,
    /// 導入したものと名前が同じなので使っていない、同梱のプラグイン。導入したものを削除したら
    /// 戻せるよう、コンパイル済みのまま持っておく。
    shadowed: Vec<Arc<WasmPlugin>>,
    errors: Vec<PluginLoadError>,
}

/// 担当するプラグインが無いURLのエラー文。
pub fn no_plugin_message(url: &str) -> String {
    format!("このURLに対応するプラグインがありません(管理画面の「プラグイン」から導入できます): {url}")
}

fn file_stamp(path: &Path) -> Option<(SystemTime, u64)> {
    let meta = fs::metadata(path).ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

/// 導入したプラグインのファイル名に使える名前か(名前はプラグイン自身が決めるので、
/// パスの区切り等を含むものを受け付けない)。
fn is_valid_plugin_name(name: &str) -> bool {
    (1..=64).contains(&name.len()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// 導入したプラグイン`name`のファイル(Windowsの予約名と重ならないよう接頭辞を付ける)。
fn installed_path(dir: &Path, name: &str) -> PathBuf {
    dir.join(format!("plugin-{name}.wasm"))
}

fn read_record(wasm: &Path) -> InstallRecord {
    fs::read(wasm.with_extension("json"))
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default()
}

fn remove_if_exists(path: &Path) -> std::io::Result<bool> {
    match fs::remove_file(path) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

/// 1回の作業の間だけ有効な、ホスト関数`fetch`が使う文脈。作業(`Plugin`インスタンス)
/// ごとに[`extism::Plugin::call_with_host_context`]で差し込むため、コンパイル時に
/// 全インスタンスで共有される`UserData`は使わない(複数ワーカースレッドが同じ
/// プラグインを並行実行しても文脈が混線しないようにするため)。
struct CallCtx {
    op: Op,
    fetcher: Arc<Fetcher>,
    /// 呼び出し元から借りている進捗コールバック。`'static`な文脈としてしか渡せない
    /// ため寿命を消して保持している(安全性は[`WasmPlugin::execute`]参照)。
    progress: &'static dyn ProgressReporter,
}

/// ホスト関数`fetch`: プラグインが渡したURLを取得し、応答をゲストのメモリへ書いて返す。
/// `extism::host_fn!`マクロはマクロ衛生の都合で`plugin`(`CurrentPlugin`)を呼び出し側の
/// コードから参照できない([`CurrentPlugin::host_context`]が必要なため使えない)ので、
/// マクロが生成するのと同じ形を手で書く。
fn host_fetch(
    plugin: &mut extism::CurrentPlugin,
    inputs: &[extism::Val],
    outputs: &mut [extism::Val],
    _user_data: UserData<()>,
) -> Result<(), extism::Error> {
    let url: String = plugin.memory_get_val(&inputs[0])?;
    let ctx: &mut CallCtx = plugin.host_context::<CallCtx>()?;
    let response = encode_fetch_result(fetch_for_plugin(ctx, &url));
    let handle = plugin.memory_new(response)?;
    if !outputs.is_empty() {
        outputs[0] = plugin.memory_to_val(handle);
    }
    Ok(())
}

/// ホスト関数`fetch`の応答フレーミング: `[本文][結果種別(0=成功,1=失敗)]`。
fn encode_fetch_result(result: Result<Vec<u8>, ScraperError>) -> Vec<u8> {
    match result {
        Ok(mut body) => {
            body.push(0);
            body
        }
        Err(e) => {
            let mut body = serde_json::to_vec(&e).unwrap_or_default();
            body.push(1);
            body
        }
    }
}

/// プラグインからの取得依頼を実行する(中断の確認・進捗の報告を含む)。
fn fetch_for_plugin(ctx: &mut CallCtx, url: &str) -> Result<Vec<u8>, ScraperError> {
    if ctx.progress.should_cancel() {
        return Err(ScraperError::Cancelled);
    }
    ctx.progress.set_message(&format!("取得中: {url}"));
    let bytes = ctx.fetcher.get_bytes(url, &|| ctx.progress.should_cancel())?;
    if ctx.op == Op::Scrape {
        ctx.progress.report_bytes(bytes.len() as u64);
    }
    Ok(bytes)
}

impl WasmPlugin {
    fn load(path: &Path) -> anyhow::Result<Self> {
        let stamp = file_stamp(path);
        let manifest = Manifest::new([Wasm::file(path)]).with_memory_max(MAX_PLUGIN_MEMORY_PAGES);
        // WASIはPython(extism-py)/Go(TinyGoのwasip1)製のプラグインが実行時のランタイム初期化に
        // 要求するため有効にしておく。許可するファイル/ネットワーク/環境変数は何も渡さないので、
        // プラグインが使えるのは時計・乱数・標準入出力だけ(Rust製の`wasm32-unknown-unknown`の
        // プラグインはWASIをインポートしないため影響を受けない)。
        let compiled = PluginBuilder::new(manifest)
            .with_wasi(true)
            .with_function("fetch", [PTR], [PTR], UserData::new(()), host_fetch)
            .compile()
            .map_err(|e| anyhow::anyhow!("プラグインをコンパイルできません: {e}"))?;

        // 古いプロトコルのプラグインはこのエクスポートを持たない(名前が違う)ので、
        // 「エクスポートが無い」ではなく、再ビルドを促す案内にする。
        let rebuild_hint = || {
            anyhow::anyhow!(
                "プラグインがプロトコルのバージョンを返せません(古いプロトコルのプラグインの可能性があります)。プラグインを再ビルドしてください"
            )
        };
        let mut probe = Plugin::new_from_compiled(&compiled).map_err(|_| rebuild_hint())?;
        let version: i32 = probe.call("protocol_version", ()).map_err(|_| rebuild_hint())?;
        anyhow::ensure!(
            version == PROTOCOL_VERSION,
            "プラグインのプロトコルのバージョン({version})がホスト({PROTOCOL_VERSION})と一致しません。プラグインを再ビルドしてください"
        );
        let Json(info): Json<PluginInfo> = probe.call("info", ())?;
        anyhow::ensure!(
            !info.domains.is_empty(),
            "プラグインが対応ドメインを1つも宣言していません"
        );

        Ok(Self {
            info,
            path: path.to_path_buf(),
            stamp,
            installed: None,
            compiled,
        })
    }

    fn instance(&self) -> anyhow::Result<Plugin> {
        Plugin::new_from_compiled(&self.compiled)
    }

    fn trapped(&self, e: extism::Error) -> ScraperError {
        ScraperError::NotSupported(format!("プラグイン '{}' の実行に失敗しました: {e}", self.info.name))
    }

    /// 新しいインスタンスで作業を1回実行する。wasmのtrap等(プラグイン側のバグ)は
    /// `ScraperError`へ変換する。`Op::List`で[`Outcome::Paged`]が返った場合は、
    /// ここでホストが巡回して[`Outcome::Items`]にして返す。
    fn execute(
        &self,
        op: Op,
        url: &str,
        fetcher: &Arc<Fetcher>,
        progress: &dyn ProgressReporter,
        listing_prefetch: usize,
    ) -> Result<Outcome, ScraperError> {
        if progress.should_cancel() {
            return Err(ScraperError::Cancelled);
        }
        // SAFETY: `progress`を参照するのは、この関数のローカル変数`plugin`(のインスタンス)
        // だけで、`plugin`はこの関数を抜ける前に破棄される(`CallCtx`は外へ渡さない)。
        // よって参照は`progress`の寿命を超えて使われない。
        let erased: &'static dyn ProgressReporter = unsafe { std::mem::transmute(progress) };
        let ctx = CallCtx {
            op,
            fetcher: Arc::clone(fetcher),
            progress: erased,
        };
        let mut plugin = self.instance().map_err(|e| self.trapped(e))?;
        let input = RunInput {
            op,
            url: url.to_string(),
        };
        let Json(outcome): Json<RunResult> = plugin
            .call_with_host_context("run", Json(input), ctx)
            .map_err(|e| self.trapped(e))?;
        let outcome = outcome?;

        let Outcome::Paged(list) = outcome else {
            return Ok(outcome);
        };
        // 一覧のページは、そのサイトへ互いを待たせずに送れる数(プロキシの数)まで、
        // 設定の上限の範囲で先読みする。
        let ahead = reqwest::Url::parse(url)
            .ok()
            .and_then(|u| u.host_str().map(|host| fetcher.parallelism(host)))
            .unwrap_or(1)
            .min(listing_prefetch);
        let mut source = PluginPages {
            owner: self,
            plugin: &mut plugin,
            url,
        };
        let items = walk_pages(url, &list, progress, ahead, &mut source, &|page_url, cancel| {
            fetcher.get_bytes(page_url, cancel)
        })?;
        Ok(Outcome::Items { items })
    }

    /// ダウンロード履歴の照合用にURLを正規化する(`canonicalize_url`エクスポート)。
    fn canonicalize(&self, url: &str) -> Result<String, ScraperError> {
        self.with_pure_plugin(|plugin| {
            let Json(result): Json<Result<String, ScraperError>> =
                plugin.call("canonicalize_url", Json(url.to_string()))?;
            Ok(result)
        })
    }

    /// 新しいインスタンスを作り、プラグインの純粋関数を単体で呼ぶ(検証用)。
    fn with_pure_plugin<T>(
        &self,
        f: impl FnOnce(&mut Plugin) -> Result<Result<T, ScraperError>, extism::Error>,
    ) -> Result<T, ScraperError> {
        let mut plugin = self.instance().map_err(|e| self.trapped(e))?;
        f(&mut plugin).map_err(|e| self.trapped(e))?
    }

    /// このプラグインが`host`を担当できる場合、マッチしたパターンのうち最も具体的な
    /// ものの具体性を返す(担当できなければ`None`)。
    fn specificity_for_host(&self, host: &str) -> Option<usize> {
        self.info
            .domains
            .iter()
            .filter(|pattern| domain_matches(pattern, host))
            .map(|pattern| domain_pattern_specificity(pattern))
            .max()
    }
}

/// 一覧のページを先読みする数の上限の既定値([`PluginManager::set_listing_prefetch`])。
/// 差分のみの巡回で既知の作品に達して打ち切ると、先読みした分は無駄な取得になるため、
/// プロキシが多くても抑える。
pub const DEFAULT_LISTING_PREFETCH: usize = 8;
/// 一覧の先読み数の上限として設定できる最大値。
pub const MAX_LISTING_PREFETCH: usize = 64;

/// 一覧の各ページのURLの決定と本文の解析([`walk_pages`]用)。どちらもプラグインの
/// インスタンスを使うため、巡回するスレッドだけが順に呼ぶ(本文の取得は並行に行う)。
trait PageSource {
    fn page_url(&mut self, page: u32) -> Result<String, ScraperError>;
    fn parse(&mut self, page: u32, body: Vec<u8>) -> Result<Page, ScraperError>;
}

/// プラグインの`page_url`/`parse_page`エクスポートによる[`PageSource`]。
struct PluginPages<'a> {
    owner: &'a WasmPlugin,
    plugin: &'a mut Plugin,
    url: &'a str,
}

impl PageSource for PluginPages<'_> {
    fn page_url(&mut self, page: u32) -> Result<String, ScraperError> {
        let input = PageInput {
            url: self.url.to_string(),
            page,
        };
        let Json(page_url): Json<Result<String, ScraperError>> = self
            .plugin
            .call("page_url", Json(input))
            .map_err(|e| self.owner.trapped(e))?;
        page_url
    }

    fn parse(&mut self, page: u32, body: Vec<u8>) -> Result<Page, ScraperError> {
        let input = ParsePageInput {
            url: self.url.to_string(),
            page,
            body,
        };
        let Json(page): Json<Result<Page, ScraperError>> = self
            .plugin
            .call("parse_page", Json(input))
            .map_err(|e| self.owner.trapped(e))?;
        page
    }
}

/// ロード済みプラグインへの参照。持っている間に導入・削除があっても、そのまま使える。
#[derive(Clone)]
pub struct PluginRef {
    plugin: Arc<WasmPlugin>,
}

impl PluginRef {
    pub fn name(&self) -> &str {
        &self.plugin.info.name
    }

    pub fn path(&self) -> &Path {
        &self.plugin.path
    }

    /// Web UIから導入したものなら、その記録。同梱のものは`None`。
    pub fn installed(&self) -> Option<&InstallRecord> {
        self.plugin.installed.as_ref()
    }

    /// このプラグインが対応するドメインパターンの一覧。
    pub fn domains(&self) -> &[String] {
        &self.plugin.info.domains
    }

    /// 画面に出すサイトの名前(`PluginInfo::display_name`)。
    pub fn display_name(&self) -> Option<&str> {
        self.plugin.info.display_name.as_deref()
    }

    /// クリエイターのページのパスのパターン(`PluginInfo::creator_page`)。
    pub fn creator_page(&self) -> Option<&str> {
        self.plugin.info.creator_page.as_deref()
    }

    /// クリエイターのアイコン画像のURLのテンプレート(`PluginInfo::creator_icon`)。
    pub fn creator_icon(&self) -> Option<&str> {
        self.plugin.info.creator_icon.as_deref()
    }

    /// 一覧を巡回するプラグインの`page_url`(ページ番号→URL)を単体で呼ぶ
    /// (主に検証用。実際の巡回は[`PluginManager::list_items`]が行う)。
    pub fn page_url(&self, url: &str, page: u32) -> Result<String, ScraperError> {
        let input = PageInput {
            url: url.to_string(),
            page,
        };
        self.plugin.with_pure_plugin(|plugin| {
            let Json(result): Json<Result<String, ScraperError>> = plugin.call("page_url", Json(input))?;
            Ok(result)
        })
    }

    /// 一覧を巡回するプラグインの`parse_page`(本文→作品一覧)を単体で呼ぶ
    /// (主に検証用)。
    pub fn parse_page(&self, url: &str, page: u32, body: &[u8]) -> Result<Page, ScraperError> {
        let input = ParsePageInput {
            url: url.to_string(),
            page,
            body: body.to_vec(),
        };
        self.plugin.with_pure_plugin(|plugin| {
            let Json(result): Json<Result<Page, ScraperError>> = plugin.call("parse_page", Json(input))?;
            Ok(result)
        })
    }
}

/// [`PluginManager::scrape_or_pending`]の結果。
pub enum Scraped {
    Work(ScrapedWork),
    /// 作品の本体はまだ取得元に無い([`Outcome::Pending`])が、メタデータは読めた。
    Pending {
        metadata: WorkMetadata,
        item: String,
        reason: String,
    },
}

pub struct PluginManager {
    /// 読み込んだプラグイン。導入・削除のたびに丸ごと差し替える(モジュールドキュメント参照)。
    loaded: RwLock<Arc<Loaded>>,
    /// `loaded`を差し替えた回数([`Self::generation`])。
    generation: AtomicU64,
    /// 配布物に同梱したプラグインのフォルダ。
    bundled_dir: Option<PathBuf>,
    /// Web UIから導入したプラグインのフォルダ。`None`なら導入できない(CLI)。
    installed_dir: Option<PathBuf>,
    /// 導入・削除を1つずつ行うためのロック。
    change: Mutex<()>,
    fetcher: Arc<Fetcher>,
    /// 外部ツール(yt-dlp・ffmpeg)を自動導入するフォルダ([`crate::tools`]参照)。
    /// 未設定なら、環境変数で場所を指定したものだけを使う(CLI)。
    tools_dir: RwLock<Option<PathBuf>>,
    /// yt-dlpで取得する動画の画質の上限(縦のピクセル数)。`None`なら最高画質。
    yt_dlp_max_height: RwLock<Option<u32>>,
    /// 保存先フォルダのテンプレートの既定値([`crate::folder_template`]参照)。
    default_folder_template: RwLock<String>,
    /// プラグイン名→保存先フォルダのテンプレート。無いプラグインは既定値を使う。
    folder_templates: RwLock<HashMap<String, String>>,
    /// ホストごとの、作品の中のコンテンツを並行して取得している補助スレッドの数
    /// ([`Self::download_images`])。全ワーカー・全タスクで合計して数える。
    content_helpers: Mutex<HashMap<String, usize>>,
    /// 一覧のページを先読みする数の上限([`Self::set_listing_prefetch`])。
    listing_prefetch: AtomicUsize,
}

impl PluginManager {
    /// プラグインを1つも持たない状態で作る。
    pub fn empty(limits: DomainLimits, http: HttpOptions) -> anyhow::Result<Self> {
        Self::with_dirs(None, None, limits, http)
    }

    /// 指定ディレクトリ内の`.wasm`をすべて読み込み、各プラグインから対応ドメインの
    /// 一覧を取得しておく(CLI用)。フォルダが無ければエラー。HTTPリクエストは
    /// `limits`(ドメイン別の同時実行数制限)を適用したうえでホストが行う。
    pub fn load_dir(dir: &Path, limits: DomainLimits, http: HttpOptions) -> anyhow::Result<Self> {
        if !dir.is_dir() {
            anyhow::bail!("プラグインディレクトリが見つかりません: {}", dir.display());
        }
        Self::with_dirs(Some(dir.to_path_buf()), None, limits, http)
    }

    /// 同梱のプラグイン(`bundled_dir`)と、導入したプラグイン(`installed_dir`)を読み込む
    /// (Web版用)。どちらのフォルダも無くてよい: プラグインが1つも無くても、収集以外の
    /// 機能は使え、プラグインは後から[`Self::install`]で追加できる。
    pub fn load(
        bundled_dir: PathBuf,
        installed_dir: PathBuf,
        limits: DomainLimits,
        http: HttpOptions,
    ) -> anyhow::Result<Self> {
        Self::with_dirs(Some(bundled_dir), Some(installed_dir), limits, http)
    }

    fn with_dirs(
        bundled_dir: Option<PathBuf>,
        installed_dir: Option<PathBuf>,
        limits: DomainLimits,
        http: HttpOptions,
    ) -> anyhow::Result<Self> {
        let manager = Self {
            loaded: RwLock::default(),
            generation: AtomicU64::new(0),
            bundled_dir,
            installed_dir,
            change: Mutex::new(()),
            fetcher: Fetcher::with_options(limits, http)?,
            tools_dir: RwLock::new(None),
            yt_dlp_max_height: RwLock::new(None),
            default_folder_template: RwLock::new(crate::folder_template::DEFAULT.to_string()),
            folder_templates: RwLock::new(HashMap::new()),
            content_helpers: Mutex::default(),
            listing_prefetch: AtomicUsize::new(DEFAULT_LISTING_PREFETCH),
        };
        manager.rescan(None);
        Ok(manager)
    }

    fn snapshot(&self) -> Arc<Loaded> {
        Arc::clone(&self.loaded.read().expect("loadedのRwLockが破損しています"))
    }

    /// フォルダを読み直し、読み込んだ一式を差し替える。変わっていないファイルは、読み込み済みの
    /// ものと`fresh`(導入のために読み込んだばかりのもの)を使い回す。
    fn rescan(&self, fresh: Option<Arc<WasmPlugin>>) {
        let current = self.snapshot();
        let reusable: Vec<&Arc<WasmPlugin>> = fresh.iter().chain(&current.plugins).chain(&current.shadowed).collect();
        let load = |path: &Path, installed: bool| -> anyhow::Result<Arc<WasmPlugin>> {
            let record = installed.then(|| read_record(path));
            let stamp = file_stamp(path);
            if let Some(plugin) = reusable
                .iter()
                .find(|p| p.path == path && p.stamp.is_some() && p.stamp == stamp && p.installed == record)
            {
                return Ok(Arc::clone(plugin));
            }
            let mut plugin = WasmPlugin::load(path)?;
            plugin.installed = record;
            Ok(Arc::new(plugin))
        };

        let mut next = Loaded::default();
        for path in Self::plugin_files(self.installed_dir.as_deref(), &mut next.errors) {
            match load(&path, true) {
                Ok(plugin) => next.plugins.push(plugin),
                Err(err) => {
                    let name = path.file_stem().and_then(OsStr::to_str).unwrap_or_default();
                    let name = name.strip_prefix("plugin-").unwrap_or(name).to_string();
                    let installed = Some((name, read_record(&path)));
                    next.errors.push(PluginLoadError {
                        message: err.to_string(),
                        installed,
                        path,
                    });
                }
            }
        }
        let installed_names: HashSet<String> = next.plugins.iter().map(|p| p.info.name.clone()).collect();
        for path in Self::plugin_files(self.bundled_dir.as_deref(), &mut next.errors) {
            match load(&path, false) {
                Ok(plugin) if installed_names.contains(&plugin.info.name) => next.shadowed.push(plugin),
                Ok(plugin) => next.plugins.push(plugin),
                Err(err) => next.errors.push(PluginLoadError {
                    message: err.to_string(),
                    installed: None,
                    path,
                }),
            }
        }
        let mut loaded = self.loaded.write().expect("loadedのRwLockが破損しています");
        *loaded = Arc::new(next);
        // 差し替えた後に進める(進んだ世代を読んだ側が、古いプラグインを使わないように)。
        self.generation.fetch_add(1, Ordering::Release);
    }

    /// プラグインの一式の世代。導入・削除などで差し替わるたびに進むので、プラグインの
    /// 結果(正規化したURL等)を作り直す必要があるかの判断に使える。
    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    /// フォルダ内の`.wasm`。フォルダが無ければ空、読めなければ`errors`に記録して空を返す。
    /// 読み込み順(ファイルシステム依存)で結果が変わらないよう、パス順に揃える。
    fn plugin_files(dir: Option<&Path>, errors: &mut Vec<PluginLoadError>) -> Vec<PathBuf> {
        let Some(dir) = dir else { return Vec::new() };
        let entries = match fs::read_dir(dir) {
            Ok(entries) => entries,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Vec::new(),
            Err(e) => {
                errors.push(PluginLoadError {
                    path: dir.to_path_buf(),
                    message: format!("プラグインのフォルダを読めません: {e}"),
                    installed: None,
                });
                return Vec::new();
            }
        };
        let mut paths: Vec<PathBuf> = entries
            .filter_map(|entry| entry.ok().map(|e| e.path()))
            .filter(|path| Self::looks_like_plugin(path))
            .collect();
        paths.sort();
        paths
    }

    /// プラグイン(`.wasm`の内容)を導入し、すぐに使えるようにする。同じ名前のものが同じ
    /// 導入元から入っていれば置き換え(更新)、別の導入元のものなら`replace`が無い限り
    /// [`InstallError::Conflict`]にする(別人が作った同名のプラグインに、気付かないうちに
    /// 入れ替わらないように)。読み込めることを確かめてから置くので、失敗しても今の
    /// プラグインはそのまま残る。コンパイルを伴うため、ブロッキング用スレッドから呼ぶこと。
    pub fn install(&self, wasm: &[u8], record: InstallRecord, replace: bool) -> Result<PluginRef, InstallError> {
        let io = |e: std::io::Error| InstallError::Io(format!("プラグインを保存できません: {e}"));
        let dir = self
            .installed_dir
            .as_deref()
            .ok_or_else(|| InstallError::Io("この環境ではプラグインを導入できません".into()))?;
        let _change = self.change.lock().unwrap_or_else(|e| e.into_inner());
        fs::create_dir_all(dir).map_err(io)?;
        // 一時ファイルは拡張子が無いので、途中で終了しても次の起動で読み込まれない。
        let staged = tempfile::NamedTempFile::new_in(dir).map_err(io)?.into_temp_path();
        fs::write(&staged, wasm).map_err(io)?;
        let mut plugin = WasmPlugin::load(&staged).map_err(|e| InstallError::Invalid(e.to_string()))?;
        let name = plugin.info.name.clone();
        if !is_valid_plugin_name(&name) {
            return Err(InstallError::Invalid(format!(
                "プラグインの名前に使えない文字が含まれています(英数字・ハイフン・アンダースコアで64文字まで): {name}"
            )));
        }
        if !replace && let Some(message) = self.conflict(&name, &record) {
            return Err(InstallError::Conflict(message));
        }

        // 手で置いたファイル(名前の付け方が違う)が同じ名前のプラグインなら、二重に
        // 読み込まれないよう置き換える。
        let dest = installed_path(dir, &name);
        let old_paths: Vec<PathBuf> = self
            .snapshot()
            .plugins
            .iter()
            .filter(|p| p.installed.is_some() && p.info.name == name && p.path != dest)
            .map(|p| p.path.clone())
            .collect();
        let json = serde_json::to_vec_pretty(&record).map_err(|e| InstallError::Io(e.to_string()))?;
        staged.persist(&dest).map_err(|e| io(e.error))?;
        fs::write(dest.with_extension("json"), json).map_err(io)?;
        for path in old_paths {
            remove_if_exists(&path).map_err(io)?;
            remove_if_exists(&path.with_extension("json")).map_err(io)?;
        }

        plugin.stamp = file_stamp(&dest);
        plugin.path = dest;
        plugin.installed = Some(record);
        let plugin = Arc::new(plugin);
        self.rescan(Some(Arc::clone(&plugin)));
        Ok(PluginRef { plugin })
    }

    /// `record`の導入元から`name`を入れると、別の導入元のプラグインを置き換えることになるなら、
    /// その説明。
    fn conflict(&self, name: &str, record: &InstallRecord) -> Option<String> {
        let loaded = self.snapshot();
        let failed = loaded
            .errors
            .iter()
            .find_map(|e| e.installed.as_ref().filter(|(n, _)| n == name).map(|(_, r)| Some(r)));
        let current = loaded
            .plugins
            .iter()
            .find(|p| p.info.name == name)
            .map(|p| p.installed.as_ref())
            .or(failed)?;
        let (same, origin) = match current {
            Some(InstallRecord { repo: Some(repo), .. }) => (
                record.repo.as_ref().is_some_and(|r| r.eq_ignore_ascii_case(repo)),
                format!("{repo}から導入済み"),
            ),
            Some(InstallRecord { repo: None, .. }) => (record.repo.is_none(), "ファイルから追加済み".to_string()),
            None => (false, "本体に同梱されています".to_string()),
        };
        (!same).then(|| format!("同じ名前のプラグイン「{name}」があります({origin})"))
    }

    /// 導入したプラグイン`name`を削除する。導入されていなければ`false`(同梱のものは
    /// 削除できない)。同じ名前の同梱のプラグインがあれば、それに戻る。
    pub fn uninstall(&self, name: &str) -> anyhow::Result<bool> {
        let Some(dir) = self.installed_dir.as_deref().filter(|_| is_valid_plugin_name(name)) else {
            return Ok(false);
        };
        let _change = self.change.lock().unwrap_or_else(|e| e.into_inner());
        let loaded = self.snapshot();
        let mut paths: Vec<PathBuf> = loaded
            .plugins
            .iter()
            .filter(|p| p.installed.is_some() && p.info.name == name)
            .map(|p| p.path.clone())
            .collect();
        // 読み込めなかったもの(プロトコルの版が古いなど)も削除できるようにする。
        paths.extend(
            loaded
                .errors
                .iter()
                .filter(|e| e.installed.as_ref().is_some_and(|(n, _)| n == name))
                .map(|e| e.path.clone()),
        );
        paths.push(installed_path(dir, name));
        let mut removed = false;
        for path in paths {
            removed |= remove_if_exists(&path)?;
            remove_if_exists(&path.with_extension("json"))?;
        }
        if removed {
            self.rescan(None);
        }
        Ok(removed)
    }

    fn looks_like_plugin(path: &Path) -> bool {
        path.extension()
            .and_then(OsStr::to_str)
            .is_some_and(|ext| ext.eq_ignore_ascii_case("wasm"))
    }

    /// ロードに失敗したプラグインの一覧。空なら全て正常にロードできている。
    /// 一部のプラグインが読めなくても残りで動作を続けるので、呼び出し側(CLIは標準エラー、
    /// Web版はログと管理画面)がこれを見てユーザーへ伝える。
    pub fn load_errors(&self) -> Vec<PluginLoadError> {
        self.snapshot().errors.clone()
    }

    /// 与えられたURLのホストに対応するプラグインのうち、最も具体的なドメインパターンで
    /// マッチするものを返す(`*`のフォールバックは、専用のプラグインが無い場合のみ)。
    /// ロード順には左右されない(同じ具体性なら、導入したもの→同梱のものの順で、それぞれ
    /// パス順で先のもの)。
    pub fn find_for_url(&self, url: &str) -> Option<PluginRef> {
        self.find_plugin(url).map(|plugin| PluginRef { plugin })
    }

    /// 取得元`host`の、画面に出す名前。担当するプラグインが宣言していればその名前、
    /// 無ければ(プラグインが導入されていない場合を含む)ホスト名。
    pub fn site_label(&self, host: &str) -> String {
        self.find_plugin_for_host(host)
            .and_then(|plugin| plugin.info.display_name.clone())
            .unwrap_or_else(|| host.to_string())
    }

    fn find_plugin(&self, url: &str) -> Option<Arc<WasmPlugin>> {
        self.find_plugin_for_host(url::Url::parse(url).ok()?.host_str()?)
    }

    fn find_plugin_for_host(&self, host: &str) -> Option<Arc<WasmPlugin>> {
        let loaded = self.snapshot();
        let mut best: Option<(usize, &Arc<WasmPlugin>)> = None;
        for plugin in &loaded.plugins {
            if let Some(specificity) = plugin.specificity_for_host(host)
                && best.is_none_or(|(current, _)| specificity > current)
            {
                best = Some((specificity, plugin));
            }
        }
        best.map(|(_, plugin)| Arc::clone(plugin))
    }

    /// 同時リクエスト間隔(ミリ秒)を反映する。設定画面での変更をワーカースレッド
    /// 再起動無しで反映するため、コマンドを処理する直前などに毎回呼んでよい(軽い)。
    pub fn set_min_interval_ms(&self, ms: u64) {
        self.fetcher.set_min_interval_ms(ms);
    }

    /// 明示的に指定されたプロキシ(`http://host:port`。認証情報は伏せてある)の、ログ用の
    /// 要約(複数なら先頭と残りの件数)。
    pub fn proxy(&self) -> Option<String> {
        self.fetcher.proxy()
    }

    /// 明示的に指定されたプロキシ(`http://host:port`。認証情報は伏せてある)の一覧。画面表示に使う。
    pub fn proxies(&self) -> Vec<String> {
        self.fetcher.proxies()
    }

    /// プロキシごと(と直接の通信)の使用状況。稼働状況画面に使う。
    pub fn proxy_usage(&self) -> Vec<crate::http::ProxyUsage> {
        self.fetcher.proxy_usage()
    }

    /// HTTP設定(プロキシ)を差し替える。次のリクエストから、全ワーカーに反映される。
    /// 不正な設定ならエラーを返し、今の設定のまま変えない。
    pub fn set_http_options(&self, options: &HttpOptions) -> anyhow::Result<()> {
        self.fetcher.set_http_options(options)
    }

    /// プラグインを介さず、共有`Fetcher`(スロットリング・リトライ込み)で
    /// 外部ツール(yt-dlp・ffmpeg)を自動導入するフォルダを設定する。
    pub fn set_tools_dir(&self, dir: PathBuf) {
        *self.tools_dir.write().expect("tools_dirのRwLockが破損しています") = Some(dir);
    }

    /// 一覧のページを先読みする数の上限を変更する(`1`なら先読みしない)。
    /// `1`〜[`MAX_LISTING_PREFETCH`]に丸める。次に巡回する一覧から反映される。
    pub fn set_listing_prefetch(&self, limit: usize) {
        self.listing_prefetch
            .store(limit.clamp(1, MAX_LISTING_PREFETCH), Ordering::Relaxed);
    }

    /// 一覧のページを先読みする数の上限。
    pub fn listing_prefetch(&self) -> usize {
        self.listing_prefetch.load(Ordering::Relaxed)
    }

    /// yt-dlpで取得する動画の画質の上限を設定する(設定画面での変更を再起動無しで反映する)。
    pub fn set_yt_dlp_max_height(&self, max_height: Option<u32>) {
        *self
            .yt_dlp_max_height
            .write()
            .expect("yt_dlp_max_heightのRwLockが破損しています") = max_height;
    }

    /// ドメイン別の通信設定(リクエスト間隔・同時実行数)を差し替える(設定画面での
    /// 変更を再起動無しで反映する)。次のリクエストから、全ワーカーに反映される。
    pub fn set_domain_rules(&self, rules: &[DomainRule]) -> Result<(), String> {
        self.fetcher.set_domain_rules(rules)
    }

    /// 保存先フォルダのテンプレートの既定値を設定する(設定画面での変更を再起動無しで
    /// 反映する)。`None`なら組み込みの既定値([`crate::folder_template::DEFAULT`])に戻す。
    pub fn set_default_folder_template(&self, template: Option<String>) {
        *self
            .default_folder_template
            .write()
            .expect("default_folder_templateのRwLockが破損しています") =
            template.unwrap_or_else(|| crate::folder_template::DEFAULT.to_string());
    }

    /// プラグイン`name`の保存先フォルダのテンプレートを設定する(設定画面での
    /// 変更を再起動無しで反映する)。`None`・空文字なら既定値を使う。
    pub fn set_folder_template(&self, name: &str, template: Option<String>) {
        let mut templates = self
            .folder_templates
            .write()
            .expect("folder_templatesのRwLockが破損しています");
        match template.filter(|t| !t.trim().is_empty()) {
            Some(template) => templates.insert(name.to_string(), template),
            None => templates.remove(name),
        };
    }

    /// `url`の作品の保存先フォルダのテンプレート。担当するプラグインに設定されて
    /// いればそれを、無ければ既定値を返す。
    pub fn folder_template_for(&self, url: &str) -> String {
        self.find_plugin(url)
            .and_then(|plugin| {
                self.folder_templates
                    .read()
                    .expect("folder_templatesのRwLockが破損しています")
                    .get(&plugin.info.name)
                    .cloned()
            })
            .unwrap_or_else(|| {
                self.default_folder_template
                    .read()
                    .expect("default_folder_templateのRwLockが破損しています")
                    .clone()
            })
    }

    /// yt-dlpの実行方法。yt-dlpが見つからなければ、導入方法を案内するエラー。
    fn yt_dlp_options(&self) -> Result<crate::ytdlp::YtDlpOptions, ScraperError> {
        use crate::tools::{self, Tool};
        let tools_dir = self
            .tools_dir
            .read()
            .expect("tools_dirのRwLockが破損しています")
            .clone();
        // 導入先が未設定(CLI)なら、環境変数で指定したものだけを探す。
        let locate = |tool: Tool| match &tools_dir {
            Some(dir) => tools::locate(dir, tool),
            None => std::env::var_os(tool.env_var())
                .filter(|v| !v.is_empty())
                .map(|path| tools::ToolLocation {
                    path: PathBuf::from(path),
                    source: tools::ToolSource::Env,
                }),
        };
        let program = locate(Tool::YtDlp).ok_or_else(|| {
            ScraperError::NotSupported(format!(
                "この作品の取得にはyt-dlpが必要ですが、導入されていません。管理画面「外部ツール」から導入するか、環境変数{}で場所を指定してください",
                Tool::YtDlp.env_var()
            ))
        })?;
        Ok(crate::ytdlp::YtDlpOptions {
            program: program.path,
            // ffmpegと同じフォルダにffprobeもある前提で、フォルダを渡す。
            ffmpeg: locate(Tool::Ffmpeg).and_then(|loc| loc.path.parent().map(Path::to_path_buf)),
            format: crate::ytdlp::format_for_max_height(
                *self
                    .yt_dlp_max_height
                    .read()
                    .expect("yt_dlp_max_heightのRwLockが破損しています"),
            ),
            // 使うプロキシは、送信の直前に`Fetcher::reserve`で選んで設定する。
            proxy: None,
            // 管理画面から登録したcookies.txtがあれば渡す(ログインが必要な動画向け)。
            cookies: tools_dir
                .as_deref()
                .map(tools::cookies_path)
                .filter(|path| path.is_file()),
        })
    }

    /// 動画のページ`url`の動画を、yt-dlpで`temp_dir`へ取得する。yt-dlpの通信は
    /// [`Fetcher`]を通らないため、実行中はそのホストの同時実行数の枠を1つ確保する。
    fn download_with_yt_dlp(
        &self,
        url: &str,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
    ) -> Result<crate::ytdlp::Downloaded, ScraperError> {
        let mut options = self.yt_dlp_options()?;
        let cancel = || progress.should_cancel();
        // プロキシは、リクエスト間隔を見て選ばれたものを使わせる。
        let reservation = self.fetcher.reserve(url, &cancel)?;
        options.proxy = reservation.proxy();
        progress.set_message(&format!("yt-dlpで動画を取得中: {url}"));
        let fallback_dir = std::env::temp_dir();
        crate::ytdlp::download(&options, url, temp_dir.unwrap_or(&fallback_dir), &cancel, &|n, _| {
            self.fetcher.record_reserved_bytes(&reservation, n);
            progress.report_bytes(n)
        })
    }

    /// 全プラグインで共有しているHTTP取得の窓口。外部ツールの自動導入
    /// ([`crate::tools::install`])のように、プラグインを介さない取得でも
    /// 同じプロキシ設定・スロットルを効かせるために使う。
    pub fn fetcher(&self) -> &Arc<Fetcher> {
        &self.fetcher
    }

    /// 直接URLを取得する。タスク作成時のページタイトル自動取得など、
    /// 個々のプラグインのパース処理を必要としない用途向け。
    pub fn fetch_bytes(&self, url: &str, cancel: &dyn Fn() -> bool) -> Result<Vec<u8>, ScraperError> {
        self.fetcher.get_bytes(url, cancel)
    }

    /// ロード済みのプラグイン数(状態表示に使う)。
    pub fn len(&self) -> usize {
        self.snapshot().plugins.len()
    }

    pub fn is_empty(&self) -> bool {
        self.snapshot().plugins.is_empty()
    }

    /// ロードに成功したプラグインの一覧。
    pub fn loaded(&self) -> Vec<PluginRef> {
        self.snapshot()
            .plugins
            .iter()
            .map(|plugin| PluginRef {
                plugin: Arc::clone(plugin),
            })
            .collect()
    }

    /// 名前が`name`のプラグイン。
    pub fn find_by_name(&self, name: &str) -> Option<PluginRef> {
        self.loaded().into_iter().find(|p| p.name() == name)
    }

    fn plugin_for(&self, url: &str) -> Result<Arc<WasmPlugin>, ScraperError> {
        self.find_plugin(url)
            .ok_or_else(|| ScraperError::NotSupported(no_plugin_message(url)))
    }

    /// ダウンロード対象のURLを、ダウンロード履歴(`BatchDownloader`)と照合するための
    /// 正規形にする(`Site::canonicalize`、プラグインの`canonicalize_url`エクスポート)。
    /// 例えば検索結果からコピーしたクエリパラメータ(`?q=...`)を取り除き、
    /// 一覧が生成する正規URLと同一視できるようにする。これが無いと、同じ作品を指す
    /// URLでもクエリの有無だけで「未ダウンロード」と誤判定され、重複ダウンロード・
    /// 保存されてしまう(クエリ自体が識別子の場合は、それを
    /// 保ったまま付随クエリだけを落とすといった判断はプラグイン側が行う)。
    ///
    /// 対応するプラグインが無い/正規化に失敗した場合は、安全側(誤って別作品を
    /// 同一視しない)として元のURLをそのまま返す。
    pub fn canonicalize(&self, url: &str) -> String {
        let Some(plugin) = self.find_plugin(url) else {
            return url.to_string();
        };
        plugin.canonicalize(url).unwrap_or_else(|_| url.to_string())
    }

    /// URLを個々の作品の一覧に展開する(検索結果/タグ一覧/単体作品のいずれでも)。
    pub fn list_items(&self, url: &str, progress: &dyn ProgressReporter) -> Result<Vec<WorkSummary>, ScraperError> {
        let plugin = self.plugin_for(url)?;
        let result = plugin.execute(Op::List, url, &self.fetcher, progress, self.listing_prefetch())?;
        match result {
            Outcome::Items { mut items } => {
                for item in &mut items {
                    sanitize_published_at(&mut item.published_at);
                }
                Ok(items)
            }
            Outcome::YtDlp { .. } => self.list_with_yt_dlp(url, progress),
            _ => Err(ScraperError::NotSupported(format!(
                "プラグイン '{}' が一覧の取得に対して一覧以外の結果を返しました",
                plugin.info.name
            ))),
        }
    }

    /// 一覧の展開をyt-dlpに任せる([`Outcome::YtDlp`])。
    fn list_with_yt_dlp(&self, url: &str, progress: &dyn ProgressReporter) -> Result<Vec<WorkSummary>, ScraperError> {
        let mut options = self.yt_dlp_options()?;
        let cancel = || progress.should_cancel();
        // プロキシは、リクエスト間隔を見て選ばれたものを使わせる。
        let reservation = self.fetcher.reserve(url, &cancel)?;
        options.proxy = reservation.proxy();
        progress.set_message(&format!("yt-dlpで一覧を取得中: {url}"));
        // 差分のみの巡回が有効なら、既知の作品が続いた時点で打ち切る(ダウンロード
        // 履歴はプラグインの正規化後のURLで記録されているので、それで照合する)。
        let is_known = |item_url: &str| progress.is_known(&self.canonicalize(item_url));
        let items = crate::ytdlp::list(&options, url, &cancel, &is_known)?;
        if items.is_empty() {
            return Err(ScraperError::EmptyResult {
                what: format!("'{url}' の動画"),
            });
        }
        Ok(items
            .into_iter()
            .map(|item| {
                WorkSummary::new(item.url, item.title)
                    .thumbnail(item.thumbnail_url)
                    .author(item.author)
                    .published_at(item.published_at)
            })
            .collect())
    }

    /// 作品の取得をyt-dlpに任せる([`Outcome::YtDlp`])。メタデータ・サムネイル・
    /// 動画を1回の起動でまとめて取得し、「サムネイル画像 + 動画」の作品にする
    /// (サムネイルを先頭の静止画ページにすることで、一覧のサムネイルを作れる)。
    fn scrape_with_yt_dlp(
        &self,
        url: &str,
        kind: crate::model::WorkKind,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
    ) -> Result<ScrapedWork, ScraperError> {
        let mut options = self.yt_dlp_options()?;
        let cancel = || progress.should_cancel();
        // プロキシは、リクエスト間隔を見て選ばれたものを使わせる。
        let reservation = self.fetcher.reserve(url, &cancel)?;
        options.proxy = reservation.proxy();
        progress.set_message(&format!("yt-dlpで動画を取得中: {url}"));
        progress.set_total(1);
        let fallback_dir = std::env::temp_dir();
        let work = crate::ytdlp::download_work(&options, url, temp_dir.unwrap_or(&fallback_dir), &cancel, &|n, _| {
            self.fetcher.record_reserved_bytes(&reservation, n);
            progress.report_bytes(n)
        })?;
        progress.inc(1);

        let metadata = crate::ytdlp::work_metadata(&work.info, url, kind);
        let mut pages = Vec::with_capacity(2);
        if let Some((bytes, ext)) = work.thumbnail {
            pages.push(PageImage::in_memory(0, format!("thumbnail.{ext}"), bytes));
        }
        pages.push(PageImage {
            index: pages.len() as u32,
            file_name: format!("video.{}", work.video.ext),
            data: PageData::File(work.video.file),
        });
        Ok(ScrapedWork { metadata, pages })
    }

    /// 1作品分の画像とメタデータを集める。動画ページの一時ファイルはOSの
    /// 一時フォルダに作る([`Self::scrape_into`]参照)。
    pub fn scrape(&self, url: &str, progress: &dyn ProgressReporter) -> Result<ScrapedWork, ScraperError> {
        self.scrape_into(url, None, progress)
    }

    /// [`Self::scrape`]の、動画ページ(メモリに載せず一時ファイルへ書き出す)の
    /// 一時ファイルの置き場所を指定できる版。書き出し先と同じフォルダを渡すと、
    /// 作品フォルダへの書き出し([`crate::cbz::write_work_dir`])がコピーでは
    /// なく移動で済む。
    pub fn scrape_into(
        &self,
        url: &str,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
    ) -> Result<ScrapedWork, ScraperError> {
        match self.scrape_or_pending(url, temp_dir, progress)? {
            Scraped::Work(work) => Ok(work),
            Scraped::Pending { item, reason, .. } => Err(ScraperError::NotYetAvailable { item, reason }),
        }
    }

    /// [`Self::scrape_into`]の、作品の本体がまだ取得元に無い場合([`Outcome::Pending`])も
    /// メタデータを返す版。本文だけの作品を仮に保存するかどうかを呼び出し側で決める用。
    pub fn scrape_or_pending(
        &self,
        url: &str,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
    ) -> Result<Scraped, ScraperError> {
        let plugin = self.plugin_for(url)?;
        let result = plugin.execute(Op::Scrape, url, &self.fetcher, progress, self.listing_prefetch())?;
        match result {
            Outcome::Work {
                mut metadata,
                images,
                skip_failed_images,
                warnings,
            } => {
                sanitize_published_at(&mut metadata.published_at);
                for warning in &warnings {
                    progress.set_message(&format!("警告: {warning}"));
                }
                let pages = self.download_images(&images, skip_failed_images, temp_dir, progress)?;
                Ok(Scraped::Work(ScrapedWork { metadata, pages }))
            }
            Outcome::Pdf {
                mut metadata,
                url: pdf_url,
            } => {
                sanitize_published_at(&mut metadata.published_at);
                let pages = self.download_pdf_pages(&pdf_url, progress)?;
                Ok(Scraped::Work(ScrapedWork { metadata, pages }))
            }
            Outcome::Pending {
                mut metadata,
                item,
                reason,
            } => {
                sanitize_published_at(&mut metadata.published_at);
                Ok(Scraped::Pending { metadata, item, reason })
            }
            Outcome::YtDlp { kind } => self
                .scrape_with_yt_dlp(url, kind, temp_dir, progress)
                .map(Scraped::Work),
            _ => Err(ScraperError::NotSupported(format!(
                "プラグイン '{}' がスクレイプに対して作品以外の結果を返しました",
                plugin.info.name
            ))),
        }
    }

    /// PDFを取得し、各ページの画像を取り出す。
    fn download_pdf_pages(&self, url: &str, progress: &dyn ProgressReporter) -> Result<Vec<PageImage>, ScraperError> {
        if progress.should_cancel() {
            return Err(ScraperError::Cancelled);
        }
        progress.set_message("PDFをダウンロード中");
        let pdf = self.fetcher.get_bytes(url, &|| progress.should_cancel())?;
        progress.report_bytes(pdf.len() as u64);

        progress.set_message("ページ画像を抽出中");
        let pages = crate::pdf::extract_page_images(&pdf)?;
        if pages.is_empty() {
            return Err(ScraperError::EmptyResult {
                what: format!("PDF '{url}' のページ画像"),
            });
        }
        progress.set_total(pages.len() as u64);
        progress.inc(pages.len() as u64);
        Ok(pages)
    }

    /// 作品のコンテンツ(画像・動画・添付)を取得する。
    ///
    /// 呼び出したスレッドが先頭から順に取得しつつ、そのホストへ互いを待たせずに送れる数
    /// ([`Fetcher::parallelism`]。プロキシの数)まで、補助スレッドを足して並行に取得する。
    /// 補助スレッドの数は全作品で合計して数える([`Self::claim_content_helpers`])ので、
    /// 作品を並行にダウンロードしていても、同時に取得する数が掛け算で増えることは無い。
    /// 結果は元の並び順で返す(失敗してスキップした分は詰めて連番を振り直す)。
    fn download_images(
        &self,
        images: &[ImageRef],
        skip_failed: bool,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
    ) -> Result<Vec<PageImage>, ScraperError> {
        progress.set_message("画像をダウンロード中");
        progress.set_total(images.len() as u64);
        type Fetched = Result<(PageData, String), ScraperError>;
        let results: Vec<Mutex<Option<Fetched>>> = images.iter().map(|_| Mutex::new(None)).collect();
        let next = AtomicUsize::new(0);
        // スキップできない失敗が起きたら立て、残りの取得をやめる。
        let failed = AtomicBool::new(false);
        let stop = || failed.load(Ordering::Relaxed) || progress.should_cancel();
        let run = || {
            while !stop() {
                let index = next.fetch_add(1, Ordering::Relaxed);
                let Some(image) = images.get(index) else {
                    return;
                };
                let result = self.download_image(image, temp_dir, progress, &stop);
                match &result {
                    Ok(_) => progress.inc(1),
                    Err(ScraperError::Cancelled) => {}
                    Err(e) if skip_failed => {
                        progress.set_message(&format!("警告: {} をスキップしました: {e}", image.url));
                        progress.inc(1);
                    }
                    Err(_) => failed.store(true, Ordering::Relaxed),
                }
                *results[index].lock().expect("取得結果のMutexが破損しています") = Some(result);
            }
        };

        let host = images
            .first()
            .and_then(|image| reqwest::Url::parse(&image.url).ok())
            .and_then(|url| url.host_str().map(str::to_string));
        let helpers = host.map(|host| self.claim_content_helpers(host, images.len().saturating_sub(1)));
        std::thread::scope(|scope| {
            for _ in 0..helpers.as_ref().map_or(0, |claim| claim.count) {
                scope.spawn(run);
            }
            run();
        });
        drop(helpers);

        if progress.should_cancel() {
            return Err(ScraperError::Cancelled);
        }
        let results: Vec<Option<Fetched>> = results
            .into_iter()
            .map(|slot| slot.into_inner().expect("取得結果のMutexが破損しています"))
            .collect();
        // 他の取得の失敗で取り消された分(`Cancelled`)より、失敗そのものを伝える。
        if let Some(e) = results.iter().flatten().find_map(|result| match result {
            Err(e) if !skip_failed && !matches!(e, ScraperError::Cancelled) => Some(e.clone()),
            _ => None,
        }) {
            return Err(e);
        }
        let mut pages = Vec::with_capacity(images.len());
        for result in results {
            match result {
                Some(Ok((data, file_name))) => pages.push(PageImage {
                    // 失敗した画像を詰めて連番を振り直す。
                    index: pages.len() as u32,
                    file_name,
                    data,
                }),
                Some(Err(ScraperError::Cancelled)) | None => return Err(ScraperError::Cancelled),
                Some(Err(_)) => {}
            }
        }
        Ok(pages)
    }

    /// コンテンツ1つを取得し、データと保存するファイル名を返す。
    fn download_image(
        &self,
        image: &ImageRef,
        temp_dir: Option<&Path>,
        progress: &dyn ProgressReporter,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(PageData, String), ScraperError> {
        match image.via {
            // 取得した実際の形式(mp4/webm)に合わせて拡張子を付け直す。
            Downloader::YtDlp => self
                .download_with_yt_dlp(&image.url, temp_dir, progress)
                .map(|video| (PageData::File(video.file), with_extension(&image.file_name, &video.ext))),
            // 画像も含め、メモリに載せず一時ファイルへ書き出す(受信した分だけ
            // 随時進捗に反映する)。動画やPSD/zip等の添付は数百MB〜数GBになり
            // うるうえ、`get_bytes`だと「本文全体を30秒以内に受信」が必要で、
            // 回線が遅いと大きいファイルほど確実に失敗するため。作品1件分の
            // 全ページをメモリに抱えずに済む効果もある。
            Downloader::Host => {
                if crate::library::is_page_video_entry(&image.file_name) {
                    progress.set_message(&format!("動画をダウンロード中: {}", image.file_name));
                }
                self.fetcher
                    .download_to_file_with_referer(&image.url, image.referer.as_deref(), temp_dir, cancel, &|n, _| {
                        progress.report_bytes(n)
                    })
                    .map(|file| (PageData::File(file), image.file_name.clone()))
            }
        }
    }

    /// `host`のコンテンツを並行して取得する補助スレッドを、最大`wanted`本まで確保する。
    /// 全作品の合計が、そのホストへ互いを待たせずに送れる数(呼び出し元の1本を除く)を
    /// 超えない範囲で確保し、空きが無ければ0本(呼び出し元だけで順に取得する)。
    fn claim_content_helpers(&self, host: String, wanted: usize) -> ContentHelpers<'_> {
        let limit = self.fetcher.parallelism(&host).saturating_sub(1);
        let mut helpers = self
            .content_helpers
            .lock()
            .expect("content_helpersのMutexが破損しています");
        let used = helpers.entry(host.clone()).or_default();
        let count = wanted.min(limit.saturating_sub(*used));
        *used += count;
        ContentHelpers {
            owner: self,
            host,
            count,
        }
    }
}

/// [`PluginManager::claim_content_helpers`]で確保した補助スレッドの枠。dropで返却される。
struct ContentHelpers<'a> {
    owner: &'a PluginManager,
    host: String,
    count: usize,
}

impl Drop for ContentHelpers<'_> {
    fn drop(&mut self) {
        let mut helpers = self
            .owner
            .content_helpers
            .lock()
            .expect("content_helpersのMutexが破損しています");
        if let Some(used) = helpers.get_mut(&self.host) {
            *used = used.saturating_sub(self.count);
            if *used == 0 {
                helpers.remove(&self.host);
            }
        }
    }
}

/// プラグインが返した掲載日時を正規形にそろえ、読めない値は捨てる
/// (古いSDKで作ったプラグインや、正規化を通さずに入れた値への備え)。
fn sanitize_published_at(published_at: &mut Option<String>) {
    *published_at = published_at
        .as_deref()
        .and_then(scraper_plugin_protocol::date::normalize);
}

/// `file_name`の拡張子を`ext`にする(拡張子が無ければ付ける)。
fn with_extension(file_name: &str, ext: &str) -> String {
    Path::new(file_name).with_extension(ext).to_string_lossy().into_owned()
}

/// 一覧のページの本文の取得(URLと中断の確認を受け取る)。別スレッドから呼ばれる。
type FetchPage<'a> = dyn Fn(&str, &dyn Fn() -> bool) -> Result<Vec<u8>, ScraperError> + Sync + 'a;

/// [`walk_pages`]で、巡回より先に用意し始めたページ。
enum Prefetched<'scope> {
    /// キャッシュにあった。
    Cached(Vec<WorkSummary>),
    /// 本文を取得中(または取得済み)。
    Fetching(std::thread::ScopedJoinHandle<'scope, Result<Vec<u8>, ScraperError>>),
    /// URLを決められなかった(そのページまで巡回した時点でエラーにする)。
    Failed(ScraperError),
}

/// 複数ページに渡る一覧を、1ページ目から巡回する(巡回のルールは[`PagedList`]参照)。
///
/// キャッシュに無いページは、`source`でURLを決めて`fetch`で取得し、`source`で解析する。
/// 取得したページはキャッシュへ保存し、URLが重複する作品は最初の1件だけ残す。
///
/// 1ページずつ取得を待つと、プロキシが何本あっても巡回中は1本しか使わないため、本文の
/// 取得は最大`max_ahead`ページ先まで別スレッドで先に始めておく。解析と巡回を終える
/// 判定はページ順に行うので、結果は1ページずつ取得した場合と変わらない。先読みの幅は、
/// 総ページ数が分かっていれば`max_ahead`、分からなければ1から倍々に広げる。ただし
/// 既知の作品で打ち切る一覧(`stop_when_known`)では、既知の作品が現れたら次のページで
/// 打ち切る見込みが高いので、無駄な取得を出さないよう1に戻す。使わずに終わった先読みは
/// 取り消し、その失敗は無視する。
fn walk_pages(
    url: &str,
    list: &PagedList,
    progress: &dyn ProgressReporter,
    max_ahead: usize,
    source: &mut dyn PageSource,
    fetch: &FetchPage<'_>,
) -> Result<Vec<WorkSummary>, ScraperError> {
    let max_ahead = max_ahead.max(1);
    // 巡回を終えたら立て、まだ終わっていない先読みを取り消す。
    let finished = AtomicBool::new(false);
    let cancel = || finished.load(Ordering::Relaxed) || progress.should_cancel();

    std::thread::scope(|scope| {
        let result = (|| {
            let mut out: Vec<WorkSummary> = Vec::new();
            let mut seen: HashSet<String> = HashSet::new();
            let mut count = 0usize;
            let mut total_pages: Option<u32> = None;
            let mut prefetched: HashMap<u32, Prefetched> = HashMap::new();
            let mut ahead = 1usize;

            progress.set_message(&list.label);
            for page in 1..=list.max_pages {
                if progress.should_cancel() {
                    return Err(ScraperError::Cancelled);
                }

                let last = total_pages.map_or(list.max_pages, |total| total.min(list.max_pages));
                let until = page.saturating_add(ahead as u32 - 1).min(last).max(page);
                for p in page..=until {
                    if prefetched.contains_key(&p) {
                        continue;
                    }
                    // 総ページ数を1ページ目から得る必要がある場合、1ページ目はキャッシュを使わない。
                    // 新着順の一覧(`stop_when_known`)も、新しい作品は1ページ目に入るので同じ。
                    let cached = if p == 1 && (list.total_from_first_page || list.stop_when_known) {
                        None
                    } else {
                        progress.cached_page(url, p)
                    };
                    let entry = match cached {
                        Some(items) => Prefetched::Cached(items),
                        None => match source.page_url(p) {
                            Ok(page_url) => Prefetched::Fetching(scope.spawn(move || fetch(&page_url, &cancel))),
                            Err(e) => Prefetched::Failed(e),
                        },
                    };
                    prefetched.insert(p, entry);
                }

                let items = match prefetched.remove(&page).expect("巡回するページは用意してある") {
                    Prefetched::Cached(items) => items,
                    Prefetched::Failed(e) => return Err(e),
                    Prefetched::Fetching(handle) => {
                        let body = handle.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))?;
                        let fetched = source.parse(page, body)?;
                        if let Some(total) = fetched.total_pages {
                            total_pages = Some(total);
                            // 総ページ数が分かったら、件数ではなくページ数で進捗を出す
                            // (通常は1ページ目なので、ここまでに完了したページは無い)。
                            progress.set_total(u64::from(total));
                            progress.inc(u64::from(page - 1));
                        }
                        // 空(=これ以上ページが無い)の場合も保存する。次回以降、キャッシュ
                        // だけで巡回の終端を判定できるようにするため。
                        progress.cache_page(url, page, &fetched.items);
                        fetched.items
                    }
                };

                if items.is_empty() && total_pages.is_none() {
                    break;
                }
                count += items.len();
                let all_known = !items.is_empty() && items.iter().all(|i| progress.is_known(&i.url));
                let any_known = list.stop_when_known && items.iter().any(|i| progress.is_known(&i.url));
                let (before, non_empty) = (out.len(), !items.is_empty());
                out.extend(items.into_iter().filter(|i| seen.insert(i.url.clone())));
                // 2ページ目以降で新しい作品が1件も無い場合は、サイトが範囲外のページ番号に
                // 既出のページ(多くは1ページ目へのリダイレクト)を返していると見なして終える。
                // そのまま進むと同じ内容を`max_pages`まで取得し続けてしまうため。
                let stalled = page > 1 && non_empty && out.len() == before;

                if total_pages.is_some() {
                    progress.inc(1);
                } else {
                    progress.set_message(&format!("{} ({count}件, {page}ページ目)", list.label));
                }
                if list.stop_when_known && all_known {
                    progress.set_message(&format!("既知の作品に到達したため巡回を打ち切りました({count}件)"));
                    break;
                }
                if total_pages.is_some_and(|total| page >= total) || stalled {
                    break;
                }
                if page == list.max_pages {
                    progress.set_message(&format!(
                        "{}を{}ページで打ち切りました({count}件)",
                        list.label, list.max_pages
                    ));
                }
                ahead = if total_pages.is_some() {
                    max_ahead
                } else if any_known {
                    1
                } else {
                    (ahead * 2).min(max_ahead)
                };
            }

            if count == 0 {
                return Err(ScraperError::EmptyResult {
                    what: list.empty_what.to_string(),
                });
            }
            Ok(out)
        })();
        finished.store(true, Ordering::Relaxed);
        result
    })
}

#[cfg(test)]
mod tests {
    use std::collections::{HashMap, HashSet};
    use std::sync::Mutex;

    use super::*;
    use crate::concurrency::DomainLimits;

    /// キャッシュ・既知判定・進捗を記録する`ProgressReporter`。
    #[derive(Default)]
    struct Recorder {
        cache: Mutex<HashMap<(String, u32), Vec<WorkSummary>>>,
        known: HashSet<String>,
        messages: Mutex<Vec<String>>,
        total: Mutex<u64>,
        inc: Mutex<u64>,
    }

    /// テストで使う、一覧の対象URLの決め打ち(`walk_pages`の第1引数と揃える)。
    const LIST_URL: &str = "https://example.com/list";

    impl Recorder {
        fn with_known(urls: &[&str]) -> Self {
            Self {
                known: urls.iter().map(|u| u.to_string()).collect(),
                ..Self::default()
            }
        }

        fn said(&self, needle: &str) -> bool {
            self.messages.lock().unwrap().iter().any(|m| m.contains(needle))
        }
    }

    impl ProgressReporter for Recorder {
        fn set_message(&self, message: &str) {
            self.messages.lock().unwrap().push(message.to_string());
        }
        fn set_total(&self, total: u64) {
            *self.total.lock().unwrap() = total;
        }
        fn inc(&self, delta: u64) {
            *self.inc.lock().unwrap() += delta;
        }
        fn is_known(&self, url: &str) -> bool {
            self.known.contains(url)
        }
        fn cached_page(&self, url: &str, page: u32) -> Option<Vec<WorkSummary>> {
            self.cache.lock().unwrap().get(&(url.to_string(), page)).cloned()
        }
        fn cache_page(&self, url: &str, page: u32, items: &[WorkSummary]) {
            self.cache
                .lock()
                .unwrap()
                .insert((url.to_string(), page), items.to_vec());
        }
    }

    fn summary(url: &str) -> WorkSummary {
        WorkSummary::new(url, url)
    }

    fn list() -> PagedList {
        PagedList {
            label: "一覧".into(),
            empty_what: "作品".into(),
            stop_when_known: false,
            total_from_first_page: false,
            max_pages: 100,
        }
    }

    /// ページ番号ごとの作品URL一覧を返す`fetch_page`を作る(範囲外は空ページ)。
    /// 取得したページ番号を`fetched`へ記録する。
    fn pages<'a>(
        data: &'a [&'a [&'a str]],
        total: Option<u32>,
        fetched: &'a Mutex<Vec<u32>>,
    ) -> impl FnMut(u32) -> Result<Page, ScraperError> + 'a {
        move |page| {
            fetched.lock().unwrap().push(page);
            let items = data
                .get(page as usize - 1)
                .map(|urls| urls.iter().map(|u| summary(u)).collect())
                .unwrap_or_default();
            Ok(Page {
                items,
                total_pages: if page == 1 { total } else { None },
            })
        }
    }

    /// `fetch_page`(ページ番号→解析結果)を、先読みせず1ページずつ[`walk_pages`]で巡回する。
    fn walk(
        url: &str,
        list: &PagedList,
        progress: &dyn ProgressReporter,
        fetch_page: impl FnMut(u32) -> Result<Page, ScraperError>,
    ) -> Result<Vec<WorkSummary>, ScraperError> {
        struct Pages<F>(F);
        impl<F: FnMut(u32) -> Result<Page, ScraperError>> PageSource for Pages<F> {
            fn page_url(&mut self, page: u32) -> Result<String, ScraperError> {
                Ok(page.to_string())
            }
            fn parse(&mut self, page: u32, _body: Vec<u8>) -> Result<Page, ScraperError> {
                (self.0)(page)
            }
        }
        walk_pages(url, list, progress, 1, &mut Pages(fetch_page), &|_, _| Ok(Vec::new()))
    }

    /// 先読みの検証用: ページ番号を本文として返す取得。取得したページ番号と、同時に
    /// 取得していた数の最大を記録する。`fail_from`以降のページは取得に失敗する。
    #[derive(Default)]
    struct SlowFetch {
        fetched: Mutex<Vec<u32>>,
        running: std::sync::atomic::AtomicUsize,
        peak: std::sync::atomic::AtomicUsize,
        fail_from: Option<u32>,
    }

    impl SlowFetch {
        fn fetch(&self, page_url: &str) -> Result<Vec<u8>, ScraperError> {
            let page: u32 = page_url.parse().unwrap();
            self.fetched.lock().unwrap().push(page);
            let now = self.running.fetch_add(1, Ordering::SeqCst) + 1;
            self.peak.fetch_max(now, Ordering::SeqCst);
            std::thread::sleep(std::time::Duration::from_millis(30));
            self.running.fetch_sub(1, Ordering::SeqCst);
            if self.fail_from.is_some_and(|from| page >= from) {
                return Err(ScraperError::Network(format!("ページ{page}の取得に失敗")));
            }
            Ok(page_url.as_bytes().to_vec())
        }

        fn fetched(&self) -> Vec<u32> {
            let mut fetched = self.fetched.lock().unwrap().clone();
            fetched.sort();
            fetched
        }

        fn peak(&self) -> usize {
            self.peak.load(Ordering::SeqCst)
        }
    }

    /// 本文(ページ番号)から`data`のページを返す[`PageSource`]。
    struct DataPages<'a> {
        data: &'a [&'a [&'a str]],
        total: Option<u32>,
    }

    impl PageSource for DataPages<'_> {
        fn page_url(&mut self, page: u32) -> Result<String, ScraperError> {
            Ok(page.to_string())
        }
        fn parse(&mut self, _page: u32, body: Vec<u8>) -> Result<Page, ScraperError> {
            let page: u32 = String::from_utf8(body).unwrap().parse().unwrap();
            let items = self
                .data
                .get(page as usize - 1)
                .map(|urls| urls.iter().map(|u| summary(u)).collect())
                .unwrap_or_default();
            Ok(Page {
                items,
                total_pages: if page == 1 { self.total } else { None },
            })
        }
    }

    fn walk_ahead(
        list: &PagedList,
        progress: &dyn ProgressReporter,
        max_ahead: usize,
        mut source: DataPages,
        fetch: &SlowFetch,
    ) -> Result<Vec<WorkSummary>, ScraperError> {
        walk_pages(LIST_URL, list, progress, max_ahead, &mut source, &|page_url, _| {
            fetch.fetch(page_url)
        })
    }

    #[test]
    fn walk_prefetches_pages_concurrently_and_keeps_their_order() {
        let fetch = SlowFetch::default();
        let data: &[&[&str]] = &[&["a"], &["b"], &["c"], &["d"], &["e"], &["f"]];
        let source = DataPages { data, total: None };

        let items = walk_ahead(&list(), &Recorder::default(), 4, source, &fetch).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "c", "d", "e", "f"]);
        assert!(fetch.peak() >= 2, "先読みで同時に取得するはず: {}", fetch.peak());
        // 終端(空の7ページ目)の先は、先読みの幅を超えては取得しない。
        assert!(fetch.fetched().iter().all(|&p| p <= 7 + 3), "{:?}", fetch.fetched());
    }

    #[test]
    fn walk_prefetches_up_to_the_known_total_and_no_further() {
        let fetch = SlowFetch::default();
        let data: &[&[&str]] = &[&["a"], &["b"], &["c"], &["d"], &["e"], &["f"]];
        let source = DataPages { data, total: Some(5) };

        let items = walk_ahead(&list(), &Recorder::default(), 8, source, &fetch).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "c", "d", "e"]);
        assert_eq!(fetch.fetched(), vec![1, 2, 3, 4, 5]);
        assert!(fetch.peak() >= 4, "2〜5ページ目は同時に取得するはず: {}", fetch.peak());
    }

    #[test]
    fn walk_stops_prefetching_once_known_items_appear() {
        let progress = Recorder::with_known(&["k1", "k2", "k3", "k4"]);
        let fetch = SlowFetch::default();
        let data: &[&[&str]] = &[&["a"], &["b", "k1"], &["c", "k2"], &["k3", "k4"], &["x"], &["y"]];
        let stopping = PagedList {
            stop_when_known: true,
            ..list()
        };

        let items = walk_ahead(&stopping, &progress, 8, DataPages { data, total: None }, &fetch).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "k1", "c", "k2", "k3", "k4"]);
        // 2ページ目で既知の作品が現れてからは先読みしないので、打ち切った4ページ目より先は取得しない。
        assert_eq!(fetch.fetched(), vec![1, 2, 3, 4]);
    }

    #[test]
    fn walk_ignores_failures_of_pages_it_never_needed() {
        let fetch = SlowFetch {
            fail_from: Some(3),
            ..SlowFetch::default()
        };
        let data: &[&[&str]] = &[&["a"]];

        let items = walk_ahead(
            &list(),
            &Recorder::default(),
            4,
            DataPages { data, total: None },
            &fetch,
        )
        .unwrap();

        assert_eq!(urls(&items), vec!["a"]);
        assert!(
            fetch.fetched().contains(&3),
            "3ページ目も先読みしている: {:?}",
            fetch.fetched()
        );
    }

    #[test]
    fn walk_does_not_prefetch_cached_pages() {
        let progress = Recorder::default();
        progress.cache_page(LIST_URL, 2, &[summary("b")]);
        let fetch = SlowFetch::default();
        let data: &[&[&str]] = &[&["a"], &["B"], &["c"]];

        let items = walk_ahead(&list(), &progress, 4, DataPages { data, total: None }, &fetch).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "c"]);
        assert!(!fetch.fetched().contains(&2), "{:?}", fetch.fetched());
    }

    #[test]
    fn content_helpers_are_shared_by_all_works_up_to_the_number_of_proxies() {
        let http = HttpOptions {
            proxies: (1..=3).map(|port| format!("http://127.0.0.1:{port}")).collect(),
            ..HttpOptions::default()
        };
        let manager = PluginManager::empty(DomainLimits::unlimited(), http).unwrap();
        let host = || "img.example".to_string();

        // プロキシ3本 = 呼び出し元の1本 + 補助2本まで。
        let first = manager.claim_content_helpers(host(), 5);
        assert_eq!(first.count, 2);
        assert_eq!(manager.claim_content_helpers(host(), 5).count, 0, "空きが無い");
        assert_eq!(
            manager.claim_content_helpers("other.example".into(), 1).count,
            1,
            "ホストごとに数える"
        );
        drop(first);
        assert_eq!(
            manager.claim_content_helpers(host(), 1).count,
            1,
            "返却された枠を使える"
        );

        let direct = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        assert_eq!(
            direct.claim_content_helpers(host(), 5).count,
            0,
            "プロキシ無しは順に取得する"
        );
    }

    fn urls(items: &[WorkSummary]) -> Vec<&str> {
        items.iter().map(|i| i.url.as_str()).collect()
    }

    #[test]
    fn walk_stops_at_the_first_empty_page_when_the_total_is_unknown_and_caches_every_page() {
        let progress = Recorder::default();
        let fetched = Mutex::new(Vec::new());
        let data: &[&[&str]] = &[&["a", "b"], &["c"]];

        let items = walk(LIST_URL, &list(), &progress, pages(data, None, &fetched)).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "c"]);
        // 空の3ページ目まで取得し、空ページもキャッシュされる。
        assert_eq!(*fetched.lock().unwrap(), vec![1, 2, 3]);
        assert_eq!(progress.cache.lock().unwrap().len(), 3);
        assert!(progress.said("2ページ目"));
    }

    #[test]
    fn walk_uses_cached_pages_without_fetching_them() {
        let progress = Recorder::default();
        progress.cache_page(LIST_URL, 1, &[summary("a")]);
        progress.cache_page(LIST_URL, 2, &[]);
        let fetched = Mutex::new(Vec::new());

        let items = walk(LIST_URL, &list(), &progress, pages(&[], None, &fetched)).unwrap();

        assert_eq!(urls(&items), vec!["a"]);
        assert!(fetched.lock().unwrap().is_empty());
    }

    #[test]
    fn walk_stops_at_a_fully_known_page_only_when_asked_to() {
        let data: &[&[&str]] = &[&["a", "b"], &["c"]];
        let progress = Recorder::with_known(&["a", "b"]);

        let fetched = Mutex::new(Vec::new());
        let mut stopping = list();
        stopping.stop_when_known = true;
        let items = walk(LIST_URL, &stopping, &progress, pages(data, None, &fetched)).unwrap();
        assert_eq!(
            urls(&items),
            vec!["a", "b"],
            "既知だけのページで打ち切る(そのページの分は返す)"
        );
        assert_eq!(*fetched.lock().unwrap(), vec![1]);
        assert!(progress.said("既知"));

        let fetched = Mutex::new(Vec::new());
        let items = walk(
            LIST_URL,
            &list(),
            &Recorder::with_known(&["a", "b"]),
            pages(data, None, &fetched),
        )
        .unwrap();
        assert_eq!(
            urls(&items),
            vec!["a", "b", "c"],
            "stop_when_knownで無ければ打ち切らない"
        );
    }

    #[test]
    fn walk_does_not_stop_when_a_page_has_any_unknown_work() {
        let progress = Recorder::with_known(&["a"]);
        let mut stopping = list();
        stopping.stop_when_known = true;
        let fetched = Mutex::new(Vec::new());
        let data: &[&[&str]] = &[&["a", "b"]];

        walk(LIST_URL, &stopping, &progress, pages(data, None, &fetched)).unwrap();

        assert_eq!(
            *fetched.lock().unwrap(),
            vec![1, 2],
            "未知の作品があるので次ページへ進む"
        );
    }

    #[test]
    fn walk_follows_the_total_page_count_and_reports_page_progress() {
        let progress = Recorder::default();
        let mut with_total = list();
        with_total.total_from_first_page = true;
        // 3ページ目までのうち2ページ目は空でも、総ページ数が分かっているので進む。
        let data: &[&[&str]] = &[&["a"], &[], &["c"]];
        let fetched = Mutex::new(Vec::new());

        let items = walk(LIST_URL, &with_total, &progress, pages(data, Some(3), &fetched)).unwrap();

        assert_eq!(urls(&items), vec!["a", "c"]);
        assert_eq!(*fetched.lock().unwrap(), vec![1, 2, 3]);
        assert_eq!(*progress.total.lock().unwrap(), 3);
        assert_eq!(*progress.inc.lock().unwrap(), 3);
    }

    #[test]
    fn walk_always_fetches_page_one_when_the_total_comes_from_it() {
        let progress = Recorder::default();
        progress.cache_page(LIST_URL, 1, &[summary("stale")]);
        progress.cache_page(LIST_URL, 2, &[summary("b")]);
        let mut with_total = list();
        with_total.total_from_first_page = true;
        let fetched = Mutex::new(Vec::new());
        let data: &[&[&str]] = &[&["a"]];

        let items = walk(LIST_URL, &with_total, &progress, pages(data, Some(2), &fetched)).unwrap();

        assert_eq!(*fetched.lock().unwrap(), vec![1], "2ページ目はキャッシュを使う");
        assert_eq!(urls(&items), vec!["a", "b"]);
    }

    #[test]
    fn walk_always_fetches_page_one_of_a_newest_first_listing() {
        let progress = Recorder::default();
        progress.cache_page(LIST_URL, 1, &[summary("stale")]);
        progress.cache_page(LIST_URL, 2, &[summary("b")]);
        progress.cache_page(LIST_URL, 3, &[]);
        let mut newest_first = list();
        newest_first.stop_when_known = true;
        let fetched = Mutex::new(Vec::new());
        let data: &[&[&str]] = &[&["new", "a"]];

        let items = walk(LIST_URL, &newest_first, &progress, pages(data, None, &fetched)).unwrap();

        assert_eq!(*fetched.lock().unwrap(), vec![1], "2ページ目以降はキャッシュを使う");
        assert_eq!(urls(&items), vec!["new", "a", "b"]);
    }

    #[test]
    fn walk_drops_duplicate_urls_keeping_the_first_and_respects_max_pages() {
        let progress = Recorder::default();
        let mut capped = list();
        capped.max_pages = 2;
        let fetched = Mutex::new(Vec::new());
        let data: &[&[&str]] = &[&["a", "b"], &["a", "c"], &["d"]];

        let items = walk(LIST_URL, &capped, &progress, pages(data, None, &fetched)).unwrap();

        assert_eq!(urls(&items), vec!["a", "b", "c"]);
        assert_eq!(*fetched.lock().unwrap(), vec![1, 2]);
        assert!(progress.said("打ち切りました"));
    }

    #[test]
    fn walk_stops_when_a_page_adds_no_new_works() {
        let progress = Recorder::default();
        let fetched = Mutex::new(Vec::new());
        // 範囲外のページ番号で1ページ目へ戻されるサイト(同じ内容が延々と返る)。
        let data: &[&[&str]] = &[&["a", "b"], &["a", "b"], &["a", "b"], &["a", "b"]];

        let items = walk(LIST_URL, &list(), &progress, pages(data, None, &fetched)).unwrap();

        assert_eq!(urls(&items), vec!["a", "b"]);
        assert_eq!(*fetched.lock().unwrap(), vec![1, 2]);
    }

    #[test]
    fn walk_reports_empty_listings_and_propagates_errors_and_cancellation() {
        let fetched = Mutex::new(Vec::new());
        let err = walk(LIST_URL, &list(), &Recorder::default(), pages(&[], None, &fetched)).unwrap_err();
        assert_eq!(err, ScraperError::EmptyResult { what: "作品".into() });

        let err = walk(LIST_URL, &list(), &Recorder::default(), |_| {
            Err(ScraperError::NotFound("x".into()))
        })
        .unwrap_err();
        assert_eq!(err, ScraperError::NotFound("x".into()));

        struct Cancelled;
        impl ProgressReporter for Cancelled {
            fn set_message(&self, _: &str) {}
            fn set_total(&self, _: u64) {}
            fn inc(&self, _: u64) {}
            fn should_cancel(&self) -> bool {
                true
            }
        }
        let err = walk(LIST_URL, &list(), &Cancelled, |_| {
            unreachable!("中断済みなので取得しない")
        })
        .unwrap_err();
        assert_eq!(err, ScraperError::Cancelled);
    }

    struct Cancelled;

    impl ProgressReporter for Cancelled {
        fn set_message(&self, _: &str) {}
        fn set_total(&self, _: u64) {}
        fn inc(&self, _: u64) {}
        fn should_cancel(&self) -> bool {
            true
        }
    }

    fn ctx(op: Op, progress: &'static dyn ProgressReporter) -> CallCtx {
        CallCtx {
            op,
            fetcher: Fetcher::new(DomainLimits::unlimited()).unwrap(),
            progress,
        }
    }

    #[test]
    fn a_plugin_fetch_is_refused_after_the_user_cancels() {
        let mut ctx = ctx(Op::Scrape, &Cancelled);
        // 中断済みなので、ネットワークには触れずにCancelledで返る。
        let err = fetch_for_plugin(&mut ctx, "http://127.0.0.1:1/x").unwrap_err();
        assert_eq!(err, ScraperError::Cancelled);
    }

    #[test]
    fn a_plugin_without_the_protocol_version_export_is_told_to_rebuild() {
        // 何もエクスポートしない空のwasmモジュール(旧プロトコルのプラグインを模す)。
        let dir = std::env::temp_dir().join(format!(
            "fetchtrove-test-empty-plugin-{}-{}",
            std::process::id(),
            line!()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("empty.wasm");
        fs::write(&path, b"\0asm\x01\0\0\0").unwrap();

        let err = WasmPlugin::load(&path).err().expect("読み込めないはず");
        let message = err.to_string();
        assert!(
            message.contains("プロトコル") && message.contains("再ビルド"),
            "{message}"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn canonicalize_returns_the_url_unchanged_when_no_plugin_matches() {
        let manager = PluginManager::empty(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        let url = "https://example.com/works/1?utm_source=x";
        assert_eq!(manager.canonicalize(url), url);
    }
}
