//! HTMLを構造体へ直接パースする仕組み(`html_struct!`)。
//!
//! 構造体のフィールドごとに「どの要素から何を取り出すか」を宣言する。フィールドの型が
//! 取り出し方を決める: `String`は必須(無ければパース失敗)、`Option<..>`は任意、
//! `Vec<..>`は複数。入れ子の構造体は`all("css")`で、`FromHtml`を実装した型
//! (`html_struct!`で作ったもの)の一覧として取り出せる。
//!
//! ```ignore
//! html_struct! {
//!     /// 検索結果の1件。
//!     struct Item {
//!         href: String = attr("a.link", "href"),          // 必須
//!         title: Option<String> = text("span.title"),     // 任意
//!         tags: Vec<String> = texts(".tag"),              // 複数
//!     }
//! }
//! html_struct! {
//!     struct Page {
//!         items: Vec<Item> = all("li.item"),              // 入れ子(必須項目の無い要素は飛ばす)
//!         last: Option<u32> = text("a.last"),             // 数値にも読める(u32/i64)
//!     }
//! }
//! let page: Page = host.page(url)?;                       // 取得して構造体へ
//! let items: Vec<Item> = doc.all("li.item");              // 文書内の全要素(必須項目の無いものは飛ばす)
//! ```
//!
//! 取り出し方(`=`の右辺):
//! - `text("css")`/`attr("css", "name")`: 最初にマッチした要素の(テキスト/属性値)。
//! - `texts("css")`/`attrs("css", "name")`: マッチした全要素の(テキスト/属性値)。
//! - `own("name")`/`own_text()`: その構造体の要素自身の(属性値/テキスト)。
//! - `map("css", "name", f)`/`attrs_map("css", "name", f)`: 属性値を`f: fn(&str) -> Option<String>`で
//!   加工する(絶対URL化・IDの取り出しなど)。`f`が`None`を返した値は無いものとして扱う
//!   (`String`のフィールドなら、その要素は`all`で飛ばされる)。
//! - `all("css")`: マッチした全要素を、`Vec<T>`の`T`(`FromHtml`)として(パースできない要素は飛ばす)。
//!   `Option<T>`なら最初にパースできた1件。

use scraper::ElementRef;

use super::{Node, Query, selector};
use crate::ScraperError;

/// HTMLの1つの要素(または文書全体)から構築できる型。[`html_struct!`]が実装する。
pub trait FromHtml: Sized {
    fn from_node(node: &Node<'_>) -> Result<Self, ScraperError>;
}

/// `all("css")`の結果(パース前の要素の並び)。
pub struct Nested<'a>(Vec<Node<'a>>);

/// 取り出した値`Src`を、フィールドの型へ変換する。[`html_struct!`]が使う。
pub trait FromExtract<Src>: Sized {
    fn from_extract(src: Src, field: &str) -> Result<Self, ScraperError>;
}

fn missing(field: &str) -> ScraperError {
    ScraperError::Parse(format!("必須の要素が見つかりません: {field}"))
}

impl FromExtract<Option<String>> for String {
    fn from_extract(src: Option<String>, field: &str) -> Result<Self, ScraperError> {
        src.ok_or_else(|| missing(field))
    }
}

impl FromExtract<Option<String>> for Option<String> {
    fn from_extract(src: Option<String>, _: &str) -> Result<Self, ScraperError> {
        Ok(src)
    }
}

impl FromExtract<Vec<String>> for Vec<String> {
    fn from_extract(src: Vec<String>, _: &str) -> Result<Self, ScraperError> {
        Ok(src)
    }
}

macro_rules! number_fields {
    ($($ty:ty),*) => {$(
        impl FromExtract<Option<String>> for $ty {
            fn from_extract(src: Option<String>, field: &str) -> Result<Self, ScraperError> {
                let text = src.ok_or_else(|| missing(field))?;
                text.trim()
                    .parse()
                    .map_err(|_| ScraperError::Parse(format!("数値として読めません: {field} = '{text}'")))
            }
        }

        /// 数値として読めない値は飛ばす。
        impl FromExtract<Vec<String>> for Vec<$ty> {
            fn from_extract(src: Vec<String>, _: &str) -> Result<Self, ScraperError> {
                Ok(src.iter().filter_map(|text| text.trim().parse().ok()).collect())
            }
        }

        /// 数値として読めない値は、エラーにせず`None`にする。
        impl FromExtract<Option<String>> for Option<$ty> {
            fn from_extract(src: Option<String>, _: &str) -> Result<Self, ScraperError> {
                Ok(src.and_then(|text| text.trim().parse().ok()))
            }
        }
    )*};
}
number_fields!(u32, u64, i64);

impl<T: FromHtml> FromExtract<Nested<'_>> for Vec<T> {
    fn from_extract(src: Nested<'_>, _: &str) -> Result<Self, ScraperError> {
        Ok(src.0.iter().filter_map(|node| T::from_node(node).ok()).collect())
    }
}

impl<T: FromHtml> FromExtract<Nested<'_>> for Option<T> {
    fn from_extract(src: Nested<'_>, _: &str) -> Result<Self, ScraperError> {
        Ok(src.0.iter().find_map(|node| T::from_node(node).ok()))
    }
}

/// `html_struct!`の右辺(取り出し方)の実体。
pub mod extract {
    use super::*;

    pub fn text(node: &Node<'_>, css: &str) -> Option<String> {
        node.text(css)
    }

    pub fn texts(node: &Node<'_>, css: &str) -> Vec<String> {
        node.texts(css)
    }

    pub fn attr(node: &Node<'_>, css: &str, name: &str) -> Option<String> {
        node.attr(css, name)
    }

    pub fn attrs(node: &Node<'_>, css: &str, name: &str) -> Vec<String> {
        node.attrs(css, name)
    }

    pub fn map(node: &Node<'_>, css: &str, name: &str, f: fn(&str) -> Option<String>) -> Option<String> {
        node.attr(css, name).and_then(|value| f(&value))
    }

    pub fn attrs_map(node: &Node<'_>, css: &str, name: &str, f: fn(&str) -> Option<String>) -> Vec<String> {
        node.attrs(css, name).iter().filter_map(|value| f(value)).collect()
    }

    pub fn own(node: &Node<'_>, name: &str) -> Option<String> {
        node.value(name)
    }

    pub fn own_text(node: &Node<'_>) -> Option<String> {
        node.own_text()
    }

    pub fn all<'a>(node: &Node<'a>, css: &str) -> Nested<'a> {
        let elements: Vec<ElementRef<'a>> = node.0.select(&selector(css)).collect();
        Nested(elements.into_iter().map(Node).collect())
    }
}

/// HTMLを構造体へパースする型を定義する(モジュールドキュメント参照)。
#[macro_export]
macro_rules! html_struct {
    (
        $(#[$smeta:meta])*
        $svis:vis struct $name:ident {
            $( $(#[$fmeta:meta])* $fvis:vis $field:ident : $ty:ty = $kind:ident ( $($arg:expr),* $(,)? ) ),* $(,)?
        }
    ) => {
        $(#[$smeta])*
        $svis struct $name {
            $( $(#[$fmeta])* $fvis $field: $ty ),*
        }

        impl $crate::sdk::FromHtml for $name {
            fn from_node(node: &$crate::sdk::Node<'_>) -> Result<Self, $crate::ScraperError> {
                Ok(Self {
                    $( $field: $crate::sdk::FromExtract::from_extract(
                        $crate::sdk::extract::$kind(node, $($arg),*),
                        stringify!($field),
                    )? ),*
                })
            }
        }
    };
}

#[cfg(test)]
mod tests {
    use crate::sdk::{Doc, Query};

    html_struct! {
        #[derive(Debug, Clone, PartialEq)]
        struct Tag {
            name: String = own_text(),
            href: Option<String> = own("href"),
        }
    }

    html_struct! {
        #[derive(Debug, PartialEq)]
        struct Item {
            /// 必須。
            href: String = attr("a.link", "href"),
            title: Option<String> = text("span.title"),
            thumbnail: Option<String> = attr("img", "src"),
            tags: Vec<String> = texts(".tag"),
            links: Vec<Tag> = all("a.tag-link"),
            best: Option<Tag> = all("a.tag-link"),
            pages: Option<u32> = text("span.pages"),
            abs: Option<String> = map("a.link", "href", absolute),
            all_abs: Vec<String> = attrs_map("a", "href", absolute),
            numbers: Vec<u32> = texts(".tag"),
        }
    }

    fn absolute(href: &str) -> Option<String> {
        (!href.is_empty()).then(|| format!("https://x{href}"))
    }

    html_struct! {
        #[derive(Debug)]
        struct Listing {
            heading: String = text("h1"),
            items: Vec<Item> = all("li.item"),
            last_page: Option<u32> = text("a.last"),
            count: u64 = text("span.count"),
        }
    }

    const HTML: &str = r#"
        <h1> 一覧 </h1><span class="count">42</span><a class="last">7</a>
        <ul>
          <li class="item">
            <a class="link" href="/a">A</a><span class="title">作品A</span><img src="a.jpg">
            <i class="tag">t1</i><i class="tag"> </i><i class="tag">t2</i>
            <a class="tag-link" href="/t1">タグ1</a><a class="tag-link">タグ2</a>
            <span class="pages">12</span>
          </li>
          <li class="item"><span class="title">リンク無し(広告など)</span></li>
          <li class="item"><a class="link" href="/b">B</a><span class="pages">x</span></li>
        </ul>"#;

    #[test]
    fn required_optional_multiple_and_nested_fields_are_read_by_type() {
        let listing: Listing = Doc::parse(HTML.as_bytes()).parse_as().unwrap();
        assert_eq!(listing.heading, "一覧");
        assert_eq!(listing.count, 42);
        assert_eq!(listing.last_page, Some(7));

        // 必須の`href`が無い2件目は飛ばされる。
        assert_eq!(listing.items.len(), 2);
        let a = &listing.items[0];
        assert_eq!(a.href, "/a");
        assert_eq!(a.title.as_deref(), Some("作品A"));
        assert_eq!(a.thumbnail.as_deref(), Some("a.jpg"));
        assert_eq!(a.tags, vec!["t1", "t2"], "空のテキストは飛ばす");
        assert_eq!(a.pages, Some(12));
        assert_eq!(a.abs.as_deref(), Some("https://x/a"));
        assert_eq!(
            a.all_abs,
            vec!["https://x/a", "https://x/t1"],
            "hrefの無い<a>とfがNoneの値は飛ばす"
        );
        assert!(a.numbers.is_empty(), "数値として読めないテキストは飛ばす");
        // 入れ子: 自身の属性/テキストを読める。`href`の無いタグも、`href`は任意なので読める。
        assert_eq!(
            a.links,
            vec![
                Tag {
                    name: "タグ1".into(),
                    href: Some("/t1".into())
                },
                Tag {
                    name: "タグ2".into(),
                    href: None
                },
            ]
        );
        assert_eq!(a.best, Some(a.links[0].clone()));

        let b = &listing.items[1];
        assert_eq!((b.href.as_str(), b.title.clone(), b.tags.len()), ("/b", None, 0));
        assert_eq!(b.pages, None, "数値として読めない任意項目はNone");
        assert!(b.links.is_empty() && b.best.is_none());
    }

    #[test]
    fn a_missing_required_field_names_the_field() {
        let err = Doc::parse(b"<span class=count>1</span>")
            .parse_as::<Listing>()
            .unwrap_err();
        assert_eq!(err.to_string(), "parse error: 必須の要素が見つかりません: heading");
    }

    #[test]
    fn a_required_number_that_is_not_a_number_is_an_error() {
        let err = Doc::parse(b"<h1>x</h1><span class=count>many</span>")
            .parse_as::<Listing>()
            .unwrap_err();
        assert!(
            err.to_string().contains("数値として読めません: count = 'many'"),
            "{err}"
        );
    }

    #[test]
    fn all_and_one_work_directly_on_a_document_or_an_element() {
        let doc = Doc::parse(HTML.as_bytes());
        let items: Vec<Item> = doc.all("li.item");
        assert_eq!(items.len(), 2);
        assert_eq!(doc.one::<Item>("li.item").unwrap().href, "/a");
        assert!(doc.one::<Item>("li.nothing").is_none());
        // 要素の内側にも使える(スコープはその要素の中)。
        let hrefs = doc.each("li.item", |li| Some(li.all::<Tag>("a.tag-link").len()));
        assert_eq!(hrefs, vec![2, 0, 0]);
    }
}
