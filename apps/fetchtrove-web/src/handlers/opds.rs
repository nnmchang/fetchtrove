//! OPDS 1.2 カタログ配信ハンドラ。XML本体の組み立ては`opds.rs`(純粋関数)側に
//! 任せ、ここではDB/ファイルI/Oからデータを集めて渡すだけに留める。

use axum::extract::{Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use utoipa::IntoParams;

use fetchtrove::library::{self, IndexQuery, IndexSortKey, SortOrder};

use crate::auth::ApiAccessGranted;
use crate::opds::{self, ENTRIES_PER_PAGE, OpdsRoot, OpdsWorkEntry};
use crate::state::AppState;

const OPDS_NAVIGATION_TYPE: &str = "application/atom+xml;profile=opds-catalog;kind=navigation;charset=utf-8";
const OPDS_ACQUISITION_TYPE: &str = "application/atom+xml;profile=opds-catalog;kind=acquisition;charset=utf-8";

#[utoipa::path(
    get,
    path = "/opds",
    tag = "opds",
    responses((status = 200, description = "ナビゲーションフィード(Atom+OPDS XML)。ライブラリルートごとに1エントリ")),
    security(("session_cookie" = []), ("bearer_token" = []), ("basic_auth" = [])),
)]
pub async fn root(ApiAccessGranted(_user): ApiAccessGranted, State(state): State<AppState>) -> Response {
    let roots: Vec<OpdsRoot> = state
        .library_roots
        .roots()
        .iter()
        .map(|p| OpdsRoot {
            dir: p.to_string_lossy().into_owned(),
            title: p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| p.to_string_lossy().into_owned()),
        })
        .collect();

    match opds::navigation_feed(&roots) {
        Ok(xml) => ([(header::CONTENT_TYPE, OPDS_NAVIGATION_TYPE)], xml).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[derive(Deserialize, IntoParams)]
pub struct OpdsLibraryQuery {
    pub dir: String,
    /// 1始まり。省略時は1ページ目。
    #[serde(default)]
    pub page: Option<usize>,
    /// 検索語(`GET /api/library`の`q`と同じ。関連度順に並べる)。`search.xml`の
    /// OpenSearchテンプレートからもここへ渡される。
    #[serde(default)]
    pub q: Option<String>,
}

#[utoipa::path(
    get,
    path = "/opds/library",
    tag = "opds",
    params(OpdsLibraryQuery),
    responses(
        (status = 200, description = "指定フォルダのアクイジションフィード(Atom+OPDS XML)"),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = []), ("basic_auth" = [])),
)]
pub async fn library(
    ApiAccessGranted(_user): ApiAccessGranted,
    State(state): State<AppState>,
    Query(q): Query<OpdsLibraryQuery>,
) -> Response {
    let dir = match state.library_roots.resolve(&q.dir) {
        Ok(dir) => dir,
        Err(e) => return (StatusCode::FORBIDDEN, e).into_response(),
    };

    let page = q.page.unwrap_or(1).max(1);
    let query_trimmed =
        q.q.as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string);

    // 走査(鮮度確認)・タイトル絞り込み・並び替え・ページング・ページ分の
    // ファイルサイズ取得(`fs::metadata`)をまとめて1回の`spawn_blocking`で
    // 行う(いずれも同期I/O/CPU作業のため)。絞り込み・並び替え・ページング
    // 自体は`library::query_dir_indexed`(SQLへpushdown、Web UI側の
    // `GET /api/library`と共通)に委譲する。
    let dir_for_scan = dir.clone();
    let result = tokio::task::spawn_blocking(move || -> anyhow::Result<(usize, Vec<OpdsWorkEntry>)> {
        // OPDSクライアントは巡回頻度が読めない(ポーリングされうる)ため、
        // 常に実stat確認で鮮度を保つ(Web UI側の高速パスとは異なる方針)。
        library::scan_dir_indexed(&dir_for_scan)?;

        // 検索では関連度の高い作品から並べる(検索語が無ければタイトル順)。
        let sort = if query_trimmed.is_some() {
            IndexSortKey::Relevance
        } else {
            IndexSortKey::Title
        };
        let index_query = IndexQuery {
            title: query_trimmed,
            // 外部の閲覧アプリは動画を扱えないため、動画を含む作品フォルダは
            // 配信しない。
            exclude_video_folders: true,
            sort,
            order: SortOrder::Asc,
            offset: (page - 1) * ENTRIES_PER_PAGE,
            limit: Some(ENTRIES_PER_PAGE),
            ..Default::default()
        };
        let (total, entries) = library::query_dir_indexed(&dir_for_scan, &index_query)?;
        let page_entries = entries
            .into_iter()
            .map(|e| {
                // 作品フォルダは渡す時にcbzへまとめるため、大きさは前もって分からない。
                let size_bytes = std::fs::metadata(&e.path)
                    .ok()
                    .filter(std::fs::Metadata::is_file)
                    .map(|m| m.len());
                OpdsWorkEntry {
                    path: e.path.display().to_string(),
                    title: e.title,
                    author: e.author,
                    tags: e.tags,
                    page_count: e.page_count,
                    added_at: e.added_at,
                    has_thumbnail: e.page_count > 0,
                    size_bytes,
                }
            })
            .collect();

        Ok((total, page_entries))
    })
    .await;

    let (total, page_entries) = match result {
        Ok(Ok(v)) => v,
        Ok(Err(e)) => return (StatusCode::BAD_REQUEST, e.to_string()).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let dir_title = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| q.dir.clone());

    match opds::acquisition_feed(&q.dir, &dir_title, &page_entries, page, total, q.q.as_deref()) {
        Ok(xml) => ([(header::CONTENT_TYPE, OPDS_ACQUISITION_TYPE)], xml).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

#[utoipa::path(
    get,
    path = "/opds/search.xml",
    tag = "opds",
    responses((status = 200, description = "OpenSearchディスクリプタ(ライブラリの検索用)")),
    security(("session_cookie" = []), ("bearer_token" = []), ("basic_auth" = [])),
)]
pub async fn search_description(ApiAccessGranted(_user): ApiAccessGranted) -> Response {
    match opds::opensearch_description() {
        Ok(xml) => (
            [(
                header::CONTENT_TYPE,
                "application/opensearchdescription+xml;charset=utf-8",
            )],
            xml,
        )
            .into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}
