//! ライブラリの検索語の書き方。
//!
//! 検索欄は1つにまとめ、空白で区切った語ごとに探す項目を指定できるようにする。
//!
//! ```text
//! 魔法少女               何も付けない語はタイトル・タグ・作者のどれかに含まれればよい
//! title:魔法 author:山田  項目を指定する(tag: / author: も同様)
//! tag:"Blue Archive"     空白を含む語は "" で囲む
//! -tag:R-18              先頭の - で、その条件に一致する作品を除く
//! tag:=フルカラー         : の直後の = で、部分一致ではなく値全体と一致するものだけ
//! source:alpha          取得元URLに含む(source:=example.com でホスト名と一致)
//! has:video              作品の状態で絞る(-has:video で「動画を含まない」)
//! is:manga               作品種別で絞る
//! ```
//!
//! `has:`・`is:`に書ける値([`SearchFlag`]):
//!
//! - `has:video`(`has:動画`): 動画を含む
//! - `has:description`(`has:概要`): 概要文がある
//! - `has:link`(`has:リンク`): 外部リンクがある
//! - `is:manga`・`is:illustration`・`is:video`(`is:漫画`・`is:イラスト`・`is:動画`): 作品種別
//!
//! 知らない値(`has:foo`)は、他の知らない項目名と同じく1つの語として扱う
//! (値が空の`has:`は入力の途中として無視する)。
//!
//! 項目名は英語(`title`・`tag`・`author`・`source`。`tags`・`creator`・`site`も可)と
//! 日本語(`タイトル`・`タグ`・`作者`・`クリエイター`・`取得元`・`サイト`)のどちらでもよい。日本語入力の
//! まま打てるよう、`:`・`=`・`-`・`"`・空白は全角でも受け付ける。知らない項目名
//! (`Re:ゼロ`のようなタイトルの一部)は、`:`も含めてそのまま1つの語として扱う。
//!
//! 画面側(`apps/fetchtrove-web-ui/src/searchQuery.ts`)にも、検索条件を
//! チップで表示するために同じ解析がある。書き方を変えるときは両方を揃えること。

use super::IndexQuery;
use crate::model::WorkKind;

/// 語を探す項目。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchField {
    /// タイトル・タグ・作者のどれか。
    Any,
    Title,
    Tag,
    Author,
    /// 取得元URL。何も付けない語([`SearchField::Any`])では探さない。
    Source,
}

/// 検索語の1語分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchTerm {
    pub field: SearchField,
    /// 探す文字列(囲みの`"`は除いたもの)。空にはならない。
    pub text: String,
    /// `true`ならこの語に一致する作品を除く。
    pub negated: bool,
    /// `true`なら部分一致ではなく値全体との一致(タグなら、どれか1つのタグ全体。
    /// 取得元なら、URLのホスト名(`www.`を除く)全体)。
    pub exact: bool,
}

/// `has:`・`is:`で指定する、作品の状態での絞り込み。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchFlag {
    /// 動画を含む([`crate::library::WorkEntry::has_video`])。
    HasVideo,
    /// 概要文がある。
    HasDescription,
    /// 外部リンクがある。
    HasLink,
    /// 作品種別。
    Kind(WorkKind),
}

/// `has:`・`is:`の1語分。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FlagTerm {
    pub flag: SearchFlag,
    /// `true`ならこの状態の作品を除く。
    pub negated: bool,
}

/// 検索語を解析した結果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ParsedQuery {
    /// 文字列を探す語。
    pub terms: Vec<SearchTerm>,
    /// 作品の状態で絞る語。
    pub flags: Vec<FlagTerm>,
}

fn flag_named(name: &str, value: &str) -> Option<SearchFlag> {
    let value = value.to_lowercase();
    match (name.to_lowercase().as_str(), value.as_str()) {
        ("has", "video" | "videos" | "動画") => Some(SearchFlag::HasVideo),
        ("has", "description" | "desc" | "概要" | "概要文") => Some(SearchFlag::HasDescription),
        ("has", "link" | "links" | "リンク" | "外部リンク") => Some(SearchFlag::HasLink),
        ("is", "manga" | "漫画" | "マンガ") => Some(SearchFlag::Kind(WorkKind::Manga)),
        ("is", "illustration" | "illust" | "イラスト") => Some(SearchFlag::Kind(WorkKind::Illustration)),
        ("is", "video" | "動画") => Some(SearchFlag::Kind(WorkKind::Video)),
        _ => None,
    }
}

/// 1語分の解析結果。
enum Word {
    Text(SearchTerm),
    Flag(FlagTerm),
}

fn is_quote(c: char) -> bool {
    matches!(c, '"' | '＂' | '“' | '”')
}

fn field_named(name: &str) -> Option<SearchField> {
    match name.to_lowercase().as_str() {
        "title" | "タイトル" => Some(SearchField::Title),
        "tag" | "tags" | "タグ" => Some(SearchField::Tag),
        "author" | "creator" | "作者" | "クリエイター" => Some(SearchField::Author),
        "source" | "site" | "取得元" | "サイト" => Some(SearchField::Source),
        _ => None,
    }
}

/// 空白(引用符の中を除く)で区切った語。引用符は残したまま返す。
fn split_words(text: &str) -> Vec<&str> {
    let mut words = Vec::new();
    let mut start = None;
    let mut quoted = false;
    for (i, c) in text.char_indices() {
        if c.is_whitespace() && !quoted {
            if let Some(s) = start.take() {
                words.push(&text[s..i]);
            }
            continue;
        }
        if start.is_none() {
            start = Some(i);
        }
        if is_quote(c) {
            quoted = !quoted;
        }
    }
    if let Some(s) = start {
        words.push(&text[s..]);
    }
    words
}

/// 1語を解析する。中身が空(`tag:`・`-`だけ等。入力の途中)なら`None`。
fn parse_word(word: &str) -> Option<Word> {
    let mut rest = word;
    let mut negated = false;
    if let Some(c) = rest.chars().next()
        && matches!(c, '-' | '－')
    {
        negated = true;
        rest = &rest[c.len_utf8()..];
    }
    if let Some((i, c)) = rest.char_indices().find(|(_, c)| matches!(c, ':' | '：'))
        && matches!(rest[..i].to_lowercase().as_str(), "has" | "is")
    {
        let value = rest[i + c.len_utf8()..].replace(is_quote, "");
        let value = value.trim();
        if value.is_empty() {
            return None;
        }
        if let Some(flag) = flag_named(&rest[..i], value) {
            return Some(Word::Flag(FlagTerm { flag, negated }));
        }
    }
    let mut field = SearchField::Any;
    let mut exact = false;
    if let Some((i, c)) = rest
        .char_indices()
        .find(|(_, c)| matches!(c, ':' | '：' | '"' | '＂' | '“' | '”'))
        && matches!(c, ':' | '：')
        && let Some(named) = field_named(&rest[..i])
    {
        field = named;
        rest = &rest[i + c.len_utf8()..];
        if let Some(c) = rest.chars().next()
            && matches!(c, '=' | '＝')
        {
            exact = true;
            rest = &rest[c.len_utf8()..];
        }
    }
    let text: String = rest.chars().filter(|c| !is_quote(*c)).collect();
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    Some(Word::Text(SearchTerm {
        field,
        text: text.to_string(),
        negated,
        exact,
    }))
}

/// 検索語`text`を語ごとに分けて解析する(書き方はモジュールの説明を参照)。
pub fn parse(text: &str) -> ParsedQuery {
    let mut parsed = ParsedQuery::default();
    for word in split_words(text).into_iter().filter_map(parse_word) {
        match word {
            Word::Text(term) => parsed.terms.push(term),
            Word::Flag(flag) => parsed.flags.push(flag),
        }
    }
    parsed
}

/// `query`の検索語([`IndexQuery::title`])と、タグの絞り込み([`IndexQuery::tags`]。
/// 以前の別欄のタグ検索。`tag:`の語と同じ扱い)をまとめた語。
pub(super) fn terms_of(query: &IndexQuery) -> Vec<SearchTerm> {
    let mut terms = query.title.as_deref().map(parse).unwrap_or_default().terms;
    terms.extend(
        query
            .tags
            .iter()
            .map(|tag| tag.trim())
            .filter(|tag| !tag.is_empty())
            .map(|tag| SearchTerm {
                field: SearchField::Tag,
                text: tag.to_string(),
                negated: false,
                exact: false,
            }),
    );
    terms
}

/// `query`の検索語のうち、作品の状態で絞る語(`has:`・`is:`)。
pub(super) fn flags_of(query: &IndexQuery) -> Vec<FlagTerm> {
    query.title.as_deref().map(parse).unwrap_or_default().flags
}

#[cfg(test)]
mod tests {
    use super::*;

    fn term(field: SearchField, text: &str, negated: bool, exact: bool) -> SearchTerm {
        SearchTerm {
            field,
            text: text.to_string(),
            negated,
            exact,
        }
    }

    #[test]
    fn plain_words_search_every_field() {
        assert_eq!(
            parse("  魔法少女　まどか ").terms,
            vec![
                term(SearchField::Any, "魔法少女", false, false),
                term(SearchField::Any, "まどか", false, false),
            ]
        );
        assert_eq!(parse("   "), ParsedQuery::default());
    }

    #[test]
    fn fields_are_given_by_english_or_japanese_names() {
        assert_eq!(
            parse("title:魔法 TAG:アニメ creator:山田 作者：田中 タグ:x tags:y").terms,
            vec![
                term(SearchField::Title, "魔法", false, false),
                term(SearchField::Tag, "アニメ", false, false),
                term(SearchField::Author, "山田", false, false),
                term(SearchField::Author, "田中", false, false),
                term(SearchField::Tag, "x", false, false),
                term(SearchField::Tag, "y", false, false),
            ]
        );
        assert_eq!(
            parse("source:alpha -SITE:=example.com 取得元：x サイト:y").terms,
            vec![
                term(SearchField::Source, "alpha", false, false),
                term(SearchField::Source, "example.com", true, true),
                term(SearchField::Source, "x", false, false),
                term(SearchField::Source, "y", false, false),
            ]
        );
    }

    #[test]
    fn quotes_keep_spaces_and_unknown_fields_are_plain_words() {
        assert_eq!(
            parse(r#"tag:"Blue Archive" "a b" Re:ゼロ http://x"#).terms,
            vec![
                term(SearchField::Tag, "Blue Archive", false, false),
                term(SearchField::Any, "a b", false, false),
                term(SearchField::Any, "Re:ゼロ", false, false),
                term(SearchField::Any, "http://x", false, false),
            ]
        );
        assert_eq!(
            parse("tag:“全角 引用”").terms,
            vec![term(SearchField::Tag, "全角 引用", false, false)]
        );
        assert_eq!(
            parse(r#"tag:"閉じていない"#).terms,
            vec![term(SearchField::Tag, "閉じていない", false, false)]
        );
    }

    #[test]
    fn minus_excludes_and_equals_matches_the_whole_value() {
        assert_eq!(
            parse("-tag:R-18 －作者:x tag:=フルカラー -\"-a\" a-b").terms,
            vec![
                term(SearchField::Tag, "R-18", true, false),
                term(SearchField::Author, "x", true, false),
                term(SearchField::Tag, "フルカラー", false, true),
                term(SearchField::Any, "-a", true, false),
                term(SearchField::Any, "a-b", false, false),
            ]
        );
    }

    #[test]
    fn empty_words_are_ignored() {
        assert_eq!(parse("tag: - \"\" title:= -tag:"), ParsedQuery::default());
    }

    #[test]
    fn has_and_is_filter_by_the_state_of_works() {
        let flag = |flag, negated| FlagTerm { flag, negated };
        assert_eq!(
            parse("has:video -HAS：動画 has:\"概要\" -has:link is:漫画 IS:illust is:video 魔法 has:foo is:"),
            ParsedQuery {
                terms: vec![
                    term(SearchField::Any, "魔法", false, false),
                    term(SearchField::Any, "has:foo", false, false),
                ],
                flags: vec![
                    flag(SearchFlag::HasVideo, false),
                    flag(SearchFlag::HasVideo, true),
                    flag(SearchFlag::HasDescription, false),
                    flag(SearchFlag::HasLink, true),
                    flag(SearchFlag::Kind(WorkKind::Manga), false),
                    flag(SearchFlag::Kind(WorkKind::Illustration), false),
                    flag(SearchFlag::Kind(WorkKind::Video), false),
                ],
            }
        );
    }
}
