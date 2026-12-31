//! サイトの定義(URLのパスごとの担当を並べた表)から、`run`/`page_url`/`parse_page`を
//! 組み立てる仕組み。プラグインは[`Site`]を`static`に書いて[`export_site!`]するだけで、
//! URLによる振り分けや、一覧の巡回の宣言([`PagedList`])を自分で書かずに済む。
//!
//! ```ignore
//! static SITE: Site = Site {
//!     name: "example",
//!     // 画面に出すサイトの名前(無ければホスト名)
//!     display_name: Some("Example"),
//!     domains: &["example.com"],
//!     hint: "作品ページ(/works/<ID>)のURLを指定してください",
//!     routes: &[
//!         // 複数ページの一覧: URLとパースだけを書く(巡回はホスト)
//!         Route::paged("/search", PagedRoute::new("検索結果を収集中", "検索結果", page_url, parse), scrape),
//!         // 単発の一覧(1件だけ返す等)
//!         Route::items("/works/*", list_one, scrape),
//!     ],
//!     // 作品URLにクリエイターが表れるなら、そのページのパス(一覧のフォルダ分けに使う)
//!     creator_page: Some("/users/*"),
//!     // そのクリエイターのアイコン画像(`{1}`は`creator_page`の1番目の`*`)
//!     creator_icon: Some("/users/{1}/avatar"),
//! };
//! scraper_plugin_protocol::export_site!(SITE);
//! ```

use crate::WorkSummary;
use std::borrow::Cow;

use crate::{Host, Op, Outcome, Page, PageInput, PagedList, PluginInfo, RunInput, RunResult, ScraperError, WorkKind};

/// 単発の一覧: URLを作品の一覧にする(取得が必要なら`host.fetch`を呼ぶ)。
pub type ItemsFn = fn(&Host, &str) -> Result<Vec<WorkSummary>, ScraperError>;
/// 1作品のスクレイプ(対象URLを受け取る)。
pub type ScrapeFn = fn(&Host, &str) -> RunResult;
/// 一覧の`page`ページ目のURL(第1引数は対象URL)。
pub type PageUrlOf = fn(&str, u32) -> String;
/// 一覧の1ページ分の本文を作品一覧にする(第1引数は対象URL、第2引数はページ番号)。
pub type ParseOf = fn(&str, u32, &[u8]) -> Result<Page, ScraperError>;
/// URLを、同じ作品を指す他のURLとダウンロード履歴上で同一視できる正規形にする。
/// 取得は行わず、URL文字列だけから判断できる範囲で正規化する(例:
/// 検索文脈のクエリパラメータの除去)。既定は入力をそのまま返す(何もしない)。
///
/// ホストはダウンロード対象の作品を確定させた直後(実際に取得する前)に、
/// これで得た正規形をそのURLの識別子として使う。これにより、同じ作品を指す
/// 見た目の異なるURL(検索結果からコピーしたクエリ付きURLと、一覧が生成する
/// クエリ無しの正規URLなど)が、文字列の食い違いだけで別々の作品として
/// 重複ダウンロードされることを防ぐ。
pub type CanonicalizeFn = fn(&str) -> String;
/// パスだけでは担当を決められないURL(クエリで種類が決まるサイト等)を、URL全体で
/// 判定する条件([`Route::when`]参照)。
pub type MatchFn = fn(&str) -> bool;

/// [`CanonicalizeFn`]の既定値: 何もしない(入力をそのまま返す)。
fn default_canonicalize(url: &str) -> String {
    url.to_string()
}

/// 複数ページに渡る一覧の巡回方法。巡回自体はホストが行う([`PagedList`]参照)。
pub struct PagedRoute {
    /// ホストへ渡す巡回のルール。`empty_what`には「何が」(例: `"検索結果"`)だけを入れておき、
    /// 実行時に対象のURLが添えられる。
    pub list: PagedList,
    pub page_url: PageUrlOf,
    pub parse: ParseOf,
}

impl PagedRoute {
    pub const fn new(label: &'static str, what: &'static str, page_url: PageUrlOf, parse: ParseOf) -> Self {
        let list = PagedList {
            label: Cow::Borrowed(label),
            empty_what: Cow::Borrowed(what),
            stop_when_known: false,
            total_from_first_page: false,
            max_pages: 1000,
        };
        Self { list, page_url, parse }
    }

    /// 新着順の一覧: 既知の作品だけのページに達したら巡回を打ち切る。
    pub const fn stop_when_known(mut self) -> Self {
        self.list.stop_when_known = true;
        self
    }

    /// 総ページ数が1ページ目の本文からしか分からない(1ページ目は常に取得する)。
    pub const fn total_from_first_page(mut self) -> Self {
        self.list.total_from_first_page = true;
        self
    }

    /// 巡回するページ数の上限。
    pub const fn max_pages(mut self, max_pages: u32) -> Self {
        self.list.max_pages = max_pages;
        self
    }
}

/// 一覧(`Op::List`)の種類。
pub enum Listing {
    Items(ItemsFn),
    Paged(PagedRoute),
    /// 一覧の展開をyt-dlpに任せる([`Outcome::YtDlp`]、[`Route::yt_dlp`]参照)。
    YtDlp,
}

/// [`Route::yt_dlp`]のスクレイプ: 作品の取得を丸ごとyt-dlpに任せる。
fn scrape_with_yt_dlp(_host: &Host, _url: &str) -> RunResult {
    Ok(Outcome::yt_dlp(WorkKind::Video))
}

/// URLのパスが`path`にマッチしたときの担当。
pub struct Route {
    /// URLのパスのパターン(`*`は任意の文字列、`?`は任意の1文字)。
    pub path: &'static str,
    pub list: Listing,
    pub scrape: ScrapeFn,
    /// ダウンロード履歴の照合用のURL正規化([`CanonicalizeFn`]参照)。既定は
    /// 何もしない(`.canonicalize(f)`で上書きする)。検索結果一覧のURL
    /// (クエリがタグ/キーワード等の本質的な識別子であるもの)には設定しない。
    pub canonicalize: CanonicalizeFn,
    /// パスに加えて満たすべき、URL全体についての条件(`None`ならパスだけで決める)。
    pub when: Option<MatchFn>,
}

impl Route {
    pub const fn items(path: &'static str, list: ItemsFn, scrape: ScrapeFn) -> Self {
        Self {
            path,
            list: Listing::Items(list),
            scrape,
            canonicalize: default_canonicalize,
            when: None,
        }
    }

    pub const fn paged(path: &'static str, list: PagedRoute, scrape: ScrapeFn) -> Self {
        Self {
            path,
            list: Listing::Paged(list),
            scrape,
            canonicalize: default_canonicalize,
            when: None,
        }
    }

    /// 一覧の展開・作品の取得の両方を丸ごとyt-dlpに任せる(動画配信サイト向け。
    /// 作品の種別は[`WorkKind::Video`])。プラグインは取得を行わない。
    pub const fn yt_dlp(path: &'static str) -> Self {
        Self {
            path,
            list: Listing::YtDlp,
            scrape: scrape_with_yt_dlp,
            canonicalize: default_canonicalize,
            when: None,
        }
    }

    /// このルートが担当するURLのダウンロード履歴照合キーを、既定(そのまま)から
    /// `f`に差し替える。
    pub const fn canonicalize(mut self, f: CanonicalizeFn) -> Self {
        self.canonicalize = f;
        self
    }

    /// パスに加えて、URL全体が`f`を満たすときだけ担当する(`index.php?page=...`の
    /// ように、パスが同じでクエリによって種類が変わるサイト向け)。
    pub const fn when(mut self, f: MatchFn) -> Self {
        self.when = Some(f);
        self
    }
}

/// サイトの定義。`routes`は先頭から順に試し、最初にマッチしたものが担当する。
pub struct Site {
    pub name: &'static str,
    /// 画面に出すサイトの名前([`PluginInfo::display_name`]参照)。
    pub display_name: Option<&'static str>,
    /// 対応するドメインのパターン([`PluginInfo::domains`]参照)。
    pub domains: &'static [&'static str],
    /// どの`routes`にもマッチしないURLへの案内([`ScraperError::UnrecognizedUrl`]の`hint`)。
    pub hint: &'static str,
    pub routes: &'static [Route],
    /// クリエイターのページのパスのパターン([`PluginInfo::creator_page`]参照)。
    pub creator_page: Option<&'static str>,
    /// クリエイターのアイコン画像のURLのテンプレート([`PluginInfo::creator_icon`]参照)。
    pub creator_icon: Option<&'static str>,
}

impl Site {
    pub fn info(&self) -> PluginInfo {
        PluginInfo {
            name: self.name.to_string(),
            display_name: self.display_name.map(str::to_string),
            domains: self.domains.iter().map(|d| d.to_string()).collect(),
            creator_page: self.creator_page.map(str::to_string),
            creator_icon: self.creator_icon.map(str::to_string),
        }
    }

    fn route(&self, url: &str) -> Result<&'static Route, ScraperError> {
        let path = path_of(url);
        self.routes
            .iter()
            .find(|route| glob_match(route.path, path) && route.when.is_none_or(|f| f(url)))
            .ok_or_else(|| ScraperError::UnrecognizedUrl {
                url: url.to_string(),
                hint: self.hint.to_string(),
            })
    }

    pub fn run(&self, host: &Host, input: RunInput) -> RunResult {
        let route = self.route(&input.url)?;
        match input.op {
            Op::Scrape => (route.scrape)(host, &input.url),
            Op::List => match &route.list {
                Listing::Items(list) => Ok(Outcome::Items {
                    items: list(host, &input.url)?,
                }),
                Listing::Paged(paged) => Ok(Outcome::Paged(PagedList {
                    empty_what: format!("{} '{}'", paged.list.empty_what, input.url).into(),
                    ..paged.list.clone()
                })),
                Listing::YtDlp => Ok(Outcome::yt_dlp(WorkKind::Video)),
            },
        }
    }

    fn paged(&self, url: &str) -> Result<&'static PagedRoute, ScraperError> {
        match &self.route(url)?.list {
            Listing::Paged(paged) => Ok(paged),
            Listing::Items(_) | Listing::YtDlp => Err(ScraperError::NotSupported(format!(
                "複数ページの一覧ではないURLです: {url}"
            ))),
        }
    }

    pub fn page_url(&self, input: &PageInput) -> Result<String, ScraperError> {
        Ok((self.paged(&input.url)?.page_url)(&input.url, input.page))
    }

    pub fn parse_page(&self, input: &PageInput, body: &[u8]) -> Result<Page, ScraperError> {
        (self.paged(&input.url)?.parse)(&input.url, input.page, body)
    }

    /// `url`を、そのURLを担当するルートの[`CanonicalizeFn`]で正規化する
    /// (ルートが見つからない場合はエラー。呼び出し側は失敗時、元のURLを
    /// そのまま使うと安全)。
    pub fn canonicalize(&self, url: &str) -> Result<String, ScraperError> {
        Ok((self.route(url)?.canonicalize)(url))
    }
}

/// URL文字列のパス部分(`?`/`#`より前)。パースできなければ`/`。
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    let path = rest.find('/').map_or("/", |i| &rest[i..]);
    path.split(['?', '#']).next().unwrap_or("/")
}

/// `*`(任意の文字列)と`?`(任意の1文字)だけを使える簡易グロブ。
fn glob_match(pattern: &str, text: &str) -> bool {
    let (p, t): (Vec<char>, Vec<char>) = (pattern.chars().collect(), text.chars().collect());
    let (mut pi, mut ti) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while ti < t.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == t[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some((pi, ti));
            pi += 1;
        } else if let Some((sp, st)) = star {
            pi = sp + 1;
            ti = st + 1;
            star = Some((sp, st + 1));
        } else {
            return false;
        }
    }
    p[pi..].iter().all(|c| *c == '*')
}

/// [`Site`]から、Extismのプラグインとして呼び出されるエクスポート関数一式
/// (`protocol_version`/`info`/`run`/`page_url`/`parse_page`)を生成する。
/// 入出力のJSON化・wasm線形メモリの確保/解放は`extism-pdk`([`crate::extism_pdk`]の
/// 再エクスポート)が行うため、ここでは手動のアロケーションを一切書かない。
#[macro_export]
macro_rules! export_site {
    ($site:path) => {
        // `extism_pdk::plugin_fn`は属性マクロなので、`$crate::extism_pdk::plugin_fn`の
        // ような修飾パスでは直接呼び出せない(マクロ名前空間の解決の都合)。
        // 素の名前を`use`で持ち込んでから属性として使う。`FnResult`は
        // `extism_pdk::plugin_fn`が戻り値の型名をリテラルで(`FnResult`という
        // 識別子そのものを)確認するため、別名を付けずそのまま`use`すること。
        #[cfg(target_arch = "wasm32")]
        use $crate::extism_pdk::{FnResult, Json, plugin_fn};

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn protocol_version() -> FnResult<i32> {
            Ok($crate::PROTOCOL_VERSION)
        }

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn info() -> FnResult<Json<$crate::PluginInfo>> {
            Ok(Json($site.info()))
        }

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn run(Json(input): Json<$crate::RunInput>) -> FnResult<Json<$crate::RunResult>> {
            let backend = $crate::guest::WasmBackend;
            Ok(Json($site.run(&$crate::Host::new(&backend), input)))
        }

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn page_url(Json(input): Json<$crate::PageInput>) -> FnResult<Json<Result<String, $crate::ScraperError>>> {
            Ok(Json($site.page_url(&input)))
        }

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn parse_page(
            Json(input): Json<$crate::ParsePageInput>,
        ) -> FnResult<Json<Result<$crate::Page, $crate::ScraperError>>> {
            let page_input = $crate::PageInput {
                url: input.url,
                page: input.page,
            };
            Ok(Json($site.parse_page(&page_input, &input.body)))
        }

        #[cfg(target_arch = "wasm32")]
        #[plugin_fn]
        pub fn canonicalize_url(Json(url): Json<String>) -> FnResult<Json<Result<String, $crate::ScraperError>>> {
            Ok(Json($site.canonicalize(&url)))
        }

        // 上のエクスポート関数群は`target_arch = "wasm32"`でしか生成されないため、ホスト向け
        // ビルド(単体テスト・`cargo clippy --workspace`等)では`$site`(とそこから辿れる各関数)
        // へ到達する経路が無く、dead_codeで軒並み未使用扱いになってしまう。実行時には使わない、
        // 到達可能にするためだけのダミー参照を残す。
        #[cfg(not(target_arch = "wasm32"))]
        #[allow(dead_code)]
        fn __export_site_native_reachability_stub() -> &'static $crate::Site {
            &$site
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fn_backend;

    #[test]
    fn glob_supports_star_and_question_mark() {
        assert!(glob_match("/top?*", "/top283-afda"));
        assert!(!glob_match("/top?*", "/top"));
        assert!(glob_match("/works/*search", "/works/search"));
        assert!(glob_match("/works/*search", "/works/free-search"));
        assert!(!glob_match("/works/*search", "/works/detail"));
        assert!(glob_match("/pools/*", "/pools/12"));
        assert!(!glob_match("/pools/*", "/pools"));
        assert!(glob_match("*", "/anything/at/all"));
        assert!(glob_match("/a", "/a"));
        assert!(!glob_match("/a", "/ab"));
    }

    #[test]
    fn path_of_ignores_scheme_host_query_and_fragment() {
        assert_eq!(path_of("https://example.com/a/b?x=1#f"), "/a/b");
        assert_eq!(path_of("https://example.com"), "/");
        assert_eq!(path_of("https://example.com?x=1"), "/");
    }

    fn list_one(_: &Host, url: &str) -> Result<Vec<WorkSummary>, ScraperError> {
        Ok(vec![WorkSummary::new(url, "one")])
    }
    fn scrape_fail(_: &Host, _: &str) -> RunResult {
        Err(ScraperError::NotSupported("scrape".into()))
    }
    fn page_url(url: &str, page: u32) -> String {
        format!("{url}?page={page}")
    }
    fn parse(_: &str, page: u32, _: &[u8]) -> Result<Page, ScraperError> {
        Ok(Page {
            items: Vec::new(),
            total_pages: Some(page),
        })
    }

    static SITE: Site = Site {
        name: "t",
        display_name: Some("Test"),
        domains: &["example.com"],
        hint: "hint",
        routes: &[
            Route::paged(
                "/search",
                PagedRoute::new("検索中", "検索結果", page_url, parse)
                    .stop_when_known()
                    .max_pages(7),
                scrape_fail,
            ),
            Route::items("/works/*", list_one, scrape_fail),
        ],
        creator_page: None,
        creator_icon: None,
    };

    fn input(op: Op, url: &str) -> RunInput {
        RunInput { op, url: url.into() }
    }

    #[test]
    fn routes_dispatch_by_path_in_order() {
        let backend = fn_backend(|_| unreachable!("取得しない"));
        let host = Host::new(&backend);

        match SITE
            .run(&host, input(Op::List, "https://example.com/search?q=a"))
            .unwrap()
        {
            Outcome::Paged(list) => {
                assert_eq!(list.label, "検索中");
                assert!(list.stop_when_known);
                assert!(!list.total_from_first_page);
                assert_eq!(list.max_pages, 7);
                assert!(list.empty_what.contains("検索結果") && list.empty_what.contains("q=a"));
            }
            other => panic!("Pagedのはず: {other:?}"),
        }
        match SITE.run(&host, input(Op::List, "https://example.com/works/1")).unwrap() {
            Outcome::Items { items } => assert_eq!(items[0].url, "https://example.com/works/1"),
            other => panic!("Itemsのはず: {other:?}"),
        }
        assert_eq!(
            SITE.run(&host, input(Op::Scrape, "https://example.com/works/1"))
                .unwrap_err(),
            ScraperError::NotSupported("scrape".into())
        );
        assert!(matches!(
            SITE.run(&host, input(Op::List, "https://example.com/other")),
            Err(ScraperError::UnrecognizedUrl { hint, .. }) if hint == "hint"
        ));
    }

    #[test]
    fn page_functions_are_only_available_for_paged_routes() {
        let page = |url: &str| PageInput {
            url: url.into(),
            page: 3,
        };
        assert_eq!(
            SITE.page_url(&page("https://example.com/search")).unwrap(),
            "https://example.com/search?page=3"
        );
        assert_eq!(
            SITE.parse_page(&page("https://example.com/search"), b"")
                .unwrap()
                .total_pages,
            Some(3)
        );
        assert!(matches!(
            SITE.page_url(&page("https://example.com/works/1")),
            Err(ScraperError::NotSupported(_))
        ));
    }

    fn is_view(url: &str) -> bool {
        url.contains("s=view")
    }
    fn list_view(_: &Host, _: &str) -> Result<Vec<WorkSummary>, ScraperError> {
        Ok(vec![WorkSummary::new("view", "view")])
    }

    #[test]
    fn when_selects_among_routes_sharing_a_path_by_the_whole_url() {
        static QUERY_SITE: Site = Site {
            name: "q",
            display_name: None,
            domains: &["example.com"],
            hint: "hint",
            routes: &[
                Route::items("/index.php", list_view, scrape_fail).when(is_view),
                Route::items("/index.php", list_one, scrape_fail),
            ],
            creator_page: None,
            creator_icon: None,
        };
        let backend = fn_backend(|_| unreachable!("取得しない"));
        let host = Host::new(&backend);
        let title = |url: &str| match QUERY_SITE.run(&host, input(Op::List, url)).unwrap() {
            Outcome::Items { items } => items[0].title.clone(),
            other => panic!("Itemsのはず: {other:?}"),
        };
        assert_eq!(title("https://example.com/index.php?page=post&s=view&id=1"), "view");
        assert_eq!(title("https://example.com/index.php?page=post&s=list"), "one");
    }

    #[test]
    fn info_is_derived_from_the_definition() {
        let info = SITE.info();
        assert_eq!(info.name, "t");
        assert_eq!(info.display_name.as_deref(), Some("Test"));
        assert_eq!(info.domains, vec!["example.com"]);
        assert_eq!(info.creator_page, None);
        assert_eq!(info.creator_icon, None);
    }

    #[test]
    fn plugins_without_the_optional_fields_still_load() {
        // 省略可能な項目を足す前のプラグインが返す情報。
        let info: PluginInfo = serde_json::from_str(r#"{"name":"old","domains":["example.com"]}"#).unwrap();
        assert_eq!((&info.creator_page, &info.display_name), (&None, &None));
        let json = serde_json::to_value(&info).unwrap();
        assert_eq!(json.as_object().unwrap().len(), 2, "宣言しなければ出さない: {json}");
    }

    #[test]
    fn canonicalize_defaults_to_returning_the_url_unchanged() {
        assert_eq!(
            SITE.canonicalize("https://example.com/works/1?utm_source=x").unwrap(),
            "https://example.com/works/1?utm_source=x"
        );
    }

    #[test]
    fn canonicalize_uses_the_matched_routes_override() {
        fn strip_query(url: &str) -> String {
            url.split('?').next().unwrap_or(url).to_string()
        }
        static SITE: Site = Site {
            name: "t2",
            display_name: None,
            domains: &["example.com"],
            hint: "hint",
            routes: &[Route::items("/works/*", list_one, scrape_fail).canonicalize(strip_query)],
            creator_page: None,
            creator_icon: None,
        };
        assert_eq!(
            SITE.canonicalize("https://example.com/works/1?utm_source=x").unwrap(),
            "https://example.com/works/1"
        );
    }

    #[test]
    fn canonicalize_fails_for_an_unrecognized_url() {
        assert!(matches!(
            SITE.canonicalize("https://example.com/other"),
            Err(ScraperError::UnrecognizedUrl { .. })
        ));
    }
}
