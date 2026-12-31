//! `fetchtrove` が実行時にロードする、デフォルトのスクレイパー(wasmプラグイン)。
//!
//! 「ページ内の `<img>` タグを抽出する」という汎用的な実装のみを提供する。
//! 専用のプラグインが導入されていないURLを受け持つ。

use scraper_plugin_protocol::sdk::{Query, url};
use scraper_plugin_protocol::{
    Host, ImageRef, Outcome, Route, RunResult, ScraperError, Site, WorkMetadata, WorkSummary, export_site,
};

static SITE: Site = Site {
    name: "generic-image-scraper",
    display_name: None,
    // 特定サイト向けの実装が無いURL向けのフォールバック(`*`は最も一般的なパターンなので、
    // 専用のプラグインがあればそちらが優先される)。
    domains: &["*"],
    hint: "http(s)のURLを指定してください",
    routes: &[Route::items("*", list, scrape)],
    creator_page: None,
    creator_icon: None,
};

export_site!(SITE);

fn list(_: &Host, page_url: &str) -> Result<Vec<WorkSummary>, ScraperError> {
    Ok(vec![WorkSummary::new(page_url, page_url)])
}

/// ページのHTMLから、タイトル(`<title>`、無ければホスト名)と全`<img>`の画像を集める。
fn scrape(host: &Host, page_url: &str) -> RunResult {
    let doc = host.html(page_url)?;
    let title = doc
        .text("title")
        .or_else(|| url::host(page_url))
        .unwrap_or_else(|| "work".to_string());
    let images: Vec<ImageRef> = doc
        .attrs("img", "src")
        .iter()
        .filter_map(|src| url::join(page_url, src))
        .map(ImageRef::from_url)
        .collect();
    if images.is_empty() {
        return Err(ScraperError::EmptyResult {
            what: "ページ内の画像(<img>)".into(),
        });
    }
    Ok(Outcome::work(WorkMetadata::new(title, page_url), images))
}

#[cfg(test)]
mod tests {
    use scraper_plugin_protocol::fn_backend;

    use super::*;

    /// `body`を返す模擬ホストで`scrape`を実行する。
    fn scrape_html(page_url: &str, body: &str) -> RunResult {
        let backend = fn_backend(|fetched| {
            assert_eq!(fetched, page_url);
            Ok(body.as_bytes().to_vec())
        });
        scrape(&Host::new(&backend), page_url)
    }

    fn work(result: RunResult) -> (WorkMetadata, Vec<ImageRef>) {
        match result.unwrap() {
            Outcome::Work { metadata, images, .. } => (metadata, images),
            other => panic!("Workのはず: {other:?}"),
        }
    }

    #[test]
    fn uses_the_title_tag_and_resolves_relative_srcs() {
        let (metadata, images) = work(scrape_html(
            "https://example.com/works/1",
            r#"<html><head><title> サンプル漫画 </title></head><body>
                <img src="images/001.jpg"><img src="/images/002.jpg"><img src="https://cdn.example.com/003.jpg">
            </body></html>"#,
        ));
        assert_eq!(metadata.title, "サンプル漫画");
        assert_eq!(metadata.source_url, "https://example.com/works/1");
        let urls: Vec<_> = images.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(
            urls,
            [
                "https://example.com/works/images/001.jpg",
                "https://example.com/images/002.jpg",
                "https://cdn.example.com/003.jpg"
            ]
        );
        assert_eq!(images[0].file_name, "001.jpg");
    }

    #[test]
    fn falls_back_to_the_host_when_the_title_is_missing_or_blank() {
        for html in [r#"<img src="a.png">"#, r#"<title>   </title><img src="a.png">"#] {
            let (metadata, _) = work(scrape_html("https://example.com/c/1", html));
            assert_eq!(metadata.title, "example.com");
        }
    }

    #[test]
    fn skips_images_without_a_src_and_reports_a_page_without_images() {
        let (_, images) = work(scrape_html("https://example.com/c/1", r#"<img><img src="ok.jpg">"#));
        assert_eq!(images.len(), 1);

        let err = scrape_html("https://example.com/c/1", "<title>タイトルのみ</title>").unwrap_err();
        assert!(matches!(err, ScraperError::EmptyResult { .. }));
    }

    #[test]
    fn propagates_fetch_errors() {
        let backend = fn_backend(|_| Err(ScraperError::NotFound("404".into())));
        let err = scrape(&Host::new(&backend), "https://example.com/a/").unwrap_err();
        assert_eq!(err, ScraperError::NotFound("404".into()));
    }

    #[test]
    fn a_listing_is_the_url_itself() {
        let items = list(&Host::new(&fn_backend(|_| unreachable!())), "https://example.com/a").unwrap();
        assert_eq!(
            items,
            vec![WorkSummary::new("https://example.com/a", "https://example.com/a")]
        );
    }
}
