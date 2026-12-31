//! `tests/wasm_plugins.rs`が、ホストとwasmプラグインのやり取り(ドメインの宣言・
//! 一覧のページ関数・エラーの受け渡し)を確かめるための、架空のサイト向けプラグイン。

use scraper_plugin_protocol::sdk::{parse_json, url};
use scraper_plugin_protocol::{
    Host, Outcome, Page, PagedRoute, Route, RunResult, ScraperError, Site, WorkMetadata, WorkSummary, export_site,
};
use serde::Deserialize;

const BASE_URL: &str = "https://fixture.example";

static SITE: Site = Site {
    name: "test-fixture",
    display_name: Some("Test Fixture"),
    domains: &["fixture.example"],
    hint: "作品ページのURLを指定してください",
    routes: &[
        // 一覧のURLとは別のAPIを読む一覧。
        Route::paged(
            "/latest",
            PagedRoute::new("新着を収集中", "新着", latest_url, parse_latest),
            scrape,
        ),
        // 一覧のURLに`page`を付けて読む一覧。
        Route::paged(
            "/search",
            PagedRoute::new("検索結果を収集中", "検索結果", url::with_page, parse_latest),
            scrape,
        ),
        Route::items("/work", list, scrape),
        // 本体がまだ無く、本文の外部リンクだけがある作品。
        Route::items("/pending", list, pending),
    ],
    creator_page: None,
    creator_icon: None,
};

export_site!(SITE);

fn work_url(id: &str) -> String {
    format!("{BASE_URL}/work?id={id}")
}

fn latest_url(_: &str, page: u32) -> String {
    format!("{BASE_URL}/api/works?page={page}")
}

#[derive(Deserialize)]
struct ApiWork {
    id: String,
    title: String,
    published_at: Option<String>,
}

fn parse_latest(_: &str, _: u32, body: &[u8]) -> Result<Page, ScraperError> {
    let items = parse_json::<Vec<ApiWork>>(body)?
        .into_iter()
        .map(|work| WorkSummary::new(work_url(&work.id), work.title).published_at(work.published_at))
        .collect();
    Ok(Page {
        items,
        total_pages: None,
    })
}

fn list(_: &Host, page_url: &str) -> Result<Vec<WorkSummary>, ScraperError> {
    Ok(vec![WorkSummary::new(page_url, page_url)])
}

fn scrape(_: &Host, page_url: &str) -> RunResult {
    let id = url::query(page_url, "id").ok_or_else(|| ScraperError::UnrecognizedUrl {
        url: page_url.to_string(),
        hint: "idクエリの付いた作品ページのURLを指定してください".into(),
    })?;
    Ok(Outcome::work(metadata(id, page_url), Vec::new()))
}

/// `covers`クエリがあれば、そのidの作品もこの作品がカバーする。
fn metadata(id: String, page_url: &str) -> WorkMetadata {
    let covers = url::query(page_url, "covers").map(|id| work_url(&id));
    WorkMetadata::new(id, page_url).also_covers(covers.into_iter().collect())
}

fn pending(_: &Host, page_url: &str) -> RunResult {
    let id = url::query(page_url, "id").unwrap_or_default();
    Ok(Outcome::Pending {
        metadata: metadata(id, page_url).links(vec!["https://mega.nz/file/fixture".to_string()]),
        item: page_url.to_string(),
        reason: "本体がまだありません".to_string(),
    })
}
