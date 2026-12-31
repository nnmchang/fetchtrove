//! `fetchtrove`(ホスト)と、外部から導入できるスクレイパー(WebAssemblyプラグイン)の
//! 間の共通プロトコルを定義するクレート。
//!
//! # 役割分担
//!
//! プラグインの仕事は**HTML(やJSON/PDF)を解析すること**に限る。ネットワーク
//! アクセス(HTTPリクエスト、スロットル、リトライ、同時実行数の制限)、一覧の
//! 巡回(ページ送り・ページキャッシュ・ダウンロード履歴による打ち切り・途中結果の
//! 蓄積・進捗)、画像のダウンロードは、すべてホスト(呼び出し元)の仕事。
//!
//! ## 一覧の巡回(`Op::List`のうち、複数ページに渡るもの)
//!
//! プラグインは「ページ番号→URL」と「1ページ分の本文→作品一覧」という**純粋な
//! 関数**を提供するだけ。`run`が[`Outcome::Paged`]を返すと、ホストがそれらを
//! 使って1ページ目から巡回する(取得・キャッシュ・打ち切り・進捗はホストが行う)。
//!
//! ```ignore
//! fn page_url(input: &PageInput) -> Result<String, ScraperError> { .. }
//! fn parse_page(input: &PageInput, body: &[u8]) -> Result<Page, ScraperError> { .. }
//! ```
//!
//! ## それ以外(単発の一覧・スクレイプ)
//!
//! 取得が必要なら、ホストが提供する唯一の関数[`Host::fetch`](URLをGETして本文を
//! 得る。中断要求時は[`ScraperError::Cancelled`])を呼ぶ。普通の同期的なコードとして
//! 書ける:
//!
//! ```ignore
//! fn run(host: &Host, input: RunInput) -> RunResult {
//!     let html = host.fetch(&input.url)?;      // ホストがスロットル/リトライ込みで取得
//!     Ok(parse(&html).into())
//! }
//! ```
//!
//! 進捗の報告はホストが行う(取得のたびに「取得中」を、画像のダウンロードや
//! 一覧の巡回では件数を報告する)。プラグインが利用者へ伝えたい内容(一部の投稿を
//! スキップした等)は、[`Outcome::Work`]の`warnings`に入れて返す。
//!
//! 関数は1回の作業(`Op::List`または`Op::Scrape`)ごとに新しいwasmインスタンスで
//! 呼ばれ、作業をまたぐ状態を持たない。インスタンスの間で共有するロックも
//! 無いため、複数のワーカースレッドが同じプラグインを並行して実行できる。
//! ホスト関数の呼び出し中(HTTP待ちなど)は、その呼び出し元のwasmだけが止まる。
//!
//! # wasmとのやり取り(ワイヤ形式)
//!
//! プラグインは[Extism](https://extism.org/)のプラグインとして、`wasm32-unknown-unknown`
//! 向けのコアモジュールでビルドする(WASI不要)。[`export_site!`]が、`extism-pdk`の
//! `#[plugin_fn]`を使って次の関数をエクスポートする。入出力のJSON化・wasm線形メモリの
//! 確保/解放はExtismが行うため、プラグイン側で手動のアロケーションは不要:
//!
//! - `protocol_version() -> i32`: [`PROTOCOL_VERSION`]。
//! - `info() -> Json<PluginInfo>`
//! - `run(Json<RunInput>) -> Json<RunResult>`
//! - `page_url(Json<PageInput>) -> Json<Result<String, ScraperError>>`
//! - `parse_page(Json<ParsePageInput>) -> Json<Result<Page, ScraperError>>`: 本文は
//!   [`ParsePageInput::body`](base64で運ばれる)。
//! - `canonicalize_url(Json<String>) -> Json<Result<String, ScraperError>>`:
//!   ダウンロード履歴の照合用にURLを正規化する([`site::CanonicalizeFn`]参照)。
//!
//! ホストは`extism-pdk`の`#[host_fn]`(既定の名前空間`extism:host/user`)経由で
//! 次の関数をインポートとして提供する:
//!
//! - `fetch(url: String) -> Vec<u8>`: URLをGETする。戻り値は
//!   `[レスポンス本文][1バイトの結果種別]`で、種別が`0`なら成功(本文は取得した
//!   バイト列)、`1`なら失敗(本文は[`ScraperError`]のJSON)。

use std::borrow::Cow;
use std::fmt;

pub mod date;
#[cfg(feature = "sdk")]
pub mod sdk;
mod site;
pub use site::{ItemsFn, Listing, PagedRoute, Route, ScrapeFn, Site};

/// [`export_site!`]が生成するコードから参照する(プラグインcrateが`extism-pdk`を
/// 直接依存に加えずに済むようにするための再エクスポート)。
#[cfg(target_arch = "wasm32")]
pub use extism_pdk;

use serde::{Deserialize, Serialize};

/// ホストとプラグインが合意しているプロトコルの版。エクスポート関数の
/// シグネチャやJSONの構造を互換性の無い形で変えたら上げる(ホストは
/// 一致しない版のプラグインを読み込まない)。
///
/// 9: `canonicalize_url`エクスポートを追加(ダウンロード履歴の重複防止用の
/// URL正規化。親子の投稿のように複数URLが同じ作品を
/// 指す場合に、クエリパラメータの違いだけで重複ダウンロードされるのを防ぐ)。
pub const PROTOCOL_VERSION: i32 = 9;

/// プラグインが自己申告する情報。ホストはロード時に一度だけ読み、以降は
/// 呼び出しのたびに問い合わせない。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PluginInfo {
    /// プラグインの識別名(ログ表示などに利用)。
    pub name: String,
    /// 対応するドメイン(ホスト名)のパターン一覧。複数のプラグインが同じURLに
    /// 対応する場合は、最も具体的な(マッチしたパターンが長い)ものを持つプラグインが
    /// 担当する(`*`は最も一般的なので、他に担当が無いURL向けのフォールバックになる)。
    ///
    /// - `example.com`: そのホスト自身と、そのサブドメイン(`www.example.com`等)
    /// - `*.example.com`: サブドメインのみ(`example.com`自身は含まない)
    /// - `*`: すべてのホスト
    pub domains: Vec<String>,
    /// 画面に出すサイトの名前(取得元の表示など)。`None`ならホスト名をそのまま出す
    /// (省略可能な追加なので、古いプラグインは`None`になる)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub display_name: Option<String>,
    /// クリエイター(作者・投稿者)のページのパスのパターン(`/*/user/*`のように、
    /// `/`区切りの各階層に固定の文字か`*`(任意の1階層)を書く)。作品の取得元URLの
    /// パスの先頭がこれに一致する部分(`/alpha/user/123`)を、ライブラリの一覧で
    /// 作品をクリエイターごとのフォルダにまとめるキーにする。作品URLにクリエイターが
    /// 表れないサイトは`None`(省略可能な追加なので、古いプラグインは`None`になる)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_page: Option<String>,
    /// クリエイターのアイコン画像のURLのテンプレート(`/icons/{1}/{2}`)。`{n}`は
    /// [`Self::creator_page`]のn番目の`*`に当たる階層に置き換わる。`/`始まりなら
    /// 作品と同じホストのパス、`https://`始まりならそのURL。ライブラリの一覧で
    /// クリエイターのフォルダの画像に使う。`creator_page`が無ければ使われない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub creator_icon: Option<String>,
}

/// 1件の作品を、フルスクレイピングなしで一覧表示するための軽量メタデータ。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WorkSummary {
    /// [`Op::Scrape`]にそのまま渡せる、この1件を指すURL。
    pub url: String,
    pub title: String,
    #[serde(default)]
    pub thumbnail_url: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    /// 投稿の概要文。一覧表示用なので、ホストが一定文字数を超える分は
    /// 切り詰める(詳細な全文は[`WorkMetadata::description`]から得る)。
    #[serde(default)]
    pub description: Option<String>,
    /// 取得元での掲載日時([`date`]の正規形)。一覧でしか日付が分からないサイト
    /// (作品ページに日付が無い)のために、ホストは一覧で見た日付を覚えておき、
    /// 作品の取得結果([`WorkMetadata::published_at`])に日付が無ければそれで補う。
    #[serde(default)]
    pub published_at: Option<String>,
    /// 一覧の時点で、作品の本体がまだ取得元に無いと分かっている場合の理由
    /// (取得元で公開の準備が終わっていない等。[`ScraperError::NotYetAvailable`]と
    /// 同じ状態)。ホストは、以前に作品ページを見て取得待ちと記録した作品なら、作品ページを
    /// 開かずに取得待ちとする。省略可能な追加なので[`PROTOCOL_VERSION`]は上げていない。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable: Option<String>,
}

impl WorkSummary {
    pub fn new(url: impl Into<String>, title: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            title: title.into(),
            thumbnail_url: None,
            author: None,
            description: None,
            published_at: None,
            unavailable: None,
        }
    }

    pub fn thumbnail(mut self, url: Option<String>) -> Self {
        self.thumbnail_url = url;
        self
    }

    pub fn author(mut self, author: Option<String>) -> Self {
        self.author = author;
        self
    }

    pub fn description(mut self, description: Option<String>) -> Self {
        self.description = description;
        self
    }

    pub fn published_at(mut self, published_at: Option<String>) -> Self {
        self.published_at = published_at;
        self
    }

    pub fn unavailable(mut self, reason: Option<String>) -> Self {
        self.unavailable = reason;
        self
    }
}

/// 作品の種別。`ComicInfo.xml`の`<Format>`として書き出され、
/// 漫画以外(イラスト投稿、動画配信サイトの動画)を漫画と区別するために使う。
/// 保存形式もこれで決まり、漫画はcbz、それ以外は素のフォルダになる。
/// 省略時は[`WorkKind::Manga`](この項目を持たない既存プラグインとの互換のため)。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum WorkKind {
    #[default]
    Manga,
    Illustration,
    Video,
}

impl WorkKind {
    /// `ComicInfo.xml`の`<Format>`に書く値。
    pub fn as_format(self) -> &'static str {
        match self {
            Self::Manga => "Manga",
            Self::Illustration => "Illustration",
            Self::Video => "Video",
        }
    }

    /// `<Format>`の値から種別を復元する(未知の値・他ツール製cbzは`None`)。
    pub fn from_format(format: &str) -> Option<Self> {
        match format.trim() {
            "Manga" => Some(Self::Manga),
            "Illustration" => Some(Self::Illustration),
            "Video" => Some(Self::Video),
            _ => None,
        }
    }
}

/// 作品に同梱するメタデータ(ComicInfo.xml相当)。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkMetadata {
    pub title: String,
    #[serde(default)]
    pub author: Option<String>,
    pub source_url: String,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub kind: WorkKind,
    /// 投稿の概要文(自由記述)。`ComicInfo.xml`の`<Summary>`として書き出す。
    #[serde(default)]
    pub description: Option<String>,
    /// `source_url`以外にも、この1作品が実質的にカバーしている(=同じ内容を
    /// 指す)他の項目URL。例えば親子の投稿のように、複数の
    /// URLがまとめて1つの作品としてダウンロードされる場合、まとめられた側の
    /// URL群をここに列挙する。ホストはこれらのURLも「ダウンロード済み」として
    /// 記録し、一覧・一括ダウンロードで別のURLとして再度キューされた際に
    /// 同じ内容を重複してダウンロード・保存しないようにする。
    #[serde(default)]
    pub also_covers: Vec<String>,
    /// 投稿本文などに含まれていたリンク(`<a href>`の行き先)。本文のテキスト
    /// ([`Self::description`])からはリンクの行き先が失われるため、別に渡す。
    /// ホストはこの中と概要文から外部のファイル共有サービス(Mega・Rapidgator等)への
    /// リンクを拾い、デブリッドサービス経由でダウンロードできるようにする。
    /// それ以外のリンクは捨てられるので、ページ内のリンクをそのまま入れてよい。
    #[serde(default)]
    pub links: Vec<String>,
    /// 取得元での掲載日時([`date`]の正規形)。`ComicInfo.xml`の
    /// `<Year>`/`<Month>`/`<Day>`(取得元のタイムゾーンでの日付)と、時刻まで
    /// 含む独自の`<PublishedAt>`として書き出す。複数の投稿をまとめた作品では、
    /// 最初の投稿の日時を入れる。
    #[serde(default)]
    pub published_at: Option<String>,
    /// 連載などのシリーズ名。`ComicInfo.xml`の`<Series>`として書き出す。シリーズは名前だけで
    /// 見分けるので、同じシリーズの作品には同じ名前を入れる(省略可能な追加の項目なので、
    /// [`PROTOCOL_VERSION`]は上げていない)。
    #[serde(default)]
    pub series: Option<String>,
    /// シリーズの中での巻。`3.5`や`上`でもよい。`<Number>`として書き出す。[`Self::series`]が
    /// 無ければ使わない。
    #[serde(default)]
    pub number: Option<String>,
}

impl WorkMetadata {
    pub fn new(title: impl Into<String>, source_url: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            source_url: source_url.into(),
            ..Self::default()
        }
    }

    pub fn author(mut self, author: Option<String>) -> Self {
        self.author = author;
        self
    }

    pub fn tags(mut self, tags: Vec<String>) -> Self {
        self.tags = tags;
        self
    }

    pub fn kind(mut self, kind: WorkKind) -> Self {
        self.kind = kind;
        self
    }

    pub fn description(mut self, description: Option<String>) -> Self {
        self.description = description;
        self
    }

    pub fn also_covers(mut self, urls: Vec<String>) -> Self {
        self.also_covers = urls;
        self
    }

    pub fn links(mut self, links: Vec<String>) -> Self {
        self.links = links;
        self
    }

    pub fn published_at(mut self, published_at: Option<String>) -> Self {
        self.published_at = published_at;
        self
    }

    /// シリーズ名と、その中での巻。
    pub fn series(mut self, series: Option<String>, number: Option<String>) -> Self {
        self.series = series;
        self.number = number;
        self
    }
}

/// ホストがダウンロードすべき画像(または動画)1つ分。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImageRef {
    pub url: String,
    /// 保存時のファイル名(拡張子の判定に使う)。[`Downloader::YtDlp`]の場合、
    /// 拡張子は実際に取得した動画の形式(`mp4`/`webm`)に置き換えられる。
    pub file_name: String,
    /// 誰がダウンロードするか。省略時は[`Downloader::Host`](この項目を持たない
    /// 既存プラグインとの互換のため。追加の項目で既定値もあるので、
    /// [`PROTOCOL_VERSION`]は上げていない)。
    #[serde(default)]
    pub via: Downloader,
    /// [`Downloader::Host`]で取得するときに送る`Referer`。直リンクを禁止していて、
    /// 自サイトのページからの参照でないと画像を返さない配信元向け(省略可能な
    /// 追加の項目なので、[`PROTOCOL_VERSION`]は上げていない)。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub referer: Option<String>,
}

impl ImageRef {
    pub fn new(url: impl Into<String>, file_name: impl Into<String>) -> Self {
        Self {
            url: url.into(),
            file_name: file_name.into(),
            via: Downloader::Host,
            referer: None,
        }
    }

    pub fn via(mut self, via: Downloader) -> Self {
        self.via = via;
        self
    }

    pub fn referer(mut self, referer: impl Into<String>) -> Self {
        self.referer = Some(referer.into());
        self
    }
}

/// [`ImageRef`]を誰がダウンロードするか。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Downloader {
    /// ホストが`url`を直接GETする(画像・動画ファイルのURL)。
    #[default]
    Host,
    /// ホストが外部ツールのyt-dlpに`url`(動画のページのURL)を渡して取得させる。
    /// 動画配信サイトのように、動画ファイルのURLを得るのに署名付きの
    /// リクエストや画質の選択が必要な場合に使う(サイトごとの取得方法は
    /// yt-dlpが持っている)。yt-dlpが導入されていなければ、その作品の取得は
    /// 失敗する(管理画面「外部ツール」から導入できる)。
    YtDlp,
}

/// 作業の種類。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Op {
    /// URLを個々の作品の一覧([`Outcome::Items`])に展開する
    /// (検索結果/タグ一覧/単体作品のいずれでもよい)。
    List,
    /// 1作品分の画像とメタデータを集める([`Outcome::Work`]/[`Outcome::Pdf`])。
    Scrape,
}

/// ホストが`run`へ渡す入力。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RunInput {
    pub op: Op,
    /// 作業の対象URL。
    pub url: String,
}

/// 作業の最終結果。
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Outcome {
    /// [`Op::List`]の最終結果(単体作品・タグ一覧の代表1件など、巡回が不要な場合)。
    Items { items: Vec<WorkSummary> },
    /// [`Op::List`]の最終結果: 複数ページに渡る一覧。ホストが1ページ目から
    /// 巡回する(プラグインは`page_url`/`parse_page`をエクスポートしていること)。
    Paged(PagedList),
    /// [`Op::Scrape`]の最終結果: ホストが`images`を順にダウンロードして
    /// ページにする。`skip_failed_images`が`true`なら、個々の画像の取得失敗は
    /// 警告のうえでスキップする(`false`なら作品全体を失敗にする)。
    Work {
        metadata: WorkMetadata,
        images: Vec<ImageRef>,
        #[serde(default)]
        skip_failed_images: bool,
        /// 利用者へ伝えたい警告(一部の投稿をスキップした等)。ホストが進捗として
        /// 報告する。
        #[serde(default)]
        warnings: Vec<String>,
    },
    /// [`Op::Scrape`]の最終結果: 作品が1つのPDFとして配布されている場合。ホストが
    /// `url`のPDFを取得し、各ページの画像を取り出してページにする。
    Pdf { metadata: WorkMetadata, url: String },
    /// [`Op::Scrape`]の最終結果: 作品の本体はまだ取得元に無い
    /// ([`ScraperError::NotYetAvailable`]と同じ状態)が、本文等のメタデータは読めた。
    /// ホストは取得待ちとして扱い、本文に外部のファイル共有サービスへのリンクが
    /// あれば、それを落とせるよう本文だけの作品を仮に保存する(本体が取り込まれたら
    /// 作り直す)。古いホストで読むと実行時にJSONの解釈エラーになるだけなので
    /// [`PROTOCOL_VERSION`]は上げていない(`YtDlp`と同じ扱い)。
    Pending {
        metadata: WorkMetadata,
        item: String,
        reason: String,
    },
    /// [`Op::List`]・[`Op::Scrape`]とも、対象URLの処理を丸ごと外部ツールのyt-dlpに
    /// 任せる。一覧ならyt-dlpが展開した動画の一覧を、作品ならyt-dlpが取得した
    /// メタデータ(タイトル・投稿者・タグ)・サムネイル・動画から成る作品を
    /// ホストが組み立てる(`kind`はその作品の種別)。
    ///
    /// ホストの取得([`Host::fetch`])では中身を読めないサイト(ボット対策で
    /// ブラウザ以外からの取得を受け付けない等)でも、yt-dlpが対応していれば
    /// 扱える。プラグインが担うのは対応ドメインの宣言とURLの正規化だけになる。
    /// 省略可能な追加のため[`PROTOCOL_VERSION`]は上げていない(この結果を返す
    /// プラグインを古いホストで読み込むと、実行時にJSONの解釈エラーになる)。
    YtDlp { kind: WorkKind },
}

impl Outcome {
    /// 画像URLの一覧から成る作品(個々の画像の取得失敗は作品全体の失敗にする)。
    pub fn work(metadata: WorkMetadata, images: Vec<ImageRef>) -> Self {
        Outcome::Work {
            metadata,
            images,
            skip_failed_images: false,
            warnings: Vec::new(),
        }
    }

    /// 一覧・作品の処理を丸ごとyt-dlpに任せる([`Outcome::YtDlp`])。
    pub fn yt_dlp(kind: WorkKind) -> Self {
        Outcome::YtDlp { kind }
    }

    /// 1つのPDFとして配布されている作品。
    pub fn pdf(metadata: WorkMetadata, url: impl Into<String>) -> Self {
        Outcome::Pdf {
            metadata,
            url: url.into(),
        }
    }
}

/// 複数ページに渡る一覧の巡回方法(ホストが巡回を行うための宣言)。
///
/// 巡回は1ページ目から始め、次のいずれかで終わる: ①ページが空(`total_pages`が
/// 不明な場合のみ)、②`total_pages`ページ目まで到達、③`max_pages`ページに到達、
/// ④(`stop_when_known`なら)全件が既知のページに到達。
///
/// ホストは、前のページの解析を待たずに先のページを取得しておく(先読み)ことがある。
/// そのため`page_url`は、[`PageInput`]だけから決まる(前のページの解析結果に
/// 依存しない)こと。使われずに終わった先読みは捨てられる。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PagedList {
    /// 進捗表示に使う名称(例: `"検索結果を収集中"`)。総ページ数が不明なうちは
    /// `"{label} ({件数}件, {ページ}ページ目)"`の形で更新される。
    pub label: Cow<'static, str>,
    /// 1件も見つからなかったときの[`ScraperError::EmptyResult`]の`what`。
    pub empty_what: Cow<'static, str>,
    /// `true`なら、ダウンロード履歴で全件が既知のページに達した時点で巡回を打ち切る
    /// (新着順に並んだ一覧向け。タスクの「差分のみ」オプションが有効な場合のみ
    /// 実際に打ち切られる)。新しい作品は1ページ目に入るため、ホストは1ページ目を
    /// 常に取得する(ページキャッシュを使わない)。
    #[serde(default)]
    pub stop_when_known: bool,
    /// `true`なら、総ページ数が1ページ目の本文からしか分からない
    /// (`Page::total_pages`)ため、1ページ目は常に取得する(キャッシュは使わない)。
    #[serde(default)]
    pub total_from_first_page: bool,
    /// 巡回するページ数の上限(サイト側の応答が異常な場合の保険)。
    pub max_pages: u32,
}

/// `page_url`/`parse_page`への入力。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PageInput {
    /// 作業の対象URL(`run`が受け取ったもの)。
    pub url: String,
    /// 1始まりのページ番号。
    pub page: u32,
}

/// 一覧の1ページ分の解析結果。
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Page {
    pub items: Vec<WorkSummary>,
    /// 総ページ数が本文から分かる場合に返す(通常は1ページ目のみ)。
    #[serde(default)]
    pub total_pages: Option<u32>,
}

pub type RunResult = Result<Outcome, ScraperError>;

/// `parse_page`エクスポートへの入力。[`PageInput`]に、Extismの1呼び出しに1値しか
/// 渡せない制約のため取得済みの本文を加えたもの(`body`はJSON化のためbase64で運ぶ)。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsePageInput {
    pub url: String,
    pub page: u32,
    #[serde(with = "body_base64")]
    pub body: Vec<u8>,
}

mod body_base64 {
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};

    pub fn serialize<S: Serializer>(v: &Vec<u8>, s: S) -> Result<S::Ok, S::Error> {
        base64::engine::general_purpose::STANDARD.encode(v).serialize(s)
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(d: D) -> Result<Vec<u8>, D::Error> {
        let s = String::deserialize(d)?;
        base64::engine::general_purpose::STANDARD
            .decode(&s)
            .map_err(serde::de::Error::custom)
    }
}

/// ホスト関数を呼ぶ側の実体。ゲスト(wasm)では`host.fetch`インポートの呼び出し、
/// プラグインの単体テストでは[`fn_backend`]等の模擬実装を使う。
pub trait Backend {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, ScraperError>;
}

/// プラグインの`run`が受け取る、ホスト関数の窓口。
pub struct Host<'a> {
    backend: &'a dyn Backend,
}

impl<'a> Host<'a> {
    pub fn new(backend: &'a dyn Backend) -> Self {
        Self { backend }
    }

    /// `url`をGETして本文を返す。スロットル・リトライ・同時実行数の制限は
    /// ホストが行う。失敗(404を含む)は[`ScraperError`]で返る。利用者が中断を
    /// 要求していれば[`ScraperError::Cancelled`]になるので、`?`で伝播させること。
    pub fn fetch(&self, url: &str) -> Result<Vec<u8>, ScraperError> {
        self.backend.fetch(url)
    }
}

/// クロージャで作る[`Backend`](プラグインの単体テスト用。[`fn_backend`]で作る)。
pub struct FnBackend<F>(F);

/// クロージャから[`Backend`]を作る(型推論のため、構造体を直接組み立てず
/// この関数を使う)。クロージャはURLを受け取って本文(またはエラー)を返す。
pub fn fn_backend<F: Fn(&str) -> Result<Vec<u8>, ScraperError>>(f: F) -> FnBackend<F> {
    FnBackend(f)
}

impl<F: Fn(&str) -> Result<Vec<u8>, ScraperError>> Backend for FnBackend<F> {
    fn fetch(&self, url: &str) -> Result<Vec<u8>, ScraperError> {
        (self.0)(url)
    }
}

/// スクレイピング処理中に発生しうるエラー。
///
/// サイトごとに文言だけが違う「よくある失敗パターン」は、`format!`で都度
/// メッセージを組み立てるのではなく専用のバリアントとして表現する。
/// 真にどの分類にも当てはまらない場合のみ [`ScraperError::NotSupported`]
/// を使うこと。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ScraperError {
    Network(String),
    Parse(String),
    /// 与えられたURLの形式を、このプラグインでは解釈できない。
    UnrecognizedUrl {
        url: String,
        hint: String,
    },
    /// 検索/一覧取得の結果、収集対象が1件も見つからなかった。
    /// `what`には「何を探していたか」を入れる(例: `"タグ 'foo' に一致する投稿"`)。
    EmptyResult {
        what: String,
    },
    /// 個別のアイテムは見つかったが、ダウンロード可能なコンテンツURLが無かった。
    NoDownloadableContent {
        item: String,
        hint: Option<String>,
    },
    /// 取得元にまだ本体が無い(取得元で公開の準備が終わっていない等)ため、今は
    /// 取得できないが、後で取得できる見込みがある。失敗とは区別して扱い、ホストは
    /// 失敗履歴に記録しない(次に一覧を巡回したときに改めて試す)。省略可能な追加では
    /// ないが、古いホストで読むと実行時にJSONの解釈エラーになるだけなので
    /// `PROTOCOL_VERSION`は変えない(`Outcome::YtDlp`と同じ扱い)。
    NotYetAvailable {
        item: String,
        reason: String,
    },
    /// 取得元に作品としての中身が元々無い(投票だけの投稿等)。読めなかったわけではなく、
    /// 後で取得できる見込みも無いので、失敗にも取得待ちにもせず、スキップとして扱う。
    /// 古いホストで読むと実行時にJSONの解釈エラーになるだけなので`PROTOCOL_VERSION`は
    /// 変えない(`NotYetAvailable`と同じ扱い)。
    NothingToDownload {
        item: String,
        reason: String,
    },
    /// 上記のどれにも当てはまらない、その他の未対応ケース。
    NotSupported(String),
    /// HTTP 404(Not Found)。恒久的に取得不可能である可能性が高く、呼び出し側
    /// (Web版)が「除外」候補として案内できるよう他のネットワークエラーとは
    /// 区別して伝える。
    NotFound(String),
    /// 利用者の中断要求により処理を途中で打ち切った(失敗ではなく中断として扱う)。
    Cancelled,
}

impl fmt::Display for ScraperError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ScraperError::Network(msg) => write!(f, "network error: {msg}"),
            ScraperError::Parse(msg) => write!(f, "parse error: {msg}"),
            ScraperError::UnrecognizedUrl { url, hint } => {
                write!(f, "認識できないURL形式です: {url}({hint})")
            }
            ScraperError::EmptyResult { what } => {
                write!(
                    f,
                    "{what}が1件も見つかりませんでした(該当が実際に無いか、サイトの構造が変わってページを解析できなくなっている可能性があります)"
                )
            }
            ScraperError::NoDownloadableContent { item, hint: Some(hint) } => {
                write!(f, "{item} はダウンロード可能なコンテンツを持っていません({hint})")
            }
            ScraperError::NoDownloadableContent { item, hint: None } => {
                write!(f, "{item} はダウンロード可能なコンテンツを持っていません")
            }
            ScraperError::NotYetAvailable { item, reason } => write!(f, "{item} はまだ取得できません({reason})"),
            ScraperError::NothingToDownload { item, reason } => {
                write!(f, "{item} に取得するものはありません({reason})")
            }
            ScraperError::NotSupported(msg) => write!(f, "not supported: {msg}"),
            ScraperError::NotFound(msg) => write!(f, "{msg}"),
            ScraperError::Cancelled => write!(f, "利用者からの中断要求により処理を打ち切りました"),
        }
    }
}

impl std::error::Error for ScraperError {}

/// ドメインパターン(`example.com`/`*.example.com`/`*`。[`PluginInfo::domains`]
/// 参照)が`host`にマッチするか。大文字小文字は区別しない。ホスト側の
/// プラグイン選択と同時実行数制限の両方で同じ規則を使うため、ここに置く。
pub fn domain_matches(pattern: &str, host: &str) -> bool {
    let pattern = pattern.trim().to_ascii_lowercase();
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    if pattern == "*" {
        return true;
    }
    if let Some(suffix) = pattern.strip_prefix("*.") {
        return host.len() > suffix.len()
            && host.ends_with(suffix)
            && host.as_bytes()[host.len() - suffix.len() - 1] == b'.';
    }
    host == pattern
        || (host.len() > pattern.len()
            && host.ends_with(&pattern)
            && host.as_bytes()[host.len() - pattern.len() - 1] == b'.')
}

/// [`domain_matches`]の中でも、パターンがどれだけ具体的か(長いほど具体的、
/// `*`は最も一般的)。同時実行数の制限ルールが複数マッチしたとき、
/// 最も具体的なものを採用するために使う。
pub fn domain_pattern_specificity(pattern: &str) -> usize {
    let pattern = pattern.trim();
    if pattern == "*" { 0 } else { pattern.len() }
}

/// ゲスト側(プラグイン)の実装。[`export_site!`]が使う。
pub mod guest {
    use super::*;

    /// Extismのホスト関数`fetch`のインポート宣言(既定の名前空間`extism:host/user`)。
    #[cfg(target_arch = "wasm32")]
    #[extism_pdk::host_fn]
    extern "ExtismHost" {
        fn fetch(url: String) -> Vec<u8>;
    }

    /// wasm上での[`Backend`]: Extism経由でホストの`fetch`関数を呼ぶ。
    #[cfg(target_arch = "wasm32")]
    pub struct WasmBackend;

    #[cfg(target_arch = "wasm32")]
    impl Backend for WasmBackend {
        fn fetch(&self, url: &str) -> Result<Vec<u8>, ScraperError> {
            let mut resp = unsafe { fetch(url.to_string()) }
                .map_err(|e| ScraperError::NotSupported(format!("ホスト呼び出しに失敗しました: {e}")))?;
            match resp.pop() {
                Some(0) => Ok(resp),
                Some(1) => Err(serde_json::from_slice(&resp)
                    .unwrap_or_else(|e| ScraperError::Parse(format!("ホストのエラーを解釈できません: {e}")))),
                _ => Err(ScraperError::Parse("ホストの応答が壊れています".into())),
            }
        }
    }

    /// wasm以外(ホスト向けビルドのテスト等)では、ホスト関数は使えない。
    #[cfg(not(target_arch = "wasm32"))]
    pub struct WasmBackend;

    #[cfg(not(target_arch = "wasm32"))]
    impl Backend for WasmBackend {
        fn fetch(&self, _url: &str) -> Result<Vec<u8>, ScraperError> {
            Err(ScraperError::NotSupported("ホスト関数はwasm上でのみ使えます".into()))
        }
    }
}

/// `getrandom`のカスタムバックエンド(wasm32-unknown-unknown用)。
///
/// このターゲットにはOSの乱数源が無い。プラグインが乱数を必要とするのは
/// `scraper`が内部で使うハッシュマップのシード(`ahash`)だけで、暗号用途では
/// ないため、呼び出しごとに変わるxorshiftで埋めれば十分。
#[cfg(target_arch = "wasm32")]
mod wasm_random {
    use std::sync::atomic::{AtomicU64, Ordering};

    static STATE: AtomicU64 = AtomicU64::new(0x9E37_79B9_7F4A_7C15);

    /// # Safety
    /// `dest`は`len`バイト書き込み可能であること(`getrandom`が保証する)。
    #[unsafe(no_mangle)]
    unsafe extern "Rust" fn __getrandom_v03_custom(dest: *mut u8, len: usize) -> Result<(), getrandom::Error> {
        let mut x = STATE.fetch_add(0xA076_1D64_78BD_642F, Ordering::Relaxed) | 1;
        for i in 0..len {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            unsafe { dest.add(i).write((x >> 32) as u8) };
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn domain_matches_exact_and_subdomains() {
        assert!(domain_matches("example.com", "example.com"));
        assert!(domain_matches("example.com", "www.example.com"));
        assert!(domain_matches("Example.COM", "cdn.EXAMPLE.com"));
        assert!(!domain_matches("example.com", "notexample.com"));
        assert!(!domain_matches("example.com", "example.com.evil.net"));
    }

    #[test]
    fn domain_matches_wildcards() {
        assert!(domain_matches("*", "anything.example"));
        assert!(domain_matches("*.example.com", "a.example.com"));
        assert!(domain_matches("*.example.com", "a.b.example.com"));
        assert!(!domain_matches("*.example.com", "example.com"));
        assert!(!domain_matches("*.example.com", "badexample.com"));
    }

    #[test]
    fn specificity_orders_wildcard_last() {
        assert!(domain_pattern_specificity("a.example.com") > domain_pattern_specificity("example.com"));
        assert!(domain_pattern_specificity("example.com") > domain_pattern_specificity("*"));
    }

    #[test]
    fn parse_page_input_round_trips_body_as_base64() {
        let input = ParsePageInput {
            url: "https://example.com/search".into(),
            page: 2,
            body: b"\x00\x01binary body\xff".to_vec(),
        };
        let json = serde_json::to_string(&input).unwrap();
        assert!(
            json.contains("\"body\":\""),
            "bodyはbase64の文字列として入るはず: {json}"
        );
        let round_tripped: ParsePageInput = serde_json::from_str(&json).unwrap();
        assert_eq!(round_tripped.body, input.body);
        assert_eq!(round_tripped.url, input.url);
        assert_eq!(round_tripped.page, input.page);
    }
}
