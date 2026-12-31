//! プラグインが「ページをパースしてURLを返す」ための道具(フィーチャ`sdk`)。
//! HTMLの検索([`Query`])、URLの操作([`url`])、取得+解析の一括([`Host::html`]/
//! [`Host::json`])。プラグインは`scraper`/`url`クレートを直接使わなくてよい。

mod html_struct;

use scraper::{ElementRef, Html, Selector};

pub use html_struct::{FromExtract, FromHtml, Nested, extract};

use crate::{Host, ImageRef, ScraperError};

fn selector(css: &str) -> Selector {
    // セレクタはプラグインのソースに書かれた定数なので、不正ならプログラムのバグ。
    Selector::parse(css).unwrap_or_else(|e| panic!("不正なCSSセレクタ '{css}': {e}"))
}

fn text_of(el: ElementRef<'_>) -> Option<String> {
    let text = el.text().collect::<String>().trim().to_string();
    (!text.is_empty()).then_some(text)
}

/// HTMLの検索。[`Doc`](文書全体)と[`Node`](1つの要素の内側)で共通に使える。
/// 見つからない/空の場合は`None`や空の`Vec`を返す(エラーにはしない)。
pub trait Query {
    fn root(&self) -> ElementRef<'_>;

    /// `css`にマッチする最初の要素の、前後の空白を除いたテキスト(空なら`None`)。
    fn text(&self, css: &str) -> Option<String> {
        self.root().select(&selector(css)).next().and_then(text_of)
    }

    /// `css`にマッチする全要素の、空でないテキスト。
    fn texts(&self, css: &str) -> Vec<String> {
        self.root().select(&selector(css)).filter_map(text_of).collect()
    }

    /// `css`にマッチする最初の要素の属性値。
    fn attr(&self, css: &str, name: &str) -> Option<String> {
        self.root()
            .select(&selector(css))
            .next()
            .and_then(|el| el.value().attr(name))
            .map(str::to_string)
    }

    /// `css`にマッチする全要素の属性値(属性を持たない要素は飛ばす)。
    fn attrs(&self, css: &str, name: &str) -> Vec<String> {
        self.root()
            .select(&selector(css))
            .filter_map(|el| el.value().attr(name))
            .map(str::to_string)
            .collect()
    }

    /// `css`にマッチする全要素を`T`(`html_struct!`で作った型)として読む。必須の項目が
    /// 無い要素(広告など関係のない要素)は飛ばす。
    fn all<T: FromHtml>(&self, css: &str) -> Vec<T> {
        self.root()
            .select(&selector(css))
            .filter_map(|el| T::from_node(&Node(el)).ok())
            .collect()
    }

    /// `css`にマッチする要素のうち、最初に`T`として読めたもの。
    fn one<T: FromHtml>(&self, css: &str) -> Option<T> {
        self.root()
            .select(&selector(css))
            .find_map(|el| T::from_node(&Node(el)).ok())
    }

    /// `css`にマッチする各要素に`f`を適用し、`Some`だった結果を集める。
    fn each<T>(&self, css: &str, mut f: impl FnMut(Node<'_>) -> Option<T>) -> Vec<T> {
        self.root()
            .select(&selector(css))
            .filter_map(|el| f(Node(el)))
            .collect()
    }
}

/// パース済みのHTML文書。
pub struct Doc(Html);

impl Doc {
    /// 本文(UTF-8。不正なバイトは置換する)をHTMLとしてパースする。
    pub fn parse(body: &[u8]) -> Self {
        Self(Html::parse_document(&String::from_utf8_lossy(body)))
    }

    /// 文書全体を`T`(`html_struct!`で作った型)として読む。必須の項目が無ければエラー。
    pub fn parse_as<T: FromHtml>(&self) -> Result<T, ScraperError> {
        T::from_node(&Node(self.0.root_element()))
    }
}

impl Query for Doc {
    fn root(&self) -> ElementRef<'_> {
        self.0.root_element()
    }
}

/// HTML中の1つの要素。
pub struct Node<'a>(ElementRef<'a>);

impl Node<'_> {
    /// この要素自身の属性値。
    pub fn value(&self, name: &str) -> Option<String> {
        self.0.value().attr(name).map(str::to_string)
    }

    /// この要素の、前後の空白を除いたテキスト(空なら`None`)。
    pub fn own_text(&self) -> Option<String> {
        text_of(self.0)
    }
}

impl Query for Node<'_> {
    fn root(&self) -> ElementRef<'_> {
        self.0
    }
}

/// JSONの本文を型に読み込む。
pub fn parse_json<T: serde::de::DeserializeOwned>(body: &[u8]) -> Result<T, ScraperError> {
    serde_json::from_slice(body).map_err(|e| ScraperError::Parse(e.to_string()))
}

impl Host<'_> {
    /// `url`を取得してHTMLとしてパースする。
    pub fn html(&self, url: &str) -> Result<Doc, ScraperError> {
        self.fetch(url).map(|body| Doc::parse(&body))
    }

    /// `url`を取得し、HTMLを`T`(`html_struct!`で作った型)として読む。
    pub fn page<T: FromHtml>(&self, url: &str) -> Result<T, ScraperError> {
        self.html(url)?.parse_as()
    }

    /// `url`を取得してJSONとして読み込む。
    pub fn json<T: serde::de::DeserializeOwned>(&self, url: &str) -> Result<T, ScraperError> {
        parse_json(&self.fetch(url)?)
    }
}

impl ImageRef {
    /// URLの最後のパス要素をファイル名にした画像(無ければ`page`)。
    pub fn from_url(url: impl Into<String>) -> Self {
        let url = url.into();
        let file_name = url::file_name(&url).unwrap_or_else(|| "page".to_string());
        Self::new(url, file_name)
    }
}

/// URL文字列の操作。
pub mod url {
    use ::url::Url;

    /// クエリパラメータ`key`の値。
    pub fn query(url: &str, key: &str) -> Option<String> {
        let parsed = Url::parse(url).ok()?;
        parsed
            .query_pairs()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.into_owned())
    }

    /// クエリパラメータ`key`を`value`にしたURL(`None`なら`key`を取り除く)。
    /// 他のパラメータの順序は保たれる。URLとして解釈できなければそのまま返す。
    pub fn set_query(url: &str, key: &str, value: Option<&str>) -> String {
        let Ok(mut parsed) = Url::parse(url) else {
            return url.to_string();
        };
        let mut pairs: Vec<(String, String)> = parsed
            .query_pairs()
            .filter(|(k, _)| k != key)
            .map(|(k, v)| (k.into_owned(), v.into_owned()))
            .collect();
        if let Some(value) = value {
            pairs.push((key.to_string(), value.to_string()));
        }
        if pairs.is_empty() {
            parsed.set_query(None);
        } else {
            parsed.query_pairs_mut().clear().extend_pairs(pairs);
        }
        parsed.to_string()
    }

    /// `page`クエリを`page`にしたURL(1ページ目は`page`クエリを付けない)。
    pub fn with_page(url: &str, page: u32) -> String {
        set_query(url, "page", (page > 1).then(|| page.to_string()).as_deref())
    }

    /// `base`基準で`href`(相対URL可)を絶対URLにする。
    pub fn join(base: &str, href: &str) -> Option<String> {
        Url::parse(base).ok()?.join(href).ok().map(Into::into)
    }

    /// URLのホスト名。
    pub fn host(url: &str) -> Option<String> {
        Url::parse(url).ok()?.host_str().map(str::to_string)
    }

    /// URLの最後のパス要素(空なら`None`)。
    pub fn file_name(url: &str) -> Option<String> {
        let parsed = Url::parse(url).ok()?;
        parsed
            .path_segments()?
            .next_back()
            .filter(|name| !name.is_empty())
            .map(str::to_string)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HTML: &str = r#"
        <h1 class="t"> 題名 </h1>
        <ul>
          <li class="item"><a href="/a">A</a><img src="a.jpg"></li>
          <li class="item"><a href="/b"> </a></li>
          <li class="item"><a>no href</a></li>
        </ul>"#;

    #[test]
    fn query_finds_text_and_attributes_and_ignores_blank_matches() {
        let doc = Doc::parse(HTML.as_bytes());
        assert_eq!(doc.text("h1.t").as_deref(), Some("題名"));
        assert_eq!(doc.text("h2"), None);
        assert_eq!(doc.texts("li a"), vec!["A", "no href"], "空のテキストは飛ばす");
        assert_eq!(doc.attr("img", "src").as_deref(), Some("a.jpg"));
        assert_eq!(doc.attrs("li a", "href"), vec!["/a", "/b"]);
    }

    #[test]
    fn each_scopes_queries_to_the_element_and_skips_none() {
        let doc = Doc::parse(HTML.as_bytes());
        let hrefs = doc.each("li.item", |li| Some((li.attr("a", "href")?, li.attr("img", "src"))));
        assert_eq!(
            hrefs,
            vec![("/a".to_string(), Some("a.jpg".to_string())), ("/b".to_string(), None)]
        );
        let texts = doc.each("li.item a", |a| a.own_text());
        assert_eq!(texts, vec!["A", "no href"]);
        assert_eq!(doc.each("li.item a", |a| a.value("href")), vec!["/a", "/b"]);
    }

    #[test]
    fn url_helpers() {
        assert_eq!(url::query("https://x/a?uuid=1&type=prev", "uuid").as_deref(), Some("1"));
        assert_eq!(url::query("https://x/a", "uuid"), None);
        assert_eq!(
            url::set_query("https://x/s?type=1&id=2&page=3", "page", Some("5")),
            "https://x/s?type=1&id=2&page=5"
        );
        assert_eq!(
            url::set_query("https://x/s?type=1&page=3", "page", None),
            "https://x/s?type=1"
        );
        assert_eq!(url::set_query("https://x/s?page=3", "page", None), "https://x/s");
        assert_eq!(url::with_page("https://x/s?a=1&page=3", 1), "https://x/s?a=1");
        assert_eq!(url::with_page("https://x/s?a=1", 4), "https://x/s?a=1&page=4");
        assert_eq!(
            url::join("https://x/a/b", "../c.jpg").as_deref(),
            Some("https://x/c.jpg")
        );
        assert_eq!(url::file_name("https://x/a/b.png?x=1").as_deref(), Some("b.png"));
        assert_eq!(url::file_name("https://x/a/"), None);
        assert_eq!(ImageRef::from_url("https://x/a/").file_name, "page");
    }
}
