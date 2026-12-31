//! OPDS (Open Publication Distribution System) 1.2 カタログのAtom XML生成。
//! KOReader/Chunky/Panels/Tachiyomi(Mihon)といった既存のOPDSクライアントから、
//! このアプリを素通しでカタログとして開けるようにする。
//!
//! ここでは実際のファイルI/O・DB・axumのハンドラ引数を一切知らない、
//! 入力(プレーンな構造体)→出力(XML文字列)だけの純粋関数として実装する
//! (`cbz.rs::comic_info_xml`と同じ理由: ハンドラ側のasync/DB呼び出しから
//! 切り離すことでユニットテストしやすくする)。
//!
//! 仕様: <https://specs.opds.io/opds-1.2>

use quick_xml::Writer;
use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, BytesText, Event};

use crate::handlers::library::thumbnail_url_for;

/// 一覧ページあたりの件数。大きめのライブラリ(数千〜数万冊)でも
/// 1回のレスポンスが肥大化しすぎないようにする(OPDSクライアント側の
/// パース負荷・メモリ使用量にも配慮)。
pub const ENTRIES_PER_PAGE: usize = 50;

/// ナビゲーションフィード(`/opds`)に載せる、ライブラリルート1件分。
pub struct OpdsRoot {
    /// `/opds/library?dir=`に渡すクエリ値(サーバー側の絶対パス文字列)。
    pub dir: String,
    /// 表示名(パスの末尾コンポーネント)。
    pub title: String,
}

/// 取得元グループフィード(`/opds/library`)に載せる作品1件分。
pub struct OpdsWorkEntry {
    /// `path`/`dir`クエリに渡す値(`fetchtrove::library::WorkEntry::path`の文字列表現)。
    pub path: String,
    pub title: String,
    pub author: Option<String>,
    pub tags: Vec<String>,
    pub page_count: usize,
    /// 作品のmtime(unix秒)。`<updated>`に使う。
    pub added_at: i64,
    /// ページが1枚以上あればサムネイルURLを発行できる
    /// (`handlers/library.rs`の`thumbnail_url`と同じ条件)。
    pub has_thumbnail: bool,
    /// 作品のファイルのバイト数。分かれば`<link length="...">`に載せる。
    pub size_bytes: Option<u64>,
}

/// XML 1.0 で許可されない生の制御文字を取り除く。`&`/`<`/`>`等は
/// `BytesText`/`push_attribute`が自動でエスケープしてくれるが、
/// (スクレイプ元サイトのエンコーディング崩れ等に由来すると見られる)
/// バックスペース等の制御文字はエスケープしても依然としてXML上は不正
/// (`PCDATA invalid Char`)なままなので、書き込み前に除去しておく必要が
/// ある。実際にこのアプリで収集した約8000件のタイトルの中で発生を確認
/// 済み(該当タイトルを含むフィードがOPDSクライアント側でパース不能に
/// なっていた)。
fn xml_safe(s: &str) -> std::borrow::Cow<'_, str> {
    if s.chars().all(is_xml_safe_char) {
        std::borrow::Cow::Borrowed(s)
    } else {
        std::borrow::Cow::Owned(s.chars().filter(|&c| is_xml_safe_char(c)).collect())
    }
}

fn is_xml_safe_char(c: char) -> bool {
    matches!(c, '\u{9}' | '\u{A}' | '\u{D}')
        || ('\u{20}'..='\u{D7FF}').contains(&c)
        || ('\u{E000}'..='\u{FFFD}').contains(&c)
        || ('\u{10000}'..='\u{10FFFF}').contains(&c)
}

fn write_text_element<W: std::io::Write>(writer: &mut Writer<W>, name: &str, text: &str) -> quick_xml::Result<()> {
    writer.write_event(Event::Start(BytesStart::new(name)))?;
    writer.write_event(Event::Text(BytesText::new(&xml_safe(text))))?;
    writer.write_event(Event::End(BytesEnd::new(name)))?;
    Ok(())
}

/// unix秒をAtomの`<updated>`が要求するRFC3339形式(`2024-01-02T03:04:05Z`)へ。
/// 変換に失敗する(範囲外・異常値)場合はUNIXエポックにフォールバックする
/// (`<updated>`を1件欠かすよりは、多少不正確でも常に妥当なXMLを返す方を優先)。
fn rfc3339(unix_secs: i64) -> String {
    use time::OffsetDateTime;
    use time::format_description::well_known::Rfc3339;
    OffsetDateTime::from_unix_timestamp(unix_secs)
        .ok()
        .and_then(|t| t.format(&Rfc3339).ok())
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

/// `self_kind`は`"navigation"`または`"acquisition"`。フィード共通の
/// ヘッダー部(`<id>`/`<title>`/`<updated>`/`<author>`/`self`・`start`リンク)を書く。
fn write_feed_head<W: std::io::Write>(
    writer: &mut Writer<W>,
    id: &str,
    title: &str,
    self_href: &str,
    self_kind: &str,
) -> quick_xml::Result<()> {
    write_text_element(writer, "id", id)?;
    write_text_element(writer, "title", title)?;
    write_text_element(writer, "updated", &rfc3339(now_unix()))?;

    writer.write_event(Event::Start(BytesStart::new("author")))?;
    write_text_element(writer, "name", "FetchTrove")?;
    writer.write_event(Event::End(BytesEnd::new("author")))?;

    write_link(writer, "self", self_href, &opds_type(self_kind))?;
    write_link(writer, "start", "/api/opds", &opds_type("navigation"))?;
    Ok(())
}

fn opds_type(kind: &str) -> String {
    format!("application/atom+xml;profile=opds-catalog;kind={kind}")
}

fn write_link<W: std::io::Write>(
    writer: &mut Writer<W>,
    rel: &str,
    href: &str,
    mime_type: &str,
) -> quick_xml::Result<()> {
    let mut link = BytesStart::new("link");
    link.push_attribute(("rel", rel));
    link.push_attribute(("href", href));
    link.push_attribute(("type", mime_type));
    writer.write_event(Event::Empty(link))
}

fn now_unix() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// ルートのナビゲーションフィード(`GET /opds`)。各ライブラリルートへの
/// リンクを1エントリずつ並べる。
pub fn navigation_feed(roots: &[OpdsRoot]) -> anyhow::Result<String> {
    let mut buf = Vec::new();
    let mut writer = Writer::new_with_indent(&mut buf, b' ', 2);

    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;

    let mut feed = BytesStart::new("feed");
    feed.push_attribute(("xmlns", "http://www.w3.org/2005/Atom"));
    feed.push_attribute(("xmlns:opds", "http://opds-spec.org/2010/catalog"));
    writer.write_event(Event::Start(feed))?;

    // `urn:comic-scraper:`は旧名のまま。変えると、OPDSリーダーが別の作品として扱う。
    write_feed_head(
        &mut writer,
        "urn:comic-scraper:opds:root",
        "FetchTrove",
        "/api/opds",
        "navigation",
    )?;
    write_link(
        &mut writer,
        "search",
        "/api/opds/search.xml",
        "application/opensearchdescription+xml",
    )?;

    for root in roots {
        let href = format!("/api/opds/library?dir={}", urlencoding::encode(&root.dir));
        writer.write_event(Event::Start(BytesStart::new("entry")))?;
        write_text_element(
            &mut writer,
            "id",
            &format!("urn:comic-scraper:opds:dir:{}", urlencoding::encode(&root.dir)),
        )?;
        write_text_element(&mut writer, "title", &root.title)?;
        write_text_element(&mut writer, "updated", &rfc3339(now_unix()))?;
        write_text_element(&mut writer, "content", &format!("{} フォルダ内の作品", root.title))?;
        write_link(&mut writer, "subsection", &href, &opds_type("acquisition"))?;
        writer.write_event(Event::End(BytesEnd::new("entry")))?;
    }

    writer.write_event(Event::End(BytesEnd::new("feed")))?;
    Ok(String::from_utf8(buf)?)
}

/// 取得元フォルダ1件分の作品一覧を返すアクイジションフィード
/// (`GET /opds/library?dir=...`)。`page`は1始まり。`query`が指定されて
/// いれば検索結果である旨をタイトルに反映する(実際の絞り込みは呼び出し側
/// (ハンドラ)が行い、ここには絞り込み済みの`entries`と
/// 全件数`total_matching`が渡される)。
pub fn acquisition_feed(
    dir: &str,
    dir_title: &str,
    entries: &[OpdsWorkEntry],
    page: usize,
    total_matching: usize,
    query: Option<&str>,
) -> anyhow::Result<String> {
    let mut buf = Vec::new();
    let mut writer = Writer::new_with_indent(&mut buf, b' ', 2);

    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;

    let mut feed = BytesStart::new("feed");
    feed.push_attribute(("xmlns", "http://www.w3.org/2005/Atom"));
    feed.push_attribute(("xmlns:opds", "http://opds-spec.org/2010/catalog"));
    feed.push_attribute(("xmlns:opensearch", "http://a9.com/-/spec/opensearch/1.1/"));
    writer.write_event(Event::Start(feed))?;

    let encoded_dir = urlencoding::encode(dir).into_owned();
    let query_suffix = query
        .map(|q| format!("&q={}", urlencoding::encode(q)))
        .unwrap_or_default();
    let self_href = format!("/api/opds/library?dir={encoded_dir}&page={page}{query_suffix}");
    let title = match query {
        Some(q) if !q.is_empty() => format!("{dir_title} - \"{q}\"の検索結果"),
        _ => dir_title.to_string(),
    };

    write_feed_head(
        &mut writer,
        &format!("urn:comic-scraper:opds:dir:{encoded_dir}"),
        &title,
        &self_href,
        "acquisition",
    )?;
    write_link(&mut writer, "up", "/api/opds", &opds_type("navigation"))?;

    write_text_element(&mut writer, "opensearch:totalResults", &total_matching.to_string())?;
    write_text_element(&mut writer, "opensearch:itemsPerPage", &ENTRIES_PER_PAGE.to_string())?;
    write_text_element(
        &mut writer,
        "opensearch:startIndex",
        &((page.saturating_sub(1)) * ENTRIES_PER_PAGE + 1).to_string(),
    )?;

    let last_page = total_matching.div_ceil(ENTRIES_PER_PAGE).max(1);
    if page > 1 {
        let href = format!("/api/opds/library?dir={encoded_dir}&page={}{query_suffix}", page - 1);
        write_link(&mut writer, "previous", &href, &opds_type("acquisition"))?;
        let first_href = format!("/api/opds/library?dir={encoded_dir}&page=1{query_suffix}");
        write_link(&mut writer, "first", &first_href, &opds_type("acquisition"))?;
    }
    if page < last_page {
        let href = format!("/api/opds/library?dir={encoded_dir}&page={}{query_suffix}", page + 1);
        write_link(&mut writer, "next", &href, &opds_type("acquisition"))?;
        let last_href = format!("/api/opds/library?dir={encoded_dir}&page={last_page}{query_suffix}");
        write_link(&mut writer, "last", &last_href, &opds_type("acquisition"))?;
    }

    for entry in entries {
        write_work_entry(&mut writer, entry)?;
    }

    writer.write_event(Event::End(BytesEnd::new("feed")))?;
    Ok(String::from_utf8(buf)?)
}

fn write_work_entry<W: std::io::Write>(writer: &mut Writer<W>, entry: &OpdsWorkEntry) -> quick_xml::Result<()> {
    let encoded_path = urlencoding::encode(&entry.path).into_owned();

    writer.write_event(Event::Start(BytesStart::new("entry")))?;
    write_text_element(writer, "id", &format!("urn:comic-scraper:opds:comic:{encoded_path}"))?;
    write_text_element(writer, "title", &entry.title)?;
    write_text_element(writer, "updated", &rfc3339(entry.added_at))?;

    if let Some(author) = &entry.author {
        writer.write_event(Event::Start(BytesStart::new("author")))?;
        write_text_element(writer, "name", author)?;
        writer.write_event(Event::End(BytesEnd::new("author")))?;
    }

    let mut summary_parts = vec![format!("{}ページ", entry.page_count)];
    if !entry.tags.is_empty() {
        summary_parts.push(entry.tags.join(", "));
    }
    write_text_element(writer, "content", &summary_parts.join(" / "))?;

    if !entry.tags.is_empty() {
        for tag in &entry.tags {
            let tag = xml_safe(tag);
            let mut category = BytesStart::new("category");
            category.push_attribute(("term", tag.as_ref()));
            category.push_attribute(("label", tag.as_ref()));
            writer.write_event(Event::Empty(category))?;
        }
    }

    if entry.has_thumbnail {
        let thumb_href = thumbnail_url_for(&entry.path, entry.added_at, entry.page_count);
        write_link(writer, "http://opds-spec.org/image", &thumb_href, "image/jpeg")?;
        write_link(
            writer,
            "http://opds-spec.org/image/thumbnail",
            &thumb_href,
            "image/jpeg",
        )?;
    }

    // 画像だけの作品フォルダは、閲覧アプリで開けるようcbzにまとめて渡す。
    let as_cbz = if entry.path.to_ascii_lowercase().ends_with(".cbz") {
        ""
    } else {
        "&format=cbz"
    };
    let acquisition_href = format!("/api/work/download?path={encoded_path}{as_cbz}");
    let mut link = BytesStart::new("link");
    link.push_attribute(("rel", "http://opds-spec.org/acquisition"));
    link.push_attribute(("href", acquisition_href.as_str()));
    link.push_attribute(("type", "application/vnd.comicbook+zip"));
    if let Some(size) = entry.size_bytes {
        link.push_attribute(("length", size.to_string().as_str()));
    }
    writer.write_event(Event::Empty(link))?;

    writer.write_event(Event::End(BytesEnd::new("entry")))?;
    Ok(())
}

/// OpenSearchディスクリプタ(`GET /opds/search.xml`)。OPDSクライアントに
/// このカタログで検索ができることを伝える(検索語の書き方は`GET /api/library`の`q`と同じ)。
pub fn opensearch_description() -> anyhow::Result<String> {
    let mut buf = Vec::new();
    let mut writer = Writer::new_with_indent(&mut buf, b' ', 2);

    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("UTF-8"), None)))?;

    let mut root = BytesStart::new("OpenSearchDescription");
    root.push_attribute(("xmlns", "http://a9.com/-/spec/opensearch/1.1/"));
    writer.write_event(Event::Start(root))?;

    write_text_element(&mut writer, "ShortName", "FetchTrove")?;
    write_text_element(
        &mut writer,
        "Description",
        "FetchTroveのライブラリをタイトル・タグ・作者で検索",
    )?;
    write_text_element(&mut writer, "InputEncoding", "UTF-8")?;

    let mut url = BytesStart::new("Url");
    url.push_attribute(("type", "application/atom+xml;profile=opds-catalog;kind=acquisition"));
    url.push_attribute(("template", "/api/opds/library?dir={searchTerms}&q={searchTerms}"));
    writer.write_event(Event::Empty(url))?;

    writer.write_event(Event::End(BytesEnd::new("OpenSearchDescription")))?;
    Ok(String::from_utf8(buf)?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn navigation_feed_lists_each_root_as_a_subsection_entry() {
        let roots = vec![
            OpdsRoot {
                dir: "F:\\output".to_string(),
                title: "output".to_string(),
            },
            OpdsRoot {
                dir: "F:\\archive".to_string(),
                title: "archive".to_string(),
            },
        ];
        let xml = navigation_feed(&roots).unwrap();

        assert!(xml.contains("<title>FetchTrove</title>"));
        assert!(xml.contains("<title>output</title>"));
        assert!(xml.contains("<title>archive</title>"));
        assert_eq!(xml.matches("rel=\"subsection\"").count(), 2);
        assert!(xml.contains("dir=F%3A%5Coutput"));
        // XML宣言・feed/xmlns等の骨格が壊れていないこと。
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("xmlns=\"http://www.w3.org/2005/Atom\""));
    }

    #[test]
    fn acquisition_feed_strips_xml_illegal_control_characters() {
        // 実際にライブラリ内のタイトルで発生を確認したケース: スクレイプ元
        // サイトのエンコーディング崩れ等に由来すると見られる生の制御文字
        // (ここではバックスペース U+0008)がタイトルに混入すると、
        // エスケープしても`&`等と違ってXML上はそのまま不正のままになる
        // (`PCDATA invalid Char value 8`)。除去されていることを確認する。
        let entries = vec![OpdsWorkEntry {
            path: "output/broken.cbz".to_string(),
            title: "壊れた\u{8}タイトル".to_string(),
            author: Some("author\u{8}name".to_string()),
            tags: vec!["tag\u{8}with\u{1}control".to_string()],
            page_count: 1,
            added_at: 0,
            has_thumbnail: false,
            size_bytes: None,
        }];
        let xml = acquisition_feed("output", "output", &entries, 1, 1, None).unwrap();

        assert!(!xml.contains('\u{8}'));
        assert!(!xml.contains('\u{1}'));
        assert!(xml.contains("壊れたタイトル"));
        assert!(xml.contains("authorname"));
        assert!(xml.contains("tagwithcontrol"));
    }

    #[test]
    fn acquisition_feed_escapes_special_characters_in_titles_and_tags() {
        let entries = vec![OpdsWorkEntry {
            path: "output/A&B <test>.cbz".to_string(),
            title: "A&B <Test> \"Title\"".to_string(),
            author: Some("作者&名前".to_string()),
            tags: vec!["tag&1".to_string(), "tag<2>".to_string()],
            page_count: 20,
            added_at: 0,
            has_thumbnail: true,
            size_bytes: Some(12345),
        }];
        let xml = acquisition_feed("output", "output", &entries, 1, 1, None).unwrap();

        // quick-xmlの`BytesText`が自動エスケープするため、生の`&`/`<`/`>`が
        // テキストノードに残っていないこと(壊れたXMLでないこと)を確認する。
        assert!(!xml.contains("A&B <Test>"));
        assert!(xml.contains("A&amp;B &lt;Test&gt;"));
        assert!(xml.contains("作者&amp;名前"));
        // 属性値(category term/label)も同様にエスケープされること。
        assert!(xml.contains("term=\"tag&amp;1\""));
        assert!(xml.contains("href=\"/api/work/download?path=output%2FA%26B%20%3Ctest%3E.cbz\""));
        assert!(xml.contains("length=\"12345\""));
        assert!(xml.contains("http://opds-spec.org/image"));
    }

    #[test]
    fn acquisition_feed_paging_links_respect_boundaries() {
        let entries: Vec<OpdsWorkEntry> = Vec::new();

        // 1ページ目・複数ページある場合: previous/firstは出ず、next/lastは出る。
        let xml = acquisition_feed("output", "output", &entries, 1, 120, None).unwrap();
        assert!(!xml.contains("rel=\"previous\""));
        assert!(!xml.contains("rel=\"first\""));
        assert!(xml.contains("rel=\"next\""));
        assert!(xml.contains("rel=\"last\""));
        assert!(xml.contains("page=3")); // 120件 / 50件区切り = 3ページ

        // 最終ページ: next/lastは出ず、previous/firstは出る。
        let xml = acquisition_feed("output", "output", &entries, 3, 120, None).unwrap();
        assert!(xml.contains("rel=\"previous\""));
        assert!(xml.contains("rel=\"first\""));
        assert!(!xml.contains("rel=\"next\""));
        assert!(!xml.contains("rel=\"last\""));

        // 1ページに収まる件数: previous/next/first/lastいずれも出ない。
        let xml = acquisition_feed("output", "output", &entries, 1, 10, None).unwrap();
        assert!(!xml.contains("rel=\"previous\""));
        assert!(!xml.contains("rel=\"next\""));
    }

    #[test]
    fn acquisition_feed_without_thumbnail_omits_image_links() {
        let entries = vec![OpdsWorkEntry {
            path: "output/no-thumb.cbz".to_string(),
            title: "No Thumbnail".to_string(),
            author: None,
            tags: vec![],
            page_count: 0,
            added_at: 0,
            has_thumbnail: false,
            size_bytes: None,
        }];
        let xml = acquisition_feed("output", "output", &entries, 1, 1, None).unwrap();
        assert!(!xml.contains("http://opds-spec.org/image"));
        assert!(xml.contains("http://opds-spec.org/acquisition"));
        assert!(!xml.contains("length="));
    }

    #[test]
    fn opensearch_description_is_well_formed() {
        let xml = opensearch_description().unwrap();
        assert!(xml.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(xml.contains("searchTerms"));
    }
}
