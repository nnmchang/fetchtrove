//! `/api`配下のルーター定義。`main.rs`(実サーバー起動)とテスト
//! (このファイル末尾の`tests`モジュール、`tower::ServiceExt::oneshot`で
//! 直接呼び出す認可の統合テスト)の両方から同じルート一覧を使い回すために
//! 切り出している。

use axum::Router;
use axum::routing::{get, post, put};

use crate::handlers;
use crate::state::AppState;

pub fn build_api_router(state: AppState) -> Router {
    Router::new()
        .route("/auth/login", post(handlers::auth::login))
        .route("/auth/logout", post(handlers::auth::logout))
        .route("/auth/me", get(handlers::auth::me))
        .route("/auth/stop-impersonate", post(handlers::auth::stop_impersonate))
        .route("/auth/sso", get(handlers::sso::info))
        .route("/auth/sso/start", post(handlers::sso::start))
        .route("/auth/sso/callback", get(handlers::sso::callback))
        .route(
            "/account/sso",
            get(handlers::sso::account_status).delete(handlers::sso::unlink),
        )
        .route("/account/sso/link", post(handlers::sso::link))
        .route("/account/password", put(handlers::account::change_password))
        .route("/account/theme", put(handlers::account::set_theme))
        .route(
            "/account/api-tokens",
            get(handlers::account::list_api_tokens).post(handlers::account::create_api_token),
        )
        .route(
            "/account/api-tokens/{id}",
            axum::routing::delete(handlers::account::delete_api_token),
        )
        .route(
            "/admin/users",
            get(handlers::admin_users::list).post(handlers::admin_users::create),
        )
        .route(
            "/admin/users/{id}",
            axum::routing::delete(handlers::admin_users::delete),
        )
        .route("/admin/users/{id}/password", put(handlers::admin_users::reset_password))
        .route("/admin/users/{id}/admin", put(handlers::admin_users::set_admin))
        .route(
            "/admin/users/{id}/permissions",
            put(handlers::admin_users::set_permissions),
        )
        .route(
            "/admin/users/{id}/impersonate",
            post(handlers::admin_users::impersonate),
        )
        .route(
            "/admin/invites",
            get(handlers::invites::list).post(handlers::invites::create),
        )
        .route(
            "/admin/invites/{token}",
            axum::routing::delete(handlers::invites::delete),
        )
        .route("/admin/logs", get(handlers::logs::tail))
        .route(
            "/admin/settings",
            get(handlers::app_settings::get_settings).put(handlers::app_settings::update_settings),
        )
        .route(
            "/admin/sso",
            get(handlers::sso::get_settings).put(handlers::sso::update_settings),
        )
        .route("/admin/tools", get(handlers::tools::list))
        .route("/admin/tools/settings", put(handlers::tools::update_settings))
        .route(
            "/admin/tools/cookies",
            put(handlers::tools::put_cookies).delete(handlers::tools::delete_cookies),
        )
        .route("/admin/tools/{id}", axum::routing::delete(handlers::tools::uninstall))
        .route("/admin/tools/{id}/install", post(handlers::tools::install))
        .route("/admin/plugins", get(handlers::plugins::list))
        .route(
            "/admin/plugins/{name}",
            put(handlers::plugins::update).delete(handlers::plugins::uninstall),
        )
        .route("/admin/plugin-releases", get(handlers::plugins::latest_release))
        .route("/admin/plugin-installs", post(handlers::plugins::install))
        .route(
            "/admin/plugin-uploads",
            // 既定の上限(2MB)では、言語のランタイムを含むGo/Python製のプラグインが入らない。
            post(handlers::plugins::upload).layer(axum::extract::DefaultBodyLimit::max(
                fetchtrove::plugin_source::MAX_WASM_BYTES,
            )),
        )
        .route(
            "/admin/plugin-github-token",
            put(handlers::plugins::update_github_token),
        )
        .route(
            "/admin/plugins/{name}/library-grouping",
            put(handlers::plugins::update_library_grouping),
        )
        .route(
            "/admin/folder-template",
            put(handlers::plugins::update_default_folder_template),
        )
        .route(
            "/admin/domain-settings",
            get(handlers::domain_settings::get).put(handlers::domain_settings::update),
        )
        .route("/admin/library/rescan", post(handlers::admin_library::rescan))
        .route(
            "/admin/library/rescan/progress",
            get(handlers::admin_library::rescan_progress),
        )
        .route(
            "/setup/{token}",
            get(handlers::setup::info).post(handlers::setup::complete),
        )
        .route("/library", get(handlers::library::list))
        .route(
            "/library/imports",
            // 動画は数GBになりうる。本文はメモリに溜めずディスクへ書き出す。
            post(handlers::imports::create).layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/library/facets", get(handlers::library::facets))
        .route("/library/groups", get(handlers::library::groups))
        .route(
            "/library/folders",
            get(handlers::folders::list)
                .post(handlers::folders::create)
                .patch(handlers::folders::rename)
                .delete(handlers::folders::unlist),
        )
        .route("/library/folders/move", post(handlers::folders::move_works))
        .route(
            "/library/series",
            get(handlers::series::list).put(handlers::series::update),
        )
        .route("/library/series/works", get(handlers::series::works))
        .route("/library/series/lookup", post(handlers::series::lookup))
        .route("/library/creator-icon", get(handlers::library::creator_icon))
        .route("/library/roots", get(handlers::library::list_roots))
        .route("/sites", get(handlers::sites::list))
        .route("/library/thumbnail", get(handlers::library::thumbnail))
        .route("/library/related-graph", get(handlers::library::related_graph))
        .route(
            "/library/favorites",
            get(handlers::library::list_favorites).post(handlers::library::create_favorite),
        )
        .route(
            "/library/favorites/{id}",
            axum::routing::delete(handlers::library::delete_favorite).patch(handlers::library::update_favorite),
        )
        .route("/library/rating", axum::routing::put(handlers::library::set_rating))
        .route(
            "/library/trash",
            get(handlers::trash::list)
                .post(handlers::trash::create)
                .delete(handlers::trash::purge),
        )
        .route("/library/trash/restore", post(handlers::trash::restore))
        .route("/library/trash/thumbnail", get(handlers::trash::thumbnail))
        .route(
            "/library/blocked-urls",
            get(handlers::trash::list_blocked_urls).delete(handlers::trash::unblock_url),
        )
        .route("/work", get(handlers::work::get_work))
        .route("/work/page", get(handlers::work::get_work_page))
        .route(
            "/work/pages",
            // 登録(`/library/imports`)と同じく、本文はディスクへ書き出す。
            post(handlers::work_pages::append)
                .layer(axum::extract::DefaultBodyLimit::disable())
                .put(handlers::work_pages::edit),
        )
        .route("/work/download", get(handlers::work::download_work))
        .route("/work/external-links", get(handlers::external_links::list))
        .route(
            "/work/external-links/download",
            post(handlers::external_links::download),
        )
        .route("/external-links/pending", get(handlers::external_links::pending))
        .route(
            "/external-links/download",
            post(handlers::external_links::download_many),
        )
        .route(
            "/external-links/download-works",
            post(handlers::external_links::download_works),
        )
        .route("/work/external-file", get(handlers::external_links::file))
        .route("/work/external-page", get(handlers::external_links::page))
        .route("/work/attachments", get(handlers::attachments::list))
        .route("/work/attachment-file", get(handlers::attachments::file))
        .route("/work/attachment-page", get(handlers::attachments::page))
        .route(
            "/work/viewer-settings",
            get(handlers::work::get_viewer_settings).put(handlers::work::put_viewer_settings),
        )
        .route("/opds", get(handlers::opds::root))
        .route("/opds/library", get(handlers::opds::library))
        .route("/opds/search.xml", get(handlers::opds::search_description))
        .route("/tasks", get(handlers::tasks::list).post(handlers::tasks::create))
        .route(
            "/tasks/{id}",
            axum::routing::put(handlers::tasks::update).delete(handlers::tasks::delete),
        )
        .route("/tasks/{id}/run", post(handlers::tasks::run))
        .route("/tasks/{id}/start", post(handlers::tasks::start))
        .route("/tasks/{id}/retry-item", post(handlers::tasks::retry_item))
        .route("/tasks/{id}/cancel", post(handlers::tasks::cancel))
        .route("/tasks/{id}/progress", get(handlers::tasks::progress))
        .route("/tasks/bulk", post(handlers::tasks::bulk_create))
        .route("/tasks/dashboard", get(handlers::tasks::dashboard))
        .route("/tasks/events", get(handlers::task_events::events))
        .route("/tasks/run-once", post(handlers::tasks::run_once))
        .route("/tasks/fetch-title", get(handlers::tasks::fetch_title))
        .route(
            "/excluded-urls",
            get(handlers::excluded_urls::list)
                .post(handlers::excluded_urls::create)
                .delete(handlers::excluded_urls::delete),
        )
        .route("/version", get(handlers::version::get_version))
        .with_state(state)
}

/// 認可(authorization)の統合テスト。実際のHTTPリクエストを
/// `tower::ServiceExt::oneshot`で`build_api_router`に直接投げ、
/// ハンドラ単位の`AuthUser`/`AdminUser`extractor(`auth.rs`)や
/// `LibraryRoots`(`library_roots.rs`)が実際に効いているかを検証する。
/// 実サーバーは起動しない(TCP待受なし)。
#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use std::sync::Arc;
    use tower::ServiceExt;

    /// `AppState`をテスト用に組み立てる。DBはインメモリ(`db::test_db`)、
    /// ワーカースレッドは実際には起動しない(`cmd_tx`は誰も取り出さない
    /// キュー — 認可テストはスクレイプ実行を伴わないためこれで十分)。
    static NEXT_TOOLS_DIR: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    pub(crate) async fn test_state() -> AppState {
        let db = crate::db::test_db().await;
        let cmd_tx = crate::command_queue::CommandQueue::new();
        // blockingクライアントは非同期コンテキストの中では作れないため、ブロッキング用スレッドで作る。
        let plugin_manager = tokio::task::spawn_blocking(|| {
            Arc::new(
                fetchtrove::plugin_manager::PluginManager::empty(
                    fetchtrove::concurrency::DomainLimits::unlimited(),
                    fetchtrove::http::HttpOptions::default(),
                )
                .unwrap(),
            )
        })
        .await
        .unwrap();
        let blocked_urls = Arc::new(crate::blocked_urls::BlockedUrls::load(&db).await.unwrap());
        AppState {
            cmd_tx,
            downloader_registry: Arc::new(crate::downloader_registry::DownloaderRegistry::new()),
            db,
            data_dir: std::env::temp_dir(),
            task_runtime: Arc::new(crate::task_runtime::TaskRuntime::new()),
            library_rescan: Arc::new(crate::library_rescan::LibraryRescanRuntime::new()),
            library_roots: Arc::new(crate::library_roots::LibraryRoots::from_env()),
            login_rate_limiter: Arc::new(crate::login_rate_limit::LoginRateLimiter::new()),
            min_interval_ms: Arc::new(std::sync::atomic::AtomicU64::new(1000)),
            plugin_manager,
            // テストは並列に走るため、外部ツールのフォルダはテストごとに分ける。
            tools: Arc::new(crate::tools_runtime::ToolsRuntime::new(std::env::temp_dir().join(
                format!(
                    "fetchtrove-web-test-tools-{}-{}",
                    std::process::id(),
                    NEXT_TOOLS_DIR.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
                ),
            ))),
            external_downloads: Arc::new(crate::external_downloads::ExternalDownloads::new()),
            blocked_urls,
            sso_pending: Arc::default(),
        }
    }

    async fn request(app: Router, req: Request<Body>) -> StatusCode {
        app.oneshot(req).await.unwrap().status()
    }

    fn get(uri: &str) -> Request<Body> {
        Request::builder().uri(uri).body(Body::empty()).unwrap()
    }

    pub(crate) fn get_with_cookie(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header("cookie", format!("{}={token}", crate::auth::SESSION_COOKIE))
            .body(Body::empty())
            .unwrap()
    }

    fn get_with_bearer(uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .uri(uri)
            .header("authorization", format!("Bearer {token}"))
            .body(Body::empty())
            .unwrap()
    }

    fn post_json_with_cookie(uri: &str, token: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", format!("{}={token}", crate::auth::SESSION_COOKIE))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    #[tokio::test]
    async fn unauthenticated_request_to_a_protected_route_is_401() {
        let state = test_state().await;
        let app = build_api_router(state);
        assert_eq!(request(app, get("/tasks")).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn non_admin_user_gets_403_on_an_admin_only_route() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(app, get_with_cookie("/admin/users", &token)).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn admin_user_can_access_an_admin_only_route() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "admin", "password123", true)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(app, get_with_cookie("/admin/users", &token)).await,
            StatusCode::OK
        );
    }

    #[tokio::test]
    async fn a_valid_bearer_token_authenticates_like_a_cookie_session() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "bob", "password123", false)
            .await
            .unwrap();
        let (_row, secret) = crate::api_tokens::create(&state.db, &user.id, "test token")
            .await
            .unwrap();
        let app = build_api_router(state);
        assert_eq!(request(app, get_with_bearer("/tasks", &secret)).await, StatusCode::OK);
    }

    /// `auth.rs`の`AuthUser`実装は、`Authorization`ヘッダーがBearerとして
    /// 明示的に付いている場合、無効でもCookieへ黙ってフォールバックせず
    /// そのまま401にする(コメント参照)。ここではCookieを一切付けていない
    /// (フォールバック先が無い)場合でも同じく401になることを確認する。
    #[tokio::test]
    async fn an_invalid_bearer_token_is_401() {
        let state = test_state().await;
        let app = build_api_router(state);
        assert_eq!(
            request(app, get_with_bearer("/tasks", "not-a-real-token")).await,
            StatusCode::UNAUTHORIZED
        );
    }

    /// 一覧のDB更新(rescan)は管理者専用。非管理者がPOST/GETどちらを
    /// 叩いても403になることを確認する。
    #[tokio::test]
    async fn non_admin_user_gets_403_on_library_rescan_routes() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "dave", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(
                app.clone(),
                post_json_with_cookie("/admin/library/rescan", &token, r#"{"dir":"output"}"#),
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(
                app,
                get_with_cookie("/admin/library/rescan/progress?dir=output", &token)
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn library_roots_rejects_a_directory_outside_the_allowed_roots_with_403() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "carol", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        // 既定の許可ルートは`output`のみ(`LibraryRoots::from_env`)なので、
        // それ以外の絶対パスは範囲外として拒否されるはず。
        let outside = if cfg!(windows) { "C:%5CWindows" } else { "%2Fetc" };
        assert_eq!(
            request(app, get_with_cookie(&format!("/library?dir={outside}"), &token)).await,
            StatusCode::FORBIDDEN
        );
    }

    // ---- ページ・サムネイルの再検証(ETag) ----

    /// 許可ルートを`root`にした状態で、ログイン済みのルーターを作る。
    async fn library_app(root: &std::path::Path) -> (Router, String) {
        let mut state = test_state().await;
        state.library_roots = Arc::new(crate::library_roots::LibraryRoots::new(&[root]));
        let user = crate::users::create(&state.db, "reader", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        (build_api_router(state), token)
    }

    /// `uri`をGETし、ステータスとETagを返す。`etag`を渡すと`If-None-Match`で再検証する。
    async fn get_etag(app: &Router, uri: &str, token: &str, etag: Option<&str>) -> (StatusCode, Option<String>) {
        let mut req = get_with_cookie(uri, token);
        if let Some(etag) = etag {
            req.headers_mut().insert("if-none-match", etag.parse().unwrap());
        }
        let resp = app.clone().oneshot(req).await.unwrap();
        let etag = resp.headers().get("etag").map(|v| v.to_str().unwrap().to_string());
        (resp.status(), etag)
    }

    fn write_test_cbz(path: &std::path::Path, pages: &[&[u8]]) {
        use fetchtrove::model::{PageImage, ScrapedWork, WorkMetadata};
        let work = ScrapedWork {
            metadata: WorkMetadata::new("作品", "https://example.com/1"),
            pages: pages
                .iter()
                .enumerate()
                .map(|(i, bytes)| PageImage::in_memory(i as u32, "page.png", bytes.to_vec()))
                .collect(),
        };
        // `write_cbz`は既にある作品を上書きしないので、書き換えるときは先に消す。
        let _ = std::fs::remove_file(path);
        fetchtrove::cbz::write_cbz(path, &work).unwrap();
    }

    /// cbzのページは、cbzの更新時刻・サイズとページ番号からETagを作り、
    /// 再検証に一致すれば304を返す。cbzを書き換えればETagも変わる。
    #[tokio::test]
    async fn work_page_revalidation_uses_the_file_etag_and_follows_rewrites() {
        let root = std::env::temp_dir().join(format!("fetchtrove-web-page-etag-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let cbz = root.join("work.cbz");
        write_test_cbz(&cbz, &[b"page-0", b"page-1"]);
        let (app, token) = library_app(&root).await;
        let uri = |index: usize| {
            format!(
                "/work/page?path={}&index={index}",
                urlencoding::encode(&cbz.to_string_lossy())
            )
        };

        let (status, etag) = get_etag(&app, &uri(0), &token, None).await;
        assert_eq!(status, StatusCode::OK);
        let etag = etag.expect("ETagが付く");
        assert!(etag.starts_with("\"p0-"), "中身ではなくファイルから作ったETag: {etag}");
        assert_eq!(
            get_etag(&app, &uri(0), &token, Some(&etag)).await.0,
            StatusCode::NOT_MODIFIED
        );

        let (_, other) = get_etag(&app, &uri(1), &token, None).await;
        assert_ne!(other.unwrap(), etag, "ページごとに別のETag");

        // 同じサイズのまま書き換えても、更新時刻が変われば古いETagでは304にならない。
        std::thread::sleep(std::time::Duration::from_millis(20));
        write_test_cbz(&cbz, &[b"PAGE-0", b"PAGE-1"]);
        let (status, new_etag) = get_etag(&app, &uri(0), &token, Some(&etag)).await;
        assert_eq!(status, StatusCode::OK);
        assert_ne!(new_etag.unwrap(), etag);
        std::fs::remove_dir_all(&root).ok();
    }

    /// 画像だけの作品フォルダはOPDSにも載ってcbzで受け取れ、動画を含むものは載らず、
    /// cbzを指定してもzipで返ること。
    #[tokio::test]
    async fn image_folders_are_served_to_opds_readers_as_cbz() {
        use fetchtrove::model::{PageImage, ScrapedWork, WorkKind, WorkMetadata};
        let root = std::env::temp_dir().join(format!("fetchtrove-web-folder-download-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for (name, page) in [("image-work", "a.png"), ("video-work", "a.mp4")] {
            let work = ScrapedWork {
                metadata: WorkMetadata::new(name, format!("https://example.com/{name}")).kind(WorkKind::Illustration),
                pages: vec![PageImage::in_memory(0, page, b"page".to_vec())],
            };
            fetchtrove::cbz::write_work(&root.join(name), work).unwrap();
        }
        let (app, token) = library_app(&root).await;
        let encoded = |name: &str| urlencoding::encode(&root.join(name).to_string_lossy()).into_owned();

        let feed_uri = format!("/opds/library?dir={}", urlencoding::encode(&root.to_string_lossy()));
        let resp = app.clone().oneshot(get_with_cookie(&feed_uri, &token)).await.unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let body = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let feed = String::from_utf8(body.to_vec()).unwrap();
        assert!(
            feed.contains(&format!("path={}&amp;format=cbz", encoded("image-work"))),
            "{feed}"
        );
        assert!(!feed.contains("video-work"), "{feed}");

        for (name, format, file_name, content_type) in [
            (
                "image-work",
                "&format=cbz",
                "image-work.cbz",
                "application/vnd.comicbook+zip",
            ),
            ("image-work", "", "image-work.zip", "application/zip"),
            ("video-work", "&format=cbz", "video-work.zip", "application/zip"),
        ] {
            let uri = format!("/work/download?path={}{format}", encoded(name));
            let resp = app.clone().oneshot(get_with_cookie(&uri, &token)).await.unwrap();
            assert_eq!(resp.status(), StatusCode::OK, "{uri}");
            assert_eq!(resp.headers()["content-type"], content_type, "{uri}");
            assert_eq!(
                resp.headers()["content-disposition"],
                format!("attachment; filename=\"{file_name}\""),
                "{uri}"
            );
        }
        std::fs::remove_dir_all(&root).ok();
    }

    /// `POST /library/imports`のリクエスト。`files`はファイル名と中身。
    fn import_request(token: &str, work: serde_json::Value, files: &[(&str, &[u8])]) -> Request<Body> {
        import_request_with_thumbnail(token, work, None, files)
    }

    fn import_request_with_thumbnail(
        token: &str,
        work: serde_json::Value,
        thumbnail: Option<&[u8]>,
        files: &[(&str, &[u8])],
    ) -> Request<Body> {
        let work = work.to_string();
        let parts = std::iter::once(("name=\"work\"".to_string(), work.as_bytes()))
            .chain(thumbnail.map(|bytes| ("name=\"thumbnail\"; filename=\"blob\"".to_string(), bytes)))
            .chain(file_parts(files));
        multipart_request(token, "/library/imports", parts)
    }

    fn file_parts<'a>(files: &'a [(&str, &[u8])]) -> impl Iterator<Item = (String, &'a [u8])> {
        files
            .iter()
            .map(|(name, bytes)| (format!("name=\"file\"; filename=\"{name}\""), *bytes))
    }

    /// `parts`は`content-disposition`の属性と中身。
    fn multipart_request<'a>(token: &str, uri: &str, parts: impl Iterator<Item = (String, &'a [u8])>) -> Request<Body> {
        const BOUNDARY: &str = "test-boundary";
        let mut body = Vec::new();
        for (disposition, bytes) in parts {
            body.extend(format!("--{BOUNDARY}\r\ncontent-disposition: form-data; {disposition}\r\n\r\n").bytes());
            body.extend_from_slice(bytes);
            body.extend(b"\r\n");
        }
        body.extend(format!("--{BOUNDARY}--\r\n").bytes());
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", format!("{}={token}", crate::auth::SESSION_COOKIE))
            .header("content-type", format!("multipart/form-data; boundary={BOUNDARY}"))
            .body(Body::from(body))
            .unwrap()
    }

    /// `POST /work/pages`のリクエスト。
    fn append_request(token: &str, path: &std::path::Path, files: &[(&str, &[u8])]) -> Request<Body> {
        let path = path.to_str().unwrap().as_bytes();
        let parts = std::iter::once(("name=\"path\"".to_string(), path)).chain(file_parts(files));
        multipart_request(token, "/work/pages", parts)
    }

    /// 書きかけのファイルが作業フォルダに残っていないこと。
    fn assert_staging_is_empty(root: &std::path::Path) {
        for staging in std::fs::read_dir(root.join(fetchtrove::staging::STAGING_DIR_NAME)).unwrap() {
            let left: Vec<_> = std::fs::read_dir(staging.unwrap().path())
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .filter(|name| name != ".lock")
                .collect();
            assert!(left.is_empty(), "{left:?}");
        }
    }

    /// アップロードしたファイルが作品の末尾のページになり、ビューアと索引のある一覧に出ること。
    #[tokio::test(flavor = "multi_thread")]
    async fn files_are_appended_to_a_saved_work() {
        let root = std::env::temp_dir().join(format!("fetchtrove-web-append-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let cbz = root.join("work.cbz");
        write_test_cbz(&cbz, &[b"page"]);
        let (app, token) = library_app(&root).await;
        let list_uri = format!("/library?dir={}", urlencoding::encode(&root.to_string_lossy()));
        let (_, list) = send(&app, get_with_cookie(&list_uri, &token)).await;
        assert_eq!(list["items"][0]["pageCount"], 1, "{list}");

        let large = vec![0u8; 3 * 1024 * 1024];
        let req = append_request(&token, &cbz, &[("2.png", &large), ("3.png", b"x")]);
        let (status, saved) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(
            saved,
            serde_json::json!({
                "pageCount": 3, "addedPages": 2, "addedAttachments": 0, "thumbnailChanged": false,
            })
        );
        let work_uri = format!("/work?path={}", urlencoding::encode(cbz.to_str().unwrap()));
        let (_, work) = send(&app, get_with_cookie(&work_uri, &token)).await;
        assert_eq!(work["pages"].as_array().unwrap().len(), 3, "{work}");
        let (_, list) = send(&app, get_with_cookie(&list_uri, &token)).await;
        assert_eq!(list["items"][0]["pageCount"], 3, "{list}");

        // 応答が届かず同じ保存をやり直しても、重ねて足さない。
        for _ in 0..2 {
            let path = cbz.to_str().unwrap().as_bytes();
            let parts = [
                ("name=\"path\"".to_string(), path),
                ("name=\"requestId\"".to_string(), b"web-append-1".as_slice()),
            ];
            let parts = parts.into_iter().chain(file_parts(&[("4.png", b"x")]));
            let (status, saved) = send(&app, multipart_request(&token, "/work/pages", parts)).await;
            assert_eq!(
                (status, &saved["pageCount"]),
                (StatusCode::OK, &serde_json::json!(4)),
                "{saved}"
            );
        }

        for (path, files, expected) in [
            (cbz.clone(), &[("x.zip", b"x".as_slice())][..], StatusCode::BAD_REQUEST),
            (cbz.clone(), &[("2.png", b"")], StatusCode::BAD_REQUEST),
            (cbz.clone(), &[], StatusCode::BAD_REQUEST),
            (root.join("none.cbz"), &[("2.png", b"x")], StatusCode::NOT_FOUND),
            ("/etc/x.cbz".into(), &[("2.png", b"x")], StatusCode::FORBIDDEN),
        ] {
            let (status, message) = send(&app, append_request(&token, &path, files)).await;
            assert_eq!(status, expected, "{} {message}", path.display());
        }
        let no_path = multipart_request(&token, "/work/pages", file_parts(&[("2.png", b"x")]));
        assert_eq!(send(&app, no_path).await.0, StatusCode::BAD_REQUEST);
        assert_staging_is_empty(&root);
        // 出力先ごとの`BatchDownloader`は専用のランタイムを持ち、非同期の文脈では破棄できない。
        tokio::task::spawn_blocking(move || drop(app)).await.unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn appending_requires_the_tasks_permission() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "viewer", "password123", false)
            .await
            .unwrap();
        crate::permissions::replace_for_user(&state.db, &user.id, &[])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let req = append_request(&token, std::path::Path::new("output/a.cbz"), &[("1.png", b"x")]);
        assert_eq!(request(build_api_router(state), req).await, StatusCode::FORBIDDEN);
    }

    /// プラグインが無くても、アップロードしたファイルが作品になり、索引のある一覧にも出ること。
    #[tokio::test(flavor = "multi_thread")]
    async fn uploaded_files_become_a_work_in_the_library() {
        let root = std::env::temp_dir().join(format!("fetchtrove-web-import-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        write_test_cbz(&root.join("existing.cbz"), &[b"page"]);
        let (app, token) = library_app(&root).await;
        let list_uri = format!("/library?dir={}", urlencoding::encode(&root.to_string_lossy()));
        let (_, list) = send(&app, get_with_cookie(&list_uri, &token)).await;
        assert_eq!(list["total"], 1, "{list}");

        // 既定の本文の上限(2MB)を超えるファイルも受け取れる。
        let large = vec![0u8; 3 * 1024 * 1024];
        let work = serde_json::json!({
            "dir": root, "title": "手元の作品", "author": "作者", "tags": ["a"], "kind": "illustration",
        });
        let (status, saved) = send(
            &app,
            import_request(&token, work.clone(), &[("1.png", &large), ("2.png", b"page")]),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let folder = root.join("作者").join("手元の作品");
        assert_eq!(saved["path"], folder.display().to_string());
        assert_eq!(
            std::fs::metadata(folder.join("000.png")).unwrap().len(),
            large.len() as u64
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = |path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode(folder.join("000.png")), mode(folder.join("ComicInfo.xml")));
        }

        let (_, list) = send(&app, get_with_cookie(&list_uri, &token)).await;
        assert_eq!(list["total"], 2, "{list}");

        // 動画だけの作品では、一緒に送った画像がサムネイルになる。
        let gif = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";
        let mut video = work.clone();
        video["title"] = "手元の動画".into();
        let req = import_request_with_thumbnail(&token, video, Some(gif), &[("a.mp4", b"video")]);
        let (status, saved) = send(&app, req).await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let path = saved["path"].as_str().unwrap();
        let uri = format!("/library/thumbnail?path={}", urlencoding::encode(path));
        assert_eq!(get_etag(&app, &uri, &token, None).await.0, StatusCode::OK);

        // 入力の誤りは400で、書きかけのファイルを残さない。
        let (status, message) = send(&app, import_request(&token, work.clone(), &[("a.txt", b"x")])).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{message}");
        let mut outside = work;
        outside["dir"] = "/etc".into();
        let (status, _) = send(&app, import_request(&token, outside, &[("1.png", b"x")])).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        assert_staging_is_empty(&root);
        // 出力先ごとの`BatchDownloader`は専用のランタイムを持ち、非同期の文脈では破棄できない。
        tokio::task::spawn_blocking(move || drop(app)).await.unwrap();
        std::fs::remove_dir_all(&root).ok();
    }

    #[tokio::test]
    async fn importing_requires_the_tasks_permission() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "viewer", "password123", false)
            .await
            .unwrap();
        crate::permissions::replace_for_user(&state.db, &user.id, &[])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let req = import_request(&token, serde_json::json!({"dir": "output"}), &[("1.png", b"x")]);
        assert_eq!(request(build_api_router(state), req).await, StatusCode::FORBIDDEN);
    }

    /// サムネイルはキャッシュがあればその更新時刻・サイズから、無ければ中身からETagを作る。
    #[tokio::test]
    async fn thumbnail_revalidation_uses_the_cache_file_etag_when_cached() {
        let root = std::env::temp_dir().join(format!("fetchtrove-web-thumb-etag-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let cbz = root.join("work.cbz");
        write_test_cbz(&cbz, &[b"page-0"]);
        let (app, token) = library_app(&root).await;
        let uri = format!(
            "/library/thumbnail?path={}",
            urlencoding::encode(&cbz.to_string_lossy())
        );

        let (status, uncached) = get_etag(&app, &uri, &token, None).await;
        assert_eq!(status, StatusCode::OK);
        let uncached = uncached.unwrap();
        assert!(
            !uncached.starts_with("\"t-"),
            "キャッシュが無ければ中身から作る: {uncached}"
        );
        assert_eq!(
            get_etag(&app, &uri, &token, Some(&uncached)).await.0,
            StatusCode::NOT_MODIFIED
        );

        let cache = fetchtrove::library::thumbnail_cache_path(&cbz).unwrap();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"thumbnail").unwrap();
        let (status, cached) = get_etag(&app, &uri, &token, Some(&uncached)).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "キャッシュができれば内容が変わるので取り直させる"
        );
        let cached = cached.unwrap();
        assert!(cached.starts_with("\"t-"), "{cached}");
        assert_eq!(
            get_etag(&app, &uri, &token, Some(&cached)).await.0,
            StatusCode::NOT_MODIFIED
        );
        std::fs::remove_dir_all(&root).ok();
    }

    // ---- ゴミ箱とページの編集 ----

    /// 1×1のGIF。
    const GIF: &[u8] = b"GIF89a\x01\0\x01\0\x80\0\0\0\0\0\xff\xff\xff,\0\0\0\0\x01\0\x01\0\0\x02\x02D\x01\0;";

    fn json_request(method: &str, uri: &str, token: &str, body: serde_json::Value) -> Request<Body> {
        let mut req = request_with_cookie(method, uri, token);
        req.headers_mut()
            .insert("content-type", "application/json".parse().unwrap());
        *req.body_mut() = Body::from(body.to_string());
        req
    }

    /// `root`に作品を書き出し、パスを返す。`.cbz`で終わらない名前は作品フォルダにする。
    /// 取得元URLは作品ごとに別になる。`pages`はファイル名と中身。
    fn write_test_work(root: &std::path::Path, name: &str, pages: &[(&str, &[u8])]) -> String {
        use fetchtrove::model::{PageImage, ScrapedWork, WorkKind, WorkMetadata};
        let kind = if name.ends_with(".cbz") {
            WorkKind::Manga
        } else {
            WorkKind::Illustration
        };
        let work = ScrapedWork {
            metadata: WorkMetadata::new(name, format!("https://example.com/{name}")).kind(kind),
            pages: pages
                .iter()
                .enumerate()
                .map(|(i, (file, bytes))| PageImage::in_memory(i as u32, *file, bytes.to_vec()))
                .collect(),
        };
        let path = root.join(name);
        fetchtrove::cbz::write_work(&path, work).unwrap();
        path.display().to_string()
    }

    async fn get_json(app: &Router, uri: &str, token: &str) -> serde_json::Value {
        let (status, body) = send(app, get_with_cookie(uri, token)).await;
        assert_eq!(status, StatusCode::OK, "{uri} {body}");
        body
    }

    async fn get_bytes(app: &Router, uri: &str, token: &str) -> (StatusCode, Vec<u8>) {
        let resp = app.clone().oneshot(get_with_cookie(uri, token)).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        (status, bytes.to_vec())
    }

    /// `path`をクエリに付けたURI。
    fn uri_of(route: &str, path: &str) -> String {
        format!("{route}?path={}", urlencoding::encode(path))
    }

    /// `GET /work`の`version`。
    async fn work_version(app: &Router, token: &str, path: &str) -> String {
        let work = get_json(app, &uri_of("/work", path), token).await;
        work["version"].as_str().unwrap().to_string()
    }

    /// `GET /work`の`pages`。
    async fn work_pages(app: &Router, token: &str, path: &str) -> Vec<serde_json::Value> {
        let work = get_json(app, &uri_of("/work", path), token).await;
        work["pages"].as_array().unwrap().clone()
    }

    fn values<'a>(items: &'a [serde_json::Value], key: &str) -> Vec<&'a str> {
        items.iter().map(|item| item[key].as_str().unwrap()).collect()
    }

    /// `path`のページを`order`(今の並びでの番号)の順にする。番号の無いページは外す。
    async fn edit_pages(app: &Router, token: &str, path: &str, order: &[usize]) -> serde_json::Value {
        let version = work_version(app, token, path).await;
        let pages = work_pages(app, token, path).await;
        let names = values(&pages, "name");
        let order: Vec<&str> = order.iter().map(|&i| names[i]).collect();
        let body = serde_json::json!({ "path": path, "version": version, "expected": names, "order": order });
        let (status, edited) = send(app, json_request("PUT", "/work/pages", token, body)).await;
        assert_eq!(status, StatusCode::OK, "{edited}");
        edited
    }

    /// 作品の全ページの中身。
    async fn page_contents(app: &Router, token: &str, path: &str) -> Vec<String> {
        let mut contents = Vec::new();
        for index in 0..work_pages(app, token, path).await.len() {
            let uri = format!("{}&index={index}", uri_of("/work/page", path));
            let (status, bytes) = get_bytes(app, &uri, token).await;
            assert_eq!(status, StatusCode::OK);
            contents.push(String::from_utf8(bytes).unwrap());
        }
        contents
    }

    async fn trash_paths(app: &Router, token: &str, paths: &[&str]) -> Vec<serde_json::Value> {
        bulk(
            app,
            token,
            "POST",
            "/library/trash",
            serde_json::json!({ "paths": paths }),
        )
        .await
    }

    /// 複数件のAPIを呼び、1件ごとの結果を返す。
    async fn bulk(
        app: &Router,
        token: &str,
        method: &str,
        uri: &str,
        body: serde_json::Value,
    ) -> Vec<serde_json::Value> {
        let (status, body) = send(app, json_request(method, uri, token, body)).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body["results"].as_array().unwrap().clone()
    }

    fn assert_no_errors(results: &[serde_json::Value], count: usize) {
        assert_eq!(results.len(), count, "{results:?}");
        assert!(results.iter().all(|r| r["error"].is_null()), "{results:?}");
    }

    async fn trash_items(app: &Router, token: &str) -> Vec<serde_json::Value> {
        get_json(app, "/library/trash", token).await.as_array().unwrap().clone()
    }

    #[tokio::test]
    async fn works_are_trashed_and_restored_over_http() {
        let dir = tempfile::tempdir().unwrap();
        let kept = write_test_work(dir.path(), "kept.cbz", &[("1.png", b"k")]);
        let cbz = write_test_work(dir.path(), "a.cbz", &[("1.png", b"a")]);
        let folder = write_test_work(dir.path(), "folder", &[("1.png", b"b")]);
        let missing = dir.path().join("none.cbz").display().to_string();
        let (app, token) = library_app(dir.path()).await;
        let encoded_dir = urlencoding::encode(dir.path().to_str().unwrap()).into_owned();
        let listed = async || {
            let list = get_json(&app, &format!("/library?dir={encoded_dir}"), &token).await;
            let mut paths: Vec<String> = values(list["items"].as_array().unwrap(), "path")
                .into_iter()
                .map(String::from)
                .collect();
            paths.sort();
            let (_, feed) = get_bytes(&app, &format!("/opds/library?dir={encoded_dir}"), &token).await;
            let feed = String::from_utf8(feed).unwrap();
            for path in [&kept, &cbz, &folder] {
                let in_feed = feed.contains(&*urlencoding::encode(path));
                assert_eq!(in_feed, paths.contains(path), "一覧とOPDSが同じになる: {path}");
            }
            paths
        };
        assert_eq!(listed().await, [cbz.as_str(), &folder, &kept]);

        // 同じパスが重なっていても、結果は1つにする。
        let results = trash_paths(&app, &token, &[&cbz, &missing, &folder, &cbz]).await;
        assert_eq!(values(&results, "key"), [&cbz, &missing, &folder]);
        assert!(results[0]["error"].is_null(), "{results:?}");
        assert!(results[1]["error"].is_string(), "{results:?}");
        assert!(results[2]["error"].is_null(), "{results:?}");
        assert_eq!(listed().await, [kept.as_str()]);

        let items = trash_items(&app, &token).await;
        assert_eq!(items.len(), 2, "{items:?}");
        let item = items.iter().find(|item| item["originalPath"] == cbz.as_str()).unwrap();
        assert!(item["bytes"].as_i64().unwrap() > 0 && item["deletedAt"].as_i64().unwrap() > 0);
        assert_eq!(
            *item,
            serde_json::json!({
                "id": item["id"], "kind": "work", "title": "a.cbz", "originalPath": cbz, "position": null,
                "bytes": item["bytes"], "deletedAt": item["deletedAt"], "deletedBy": "reader",
                "waitsForWork": false,
            })
        );

        let ids: Vec<&str> = values(&items, "id").into_iter().chain(["unknown"]).collect();
        let body = serde_json::json!({ "ids": ids });
        let results = bulk(&app, &token, "POST", "/library/trash/restore", body).await;
        assert_eq!(results.len(), 3);
        for result in &results {
            assert_eq!(result["error"].is_string(), result["key"] == "unknown", "{result}");
        }
        assert_eq!(listed().await, [cbz.as_str(), &folder, &kept]);
        assert!(trash_items(&app, &token).await.is_empty());

        assert_no_errors(&trash_paths(&app, &token, &[]).await, 0);
    }

    #[tokio::test]
    async fn pages_are_restored_to_their_order_whatever_order_the_ids_arrive_in() {
        let dir = tempfile::tempdir().unwrap();
        let pages: [(&str, &[u8]); 5] = [
            ("a.png", b"0"),
            ("b.png", b"1"),
            ("c.png", b"2"),
            ("d.png", b"3"),
            ("e.png", b"4"),
        ];
        let work = write_test_work(dir.path(), "work.cbz", &pages);
        let (app, token) = library_app(dir.path()).await;
        edit_pages(&app, &token, &work, &[1]).await;
        // 作品もゴミ箱にあれば、作品を先に戻す。
        assert_no_errors(&trash_paths(&app, &token, &[&work]).await, 1);

        let items = trash_items(&app, &token).await;
        assert_eq!(items.len(), 5);
        assert_eq!(items.iter().filter(|item| item["waitsForWork"] == true).count(), 4);
        let mut ids: Vec<&str> = values(&items, "id");
        ids.reverse();
        ids.push(ids[0]);
        let body = serde_json::json!({ "ids": ids });
        let results = bulk(&app, &token, "POST", "/library/trash/restore", body).await;
        assert_no_errors(&results, 5);
        assert_eq!(page_contents(&app, &token, &work).await, ["0", "1", "2", "3", "4"]);
    }

    #[tokio::test]
    async fn purging_needs_either_ids_or_all() {
        let dir = tempfile::tempdir().unwrap();
        let (app, token) = library_app(dir.path()).await;
        let everything = serde_json::json!({ "all": true });
        let results = bulk(&app, &token, "DELETE", "/library/trash", everything.clone()).await;
        assert_no_errors(&results, 0);

        let mut works = Vec::new();
        for name in ["a.cbz", "b.cbz"] {
            let work = write_test_work(dir.path(), name, &[("1.png", b"0"), ("2.png", b"1")]);
            edit_pages(&app, &token, &work, &[0]).await;
            assert_no_errors(&trash_paths(&app, &token, &[&work]).await, 1);
            works.push(work);
        }
        let items = trash_items(&app, &token).await;
        assert_eq!(items.len(), 4);
        let first = items
            .iter()
            .find(|item| item["kind"] == "work" && item["originalPath"] == works[0].as_str())
            .unwrap();

        for body in [
            serde_json::json!({}),
            serde_json::json!({ "all": false }),
            serde_json::json!({ "ids": null }),
            serde_json::json!({ "ids": [first["id"]], "all": true }),
            serde_json::json!({ "ids": [], "all": true }),
        ] {
            let req = json_request("DELETE", "/library/trash", &token, body.clone());
            assert_eq!(send(&app, req).await.0, StatusCode::BAD_REQUEST, "{body}");
        }
        let nothing = serde_json::json!({ "ids": [] });
        assert_no_errors(&bulk(&app, &token, "DELETE", "/library/trash", nothing).await, 0);
        assert_eq!(trash_items(&app, &token).await.len(), 4, "何も消さない");

        // 作品を消すと、その作品から外したページも消える。
        let body = serde_json::json!({ "ids": ["unknown", first["id"]] });
        let results = bulk(&app, &token, "DELETE", "/library/trash", body).await;
        assert_eq!(results.len(), 2);
        for result in &results {
            assert_eq!(result["error"].is_string(), result["key"] == "unknown", "{result}");
        }
        assert_eq!(trash_items(&app, &token).await.len(), 2);

        // 作品と、その作品から外したページを一度に消しても、どちらも成功になる。
        let results = bulk(&app, &token, "DELETE", "/library/trash", everything).await;
        assert_no_errors(&results, 2);
        assert!(trash_items(&app, &token).await.is_empty());
        let trash = dir.path().join(fetchtrove::trash::TRASH_DIR_NAME);
        assert_eq!(std::fs::read_dir(trash).unwrap().count(), 0);
    }

    #[tokio::test]
    async fn trash_thumbnails_are_served_for_works_and_image_pages() {
        let dir = tempfile::tempdir().unwrap();
        let indexed = write_test_work(dir.path(), "indexed.cbz", &[("1.gif", GIF)]);
        let work = write_test_work(
            dir.path(),
            "folder",
            &[
                ("1.gif", GIF),
                ("2.mp4", b"video"),
                ("3.png", b"broken"),
                ("4.gif", GIF),
            ],
        );
        let (app, token) = library_app(dir.path()).await;
        let list_uri = format!("/library?dir={}", urlencoding::encode(dir.path().to_str().unwrap()));
        get_json(&app, &list_uri, &token).await;
        edit_pages(&app, &token, &work, &[3]).await;
        assert_no_errors(&trash_paths(&app, &token, &[&indexed]).await, 1);

        for item in trash_items(&app, &token).await {
            let uri = format!("/library/trash/thumbnail?id={}", item["id"].as_str().unwrap());
            let (status, bytes) = get_bytes(&app, &uri, &token).await;
            // 動画のページと、画像として読めないページは404。
            if matches!(item["position"].as_i64(), Some(1 | 2)) {
                assert_eq!(status, StatusCode::NOT_FOUND, "{item}");
                continue;
            }
            assert_eq!(status, StatusCode::OK, "{item}");
            assert!(bytes.starts_with(&[0xFF, 0xD8, 0xFF]), "縮小したJPEGを返す: {item}");
            let (_, etag) = get_etag(&app, &uri, &token, None).await;
            let (status, _) = get_etag(&app, &uri, &token, etag.as_deref()).await;
            assert_eq!(status, StatusCode::NOT_MODIFIED);
        }
        let (status, _) = get_bytes(&app, "/library/trash/thumbnail?id=unknown", &token).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
    }

    #[tokio::test]
    async fn blocked_urls_are_listed_and_unblocked() {
        let dir = tempfile::tempdir().unwrap();
        let work = write_test_work(dir.path(), "a.cbz", &[("1.png", b"a")]);
        let (app, token) = library_app(dir.path()).await;
        assert_eq!(
            get_json(&app, "/library/blocked-urls", &token).await,
            serde_json::json!([])
        );
        trash_paths(&app, &token, &[&work]).await;

        let blocked = get_json(&app, "/library/blocked-urls", &token).await;
        assert!(blocked[0]["createdAt"].as_i64().unwrap() > 0);
        assert_eq!(
            blocked,
            serde_json::json!([
                { "url": "https://example.com/a.cbz", "title": "a.cbz", "createdAt": blocked[0]["createdAt"] },
            ])
        );
        let uri = format!(
            "/library/blocked-urls?url={}",
            urlencoding::encode("https://example.com/a.cbz")
        );
        for (expected, message) in [
            (StatusCode::NO_CONTENT, ""),
            (StatusCode::NOT_FOUND, "このURLはブロックされていません"),
        ] {
            let (status, body) = send(&app, request_with_cookie("DELETE", &uri, &token)).await;
            assert_eq!((status, body), (expected, message.into()));
        }
        assert_eq!(
            get_json(&app, "/library/blocked-urls", &token).await,
            serde_json::json!([])
        );
    }

    #[tokio::test]
    async fn pages_are_edited_over_http() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["work.cbz", "folder"] {
            let work = write_test_work(dir.path(), name, &[("a.png", b"0"), ("b.jpg", b"1"), ("c.gif", b"2")]);
            let (app, token) = library_app(dir.path()).await;
            let pages = work_pages(&app, &token, &work).await;
            assert_eq!(values(&pages, "name"), ["000.png", "001.jpg", "002.gif"]);

            let edited = edit_pages(&app, &token, &work, &[2, 0]).await;
            assert_eq!(edited, serde_json::json!({ "pageCount": 2, "thumbnailChanged": true }));
            let pages = work_pages(&app, &token, &work).await;
            assert_eq!(values(&pages, "name"), ["000.gif", "001.png"]);
            assert_eq!(page_contents(&app, &token, &work).await, ["2", "0"]);
            let items = trash_items(&app, &token).await;
            assert_eq!(items.len(), 1);
            assert_eq!((&items[0]["kind"], &items[0]["position"]), (&"page".into(), &1.into()));
        }
    }

    #[tokio::test]
    async fn editing_with_a_stale_list_returns_409() {
        let dir = tempfile::tempdir().unwrap();
        let work = write_test_work(dir.path(), "work.cbz", &[("a.png", b"0"), ("b.png", b"1")]);
        let missing = dir.path().join("none.cbz").display().to_string();
        let (app, token) = library_app(dir.path()).await;
        let version = work_version(&app, &token, &work).await;
        let edit = async |path: &str, order: &[&str]| {
            let expected = ["000.png", "001.png"];
            let body = serde_json::json!({ "path": path, "version": version, "expected": expected, "order": order });
            send(&app, json_request("PUT", "/work/pages", &token, body)).await
        };
        for (path, order, expected) in [
            (work.as_str(), &[][..], StatusCode::BAD_REQUEST),
            (&work, &["other.png"], StatusCode::BAD_REQUEST),
            (&missing, &["001.png"], StatusCode::NOT_FOUND),
            ("/etc/x.cbz", &["001.png"], StatusCode::FORBIDDEN),
            (&work, &["001.png"], StatusCode::OK),
            (&work, &["001.png"], StatusCode::CONFLICT),
        ] {
            let (status, body) = edit(path, order).await;
            assert_eq!(status, expected, "{path} {order:?} {body}");
        }
        assert_eq!(page_contents(&app, &token, &work).await, ["1"]);
    }

    /// 並び替えの前後で名前の並びが同じでも、古い画面からの保存は断る。
    #[tokio::test]
    async fn a_stale_edit_after_a_swap_returns_409_and_trashes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["work.cbz", "folder"] {
            let work = write_test_work(dir.path(), name, &[("a.png", b"0"), ("b.png", b"1")]);
            let (app, token) = library_app(dir.path()).await;
            let stale = work_version(&app, &token, &work).await;
            let save = async |version: Option<&str>, order: &[&str]| {
                let mut body = serde_json::json!({ "path": work, "expected": ["000.png", "001.png"], "order": order });
                if let Some(version) = version {
                    body["version"] = version.into();
                }
                send(&app, json_request("PUT", "/work/pages", &token, body)).await.0
            };
            assert_eq!(save(None, &["001.png"]).await, StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(save(Some(&stale), &["001.png", "000.png"]).await, StatusCode::OK);
            assert_eq!(save(Some(&stale), &["001.png"]).await, StatusCode::CONFLICT);
            assert_eq!(page_contents(&app, &token, &work).await, ["1", "0"]);
            assert!(trash_items(&app, &token).await.is_empty());

            // 読み直せば続けて編集できる。URLの版も同じもの。
            let version = work_version(&app, &token, &work).await;
            for page in work_pages(&app, &token, &work).await {
                assert!(
                    page["url"].as_str().unwrap().ends_with(&format!("&v={version}")),
                    "{page}"
                );
            }
            assert_eq!(save(Some(&version), &["001.png"]).await, StatusCode::OK);
            assert_eq!(page_contents(&app, &token, &work).await, ["0"]);
        }
    }

    #[tokio::test]
    async fn edited_pages_are_not_served_from_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["work.cbz", "folder"] {
            let work = write_test_work(dir.path(), name, &[("a.png", b"page-0"), ("b.png", b"page-1")]);
            let (app, token) = library_app(dir.path()).await;
            let before = work_pages(&app, &token, &work).await;
            assert_eq!(
                before,
                work_pages(&app, &token, &work).await,
                "変わっていなければ同じURL"
            );
            let uri = |pages: &[serde_json::Value]| {
                let url = pages[0]["url"].as_str().unwrap();
                url.strip_prefix("/api").unwrap().to_string()
            };
            let (status, etag) = get_etag(&app, &uri(&before), &token, None).await;
            assert_eq!(status, StatusCode::OK);
            let etag = etag.unwrap();

            edit_pages(&app, &token, &work, &[1, 0]).await;
            let after = work_pages(&app, &token, &work).await;
            for (before, after) in before.iter().zip(&after) {
                assert_ne!(before["url"], after["url"]);
            }
            for uri in [uri(&before), uri(&after)] {
                let (status, _) = get_etag(&app, &uri, &token, Some(&etag)).await;
                assert_eq!(status, StatusCode::OK, "{uri}");
                assert_eq!(get_bytes(&app, &uri, &token).await.1, b"page-1");
            }
        }
    }

    /// 編集する前に開いた画面が、古い版のURLで新しい中身を受け取っても、キャッシュさせない。
    #[tokio::test]
    async fn pages_requested_with_a_stale_version_are_not_cached() {
        const CACHED: &str = crate::mime::IMAGE_CACHE_CONTROL;
        let dir = tempfile::tempdir().unwrap();
        for name in ["work.cbz", "folder"] {
            let pages: &[(&str, &[u8])] = &[("a.png", b"page-0"), ("b.png", b"page-1"), ("c.webm", b"video")];
            let work = write_test_work(dir.path(), name, pages);
            let (app, token) = library_app(dir.path()).await;
            let get = async |uri: &str, header: Option<(&str, &str)>| {
                let mut request = get_with_cookie(uri, &token);
                if let Some((name, value)) = header {
                    let name: axum::http::HeaderName = name.parse().unwrap();
                    request.headers_mut().insert(name, value.parse().unwrap());
                }
                let response = app.clone().oneshot(request).await.unwrap();
                let header = |name: &str| {
                    let value = response.headers().get(name);
                    value.map(|v| v.to_str().unwrap().to_string()).unwrap_or_default()
                };
                (response.status(), header("cache-control"), header("etag"))
            };
            let uris = async || -> Vec<String> {
                let pages = work_pages(&app, &token, &work).await;
                let urls = values(&pages, "url").into_iter();
                urls.map(|url| url.strip_prefix("/api").unwrap().to_string()).collect()
            };
            let before = uris().await;
            for uri in &before {
                assert_eq!(get(uri, None).await.1, CACHED, "{uri}");
            }
            edit_pages(&app, &token, &work, &[1, 0, 2]).await;
            for (old, new) in before.iter().zip(uris().await) {
                let (status, cache, etag) = get(old, None).await;
                assert_eq!((status, cache.as_str()), (StatusCode::OK, "no-store"), "{old}");
                let (status, cache, _) = get(old, Some(("if-none-match", &etag))).await;
                assert_eq!(
                    (status, cache.as_str()),
                    (StatusCode::NOT_MODIFIED, "no-store"),
                    "{old}"
                );
                assert_eq!(get(&new, None).await.1, CACHED, "{new}");
                let without_version = new.split("&v=").next().unwrap();
                assert_eq!(get(without_version, None).await.1, CACHED);
            }
            let (status, cache, _) = get(&before[2], Some(("range", "bytes=1-2"))).await;
            assert_eq!((status, cache.as_str()), (StatusCode::PARTIAL_CONTENT, "no-store"));
        }
    }

    #[tokio::test]
    async fn the_thumbnail_url_changes_after_the_first_page_changes() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["work.cbz", "folder"] {
            write_test_work(dir.path(), name, &[("a.gif", GIF), ("b.gif", GIF)]);
        }
        let (app, token) = library_app(dir.path()).await;
        let encoded_dir = urlencoding::encode(dir.path().to_str().unwrap()).into_owned();
        let thumbnails = async || {
            let list = get_json(&app, &format!("/library?dir={encoded_dir}&sort=path"), &token).await;
            let urls: Vec<String> = values(list["items"].as_array().unwrap(), "thumbnailUrl")
                .into_iter()
                .map(String::from)
                .collect();
            let (_, feed) = get_bytes(&app, &format!("/opds/library?dir={encoded_dir}"), &token).await;
            let feed = String::from_utf8(feed).unwrap();
            for url in &urls {
                let uri = url.strip_prefix("/api").unwrap();
                assert_eq!(get_bytes(&app, uri, &token).await.0, StatusCode::OK);
                let escaped = format!("\"{}\"", url.replace('&', "&amp;"));
                assert!(feed.contains(&escaped), "OPDSも同じURLにする: {escaped} {feed}");
            }
            urls
        };
        let before = thumbnails().await;
        assert_eq!(before.len(), 2);
        assert_eq!(before, thumbnails().await, "変わっていなければ同じURL");
        for name in ["work.cbz", "folder"] {
            edit_pages(&app, &token, dir.path().join(name).to_str().unwrap(), &[1, 0]).await;
        }
        for (before, after) in before.iter().zip(thumbnails().await) {
            assert_ne!(*before, after);
        }
    }

    #[tokio::test]
    async fn trash_routes_require_the_tasks_permission() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "viewer", "password123", false)
            .await
            .unwrap();
        let others: Vec<_> = crate::permissions::Permission::ALL
            .iter()
            .copied()
            .filter(|p| *p != crate::permissions::Permission::Tasks)
            .collect();
        crate::permissions::replace_for_user(&state.db, &user.id, &others)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        for (method, uri, body) in [
            ("POST", "/library/trash", serde_json::json!({ "paths": [] })),
            ("POST", "/library/trash/restore", serde_json::json!({ "ids": [] })),
            ("DELETE", "/library/trash", serde_json::json!({ "all": true })),
            ("GET", "/library/trash", serde_json::Value::Null),
            ("GET", "/library/trash/thumbnail?id=a", serde_json::Value::Null),
            (
                "PUT",
                "/work/pages",
                serde_json::json!({ "path": "output/a.cbz", "version": "", "expected": [], "order": [] }),
            ),
            ("GET", "/library/blocked-urls", serde_json::Value::Null),
            ("DELETE", "/library/blocked-urls?url=a", serde_json::Value::Null),
        ] {
            let (status, _) = send(&app, json_request(method, uri, &token, body)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn the_trash_folder_is_not_reachable_as_a_work() {
        let dir = tempfile::tempdir().unwrap();
        let work = write_test_work(dir.path(), "a.cbz", &[("1.png", b"a")]);
        let (app, token) = library_app(dir.path()).await;
        assert_no_errors(&trash_paths(&app, &token, &[&work]).await, 1);
        let id = trash_items(&app, &token).await[0]["id"].as_str().unwrap().to_string();
        let trash_dir = dir.path().join(fetchtrove::trash::TRASH_DIR_NAME).join(id);
        let trashed = trash_dir.join("work").join("a.cbz");
        assert!(trashed.is_file());

        let trashed = trashed.to_str().unwrap();
        for (route, rest) in [
            ("/work", ""),
            ("/work/page", "&index=0"),
            ("/work/download", ""),
            ("/library/thumbnail", ""),
            ("/work/attachments", ""),
            ("/work/attachment-file", "&file=a"),
        ] {
            let uri = format!("{}{rest}", uri_of(route, trashed));
            assert_eq!(get_bytes(&app, &uri, &token).await.0, StatusCode::FORBIDDEN, "{uri}");
        }
        let body = serde_json::json!({ "path": trashed, "version": "", "expected": ["000.png"], "order": ["000.png"] });
        let (status, _) = send(&app, json_request("PUT", "/work/pages", &token, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let results = trash_paths(&app, &token, &[trashed]).await;
        assert!(results[0]["error"].is_string(), "{results:?}");
    }

    // ---- タスクの一括作成 ----

    #[tokio::test]
    async fn bulk_create_creates_valid_urls_and_reports_skipped_and_failed_ones_per_url() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let app = build_api_router(state);

        // 既存タスク(同じURLは一括作成でスキップされるはず)。DNS解決を
        // 伴わないよう、URLはグローバルなIPアドレスのリテラルにする。
        let (status, _) = send(
            &app,
            post_json_with_cookie(
                "/tasks",
                &token,
                r#"{"name":"既存","url":"http://1.1.1.1/existing","outputDir":"output"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);

        let body = r#"{
            "items": [
                {"url": "http://1.1.1.1/a", "name": "作品A"},
                {"url": "  http://1.1.1.1/b  "},
                {"url": "http://1.1.1.1/existing"},
                {"url": "http://1.1.1.1/a"},
                {"url": "http://127.0.0.1/internal"},
                {"url": "not a url"}
            ],
            "outputDir": "output",
            "autoRun": true,
            "intervalMinutes": 30
        }"#;
        let (status, resp) = send(&app, post_json_with_cookie("/tasks/bulk", &token, body)).await;
        assert_eq!(status, StatusCode::OK, "{resp}");
        let results = resp["results"].as_array().unwrap();
        let statuses: Vec<&str> = results.iter().map(|r| r["status"].as_str().unwrap()).collect();
        assert_eq!(
            statuses,
            ["created", "created", "skipped", "skipped", "failed", "failed"],
            "{resp}"
        );

        // 名前の指定が無ければURL(前後の空白は除く)、共通オプションは全件に効く。
        assert_eq!(results[0]["task"]["name"], "作品A");
        assert_eq!(results[1]["url"], "http://1.1.1.1/b");
        assert_eq!(results[1]["task"]["name"], "http://1.1.1.1/b");
        for created in &results[..2] {
            assert_eq!(created["task"]["autoRun"], true);
            assert_eq!(created["task"]["intervalMinutes"], 30);
            assert_eq!(created["task"]["outputDir"], "output");
        }

        let (_, list) = send(&app, get_with_cookie("/tasks", &token)).await;
        assert_eq!(list.as_array().unwrap().len(), 3, "既存1件 + 作成2件");
    }

    #[tokio::test]
    async fn bulk_create_rejects_the_whole_request_for_an_empty_list_or_a_disallowed_output_dir() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let app = build_api_router(state);

        let (status, _) = send(
            &app,
            post_json_with_cookie("/tasks/bulk", &token, r#"{"items":[],"outputDir":"output"}"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = send(
            &app,
            post_json_with_cookie(
                "/tasks/bulk",
                &token,
                r#"{"items":[{"url":"http://1.1.1.1/a"}],"outputDir":"/etc"}"#,
            ),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (_, list) = send(&app, get_with_cookie("/tasks", &token)).await;
        assert!(
            list.as_array().unwrap().is_empty(),
            "拒否したリクエストでは何も作らない"
        );
    }

    // ---- 管理者設定(プロキシ) ----

    async fn admin_token(state: &AppState) -> String {
        let user = crate::users::create(&state.db, "admin", "password123", true)
            .await
            .unwrap();
        crate::session::create(&state.db, &user.id).await.unwrap()
    }

    fn put_json_with_cookie(uri: &str, token: &str, body: &str) -> Request<Body> {
        Request::builder()
            .method("PUT")
            .uri(uri)
            .header("cookie", format!("{}={token}", crate::auth::SESSION_COOKIE))
            .header("content-type", "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    }

    /// リクエストを送り、ステータスと本文(JSONなら値、そうでなければ文字列)を返す。
    pub(crate) async fn send(app: &Router, req: Request<Body>) -> (StatusCode, serde_json::Value) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).to_string()));
        (status, value)
    }

    async fn settings(app: &Router, token: &str) -> serde_json::Value {
        let (status, body) = send(app, get_with_cookie("/admin/settings", token)).await;
        assert_eq!(status, StatusCode::OK);
        body
    }

    #[tokio::test]
    async fn the_proxy_setting_is_admin_only() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);

        let (status, _) = send(&app, get_with_cookie("/admin/settings", &token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            &app,
            put_json_with_cookie("/admin/settings", &token, r#"{"proxy":{"urls":["http://p:1"]}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    // ---- 外部ツール(yt-dlp・ffmpeg) ----

    fn request_with_cookie(method: &str, uri: &str, token: &str) -> Request<Body> {
        Request::builder()
            .method(method)
            .uri(uri)
            .header("cookie", format!("{}={token}", crate::auth::SESSION_COOKIE))
            .body(Body::empty())
            .unwrap()
    }

    #[tokio::test]
    async fn external_tools_are_admin_only() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);

        for (method, uri) in [
            ("GET", "/admin/tools"),
            ("POST", "/admin/tools/yt-dlp/install"),
            ("DELETE", "/admin/tools/yt-dlp"),
        ] {
            let (status, _) = send(&app, request_with_cookie(method, uri, &token)).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
    }

    #[tokio::test]
    async fn plugin_settings_are_admin_only_and_validate_the_folder_template() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let user_token = crate::session::create(&state.db, &user.id).await.unwrap();
        let token = admin_token(&state).await;
        let app = build_api_router(state);

        let (status, _) = send(&app, get_with_cookie("/admin/plugins", &user_token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let body = r#"{"folderTemplate":"{author}"}"#;
        let (status, _) = send(&app, put_json_with_cookie("/admin/plugins/x", &user_token, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            body["plugins"],
            serde_json::json!([]),
            "テストではプラグインを読み込まない"
        );
        assert_eq!(body["folderTemplateVariables"][0]["name"], "domain");
        assert_eq!(body["defaultFolderTemplate"], "<domain>/{author}");
        assert_eq!(body["builtinFolderTemplate"], "<domain>/{author}");

        let put = |body: &str| put_json_with_cookie("/admin/plugins/x", &token, body);
        let (status, _) = send(&app, put(r#"{"folderTemplate":"{title}"}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "使えない変数は拒否する");
        let (status, _) = send(&app, put(r#"{"folderTemplate":"../{author}"}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "上の階層へは出られない");
        let (status, _) = send(&app, put(r#"{"folderTemplate":"{author}"}"#)).await;
        assert_eq!(
            status,
            StatusCode::NOT_FOUND,
            "ロードされていないプラグインには保存しない"
        );

        let grouping = |token: &str, body: &str| put_json_with_cookie("/admin/plugins/x/library-grouping", token, body);
        let body = r#"{"libraryGrouping":"author"}"#;
        let (status, _) = send(&app, grouping(&user_token, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(&app, grouping(&token, body)).await;
        assert_eq!(status, StatusCode::NOT_FOUND);
        let (status, _) = send(&app, grouping(&token, r#"{"libraryGrouping":"series"}"#)).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "知らないまとめ方は拒否する");
    }

    #[tokio::test]
    async fn the_default_folder_template_is_validated_saved_and_can_be_reset() {
        let state = test_state().await;
        let manager = state.plugin_manager.clone();
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let user_token = crate::session::create(&state.db, &user.id).await.unwrap();
        let token = admin_token(&state).await;
        let app = build_api_router(state);
        let url = "https://example.com/1";

        let body = r#"{"folderTemplate":"{kind}"}"#;
        let (status, _) = send(&app, put_json_with_cookie("/admin/folder-template", &user_token, body)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let put = |body: &str| put_json_with_cookie("/admin/folder-template", &token, body);
        let (status, _) = send(&app, put(r#"{"folderTemplate":"<domain>/{title}"}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert_eq!(manager.folder_template_for(url), "<domain>/{author}");

        let (status, _) = send(&app, put(r#"{"folderTemplate":" {kind}/<domain> "}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["defaultFolderTemplate"], "{kind}/<domain>");
        assert_eq!(
            manager.folder_template_for(url),
            "{kind}/<domain>",
            "実行中の設定にも反映する"
        );

        let (status, _) = send(&app, put(r#"{"folderTemplate":""}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT, "空文字は出力先の直下");
        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["defaultFolderTemplate"], "");

        let (status, _) = send(&app, put(r#"{"folderTemplate":null}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["defaultFolderTemplate"], "<domain>/{author}");
        assert_eq!(manager.folder_template_for(url), "<domain>/{author}");
    }

    #[tokio::test]
    async fn plugins_can_only_be_changed_by_an_admin_and_bad_sources_are_rejected() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let user_token = crate::session::create(&state.db, &user.id).await.unwrap();
        let token = admin_token(&state).await;
        let app = build_api_router(state);

        let calls = |token: &str| {
            [
                post_json_with_cookie("/admin/plugin-installs", token, r#"{"repo":"not a repo"}"#),
                post_json_with_cookie("/admin/plugin-uploads", token, "not wasm"),
                request_with_cookie("DELETE", "/admin/plugins/missing", token),
                get_with_cookie("/admin/plugin-releases?repo=bad", token),
                put_json_with_cookie("/admin/plugin-github-token", token, r#"{"token":"a b"}"#),
            ]
        };
        for req in calls(&user_token) {
            assert_eq!(send(&app, req).await.0, StatusCode::FORBIDDEN);
        }
        let mut statuses = Vec::new();
        for req in calls(&token) {
            statuses.push(send(&app, req).await.0.as_u16());
        }
        // 2件目の500は、このテストの`PluginManager::empty`には導入先のフォルダが無いため。
        assert_eq!(statuses, [400, 500, 404, 400, 400]);
    }

    #[tokio::test]
    async fn the_plugin_list_never_returns_the_github_token() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let app = build_api_router(state);
        let put = |body: &str| put_json_with_cookie("/admin/plugin-github-token", &token, body);

        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["plugins"], serde_json::json!([]));
        assert_eq!(body["hasGithubToken"], false);

        assert_eq!(
            send(&app, put(r#"{"token":" ghp_secret "}"#)).await.0,
            StatusCode::NO_CONTENT
        );
        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["hasGithubToken"], true);
        assert!(!body.to_string().contains("ghp_secret"));

        assert_eq!(send(&app, put(r#"{"token":null}"#)).await.0, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/plugins", &token)).await;
        assert_eq!(body["hasGithubToken"], false);
    }

    #[tokio::test]
    async fn domain_settings_are_admin_only_validated_and_replaced_as_a_whole() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "alice", "password123", false)
            .await
            .unwrap();
        let user_token = crate::session::create(&state.db, &user.id).await.unwrap();
        let token = admin_token(&state).await;
        let app = build_api_router(state);

        let (status, _) = send(&app, get_with_cookie("/admin/domain-settings", &user_token)).await;
        assert_eq!(status, StatusCode::FORBIDDEN);
        let (status, _) = send(
            &app,
            put_json_with_cookie("/admin/domain-settings", &user_token, r#"{"rules":[]}"#),
        )
        .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, body) = send(&app, get_with_cookie("/admin/domain-settings", &token)).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["rules"], serde_json::json!([]));

        let put = |body: &str| put_json_with_cookie("/admin/domain-settings", &token, body);
        let good = r#"{"rules":[
            {"pattern":" *.Example.com ","minIntervalMs":2000,"concurrency":null},
            {"pattern":"*","minIntervalMs":null,"concurrency":4}
        ]}"#;
        let (status, _) = send(&app, put(good)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        for bad in [
            r#"{"rules":[{"pattern":"https://example.com","minIntervalMs":1,"concurrency":null}]}"#,
            r#"{"rules":[{"pattern":"example.com","minIntervalMs":null,"concurrency":0}]}"#,
            r#"{"rules":[{"pattern":"example.com","minIntervalMs":null,"concurrency":null}]}"#,
            r#"{"rules":[{"pattern":"a.example","minIntervalMs":1,"concurrency":null},
                        {"pattern":"A.example","minIntervalMs":2,"concurrency":null}]}"#,
        ] {
            let (status, _) = send(&app, put(bad)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
        }

        let (_, body) = send(&app, get_with_cookie("/admin/domain-settings", &token)).await;
        assert_eq!(
            body["rules"],
            serde_json::json!([
                {"pattern": "*", "minIntervalMs": null, "concurrency": 4},
                {"pattern": "*.example.com", "minIntervalMs": 2000, "concurrency": null},
            ]),
            "不正な入力では何も変わらない"
        );

        let (status, _) = send(&app, put(r#"{"rules":[]}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/domain-settings", &token)).await;
        assert_eq!(body["rules"], serde_json::json!([]));
    }

    #[tokio::test]
    async fn yt_dlp_max_height_is_validated_saved_and_reported() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let app = build_api_router(state.clone());
        let put = |body: &str| put_json_with_cookie("/admin/tools/settings", &token, body);

        let (status, _) = send(&app, put(r#"{"maxHeight":999}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "選べない値は拒否する");

        let (status, _) = send(&app, put(r#"{"maxHeight":720}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/tools", &token)).await;
        assert_eq!(body["settings"]["maxHeight"], 720);

        let (status, _) = send(&app, put(r#"{"maxHeight":null}"#)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, body) = send(&app, get_with_cookie("/admin/tools", &token)).await;
        assert_eq!(body["settings"]["maxHeight"], serde_json::Value::Null);
    }

    #[tokio::test]
    async fn cookies_can_be_registered_validated_and_deleted_without_being_returned() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let tools_dir = state.tools.dir().to_path_buf();
        let _ = std::fs::remove_dir_all(&tools_dir);
        let app = build_api_router(state.clone());
        let cookies_body = serde_json::json!({
            "content": "# Netscape HTTP Cookie File\n.video.example\tTRUE\t/\tTRUE\t1893456000\ttoken\tsecret-value\n"
        })
        .to_string();

        let (status, _) = send(
            &app,
            put_json_with_cookie("/admin/tools/cookies", &token, r#"{"content":"not cookies"}"#),
        )
        .await;
        assert_eq!(status, StatusCode::BAD_REQUEST);

        let (status, _) = send(
            &app,
            put_json_with_cookie("/admin/tools/cookies", &token, &cookies_body),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let cookies = fetchtrove::tools::cookies_path(&tools_dir);
        assert!(cookies.is_file());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&cookies).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "所有者だけが読めること");
        }
        let (_, body) = send(&app, get_with_cookie("/admin/tools", &token)).await;
        assert_eq!(body["settings"]["hasCookies"], true);
        assert!(!body.to_string().contains("secret-value"), "内容は返さない");

        let (status, _) = send(&app, request_with_cookie("DELETE", "/admin/tools/cookies", &token)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(!cookies.exists());
        std::fs::remove_dir_all(&tools_dir).ok();
    }

    #[tokio::test]
    async fn external_tools_report_their_status_and_reject_unknown_ids() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let tools_dir = state.tools.dir().to_path_buf();
        let app = build_api_router(state.clone());

        let (status, body) = send(&app, get_with_cookie("/admin/tools", &token)).await;
        assert_eq!(status, StatusCode::OK);
        let ids: Vec<_> = body["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["id"].clone())
            .collect();
        assert_eq!(ids, vec!["yt-dlp", "ffmpeg"]);
        assert_eq!(body["tools"][0]["envVar"], "FETCHTROVE_YTDLP_PATH");
        assert_eq!(body["job"], serde_json::Value::Null);

        let (status, _) = send(
            &app,
            request_with_cookie("POST", "/admin/tools/unknown/install", &token),
        )
        .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        // 実行中のジョブがあれば、導入・削除とも受け付けない(実際の取得は始めない)。
        assert!(state.tools.try_start(fetchtrove::tools::Tool::Ffmpeg));
        if std::env::var_os("FETCHTROVE_YTDLP_PATH").is_none() {
            let (status, _) = send(&app, request_with_cookie("POST", "/admin/tools/yt-dlp/install", &token)).await;
            assert!(
                matches!(status, StatusCode::CONFLICT | StatusCode::BAD_REQUEST),
                "実行中なら409(未対応環境なら400): {status}"
            );
        }
        let (status, _) = send(&app, request_with_cookie("DELETE", "/admin/tools/yt-dlp", &token)).await;
        assert_eq!(status, StatusCode::CONFLICT);
        state.tools.finish(Ok("test".into()));

        // 自動導入したものを削除できる(無くてもエラーにしない)。
        std::fs::create_dir_all(&tools_dir).unwrap();
        let managed = fetchtrove::tools::managed_path(&tools_dir, fetchtrove::tools::Tool::YtDlp);
        std::fs::write(&managed, b"").unwrap();
        let (status, _) = send(&app, request_with_cookie("DELETE", "/admin/tools/yt-dlp", &token)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        assert!(!managed.exists());
        let (status, _) = send(&app, request_with_cookie("DELETE", "/admin/tools/yt-dlp", &token)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        std::fs::remove_dir_all(&tools_dir).ok();
    }

    #[tokio::test]
    async fn saving_a_proxy_applies_it_at_runtime_and_never_returns_the_password() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let manager = state.plugin_manager.clone();
        let app = build_api_router(state);

        let initial = settings(&app, &token).await;
        assert_eq!(initial["proxy"]["urls"], serde_json::json!([]));
        assert_eq!(initial["proxy"]["hasPassword"], false);
        assert_eq!(initial["effectiveProxies"], serde_json::json!([]));

        // 認証情報つきのURLで保存 → URLからは認証情報が分離され、パスワードは返らない。
        let body = r#"{"proxy":{"urls":["http://user:s3cret@proxy.example:8080"],"noProxy":"localhost"}}"#;
        let (status, _) = send(&app, put_json_with_cookie("/admin/settings", &token, body)).await;
        assert_eq!(status, StatusCode::NO_CONTENT);

        let saved = settings(&app, &token).await;
        assert_eq!(saved["proxy"]["urls"][0], "http://proxy.example:8080");
        assert_eq!(saved["proxy"]["username"], "user");
        assert_eq!(saved["proxy"]["hasPassword"], true);
        assert_eq!(saved["proxy"]["noProxy"], "localhost");
        assert!(
            !saved.to_string().contains("s3cret"),
            "パスワードはレスポンスのどこにも出ない"
        );
        // 実行中のFetcherに反映され、表示用には認証情報が伏せられている。
        assert_eq!(
            saved["effectiveProxies"],
            serde_json::json!(["http://proxy.example:8080"])
        );
        assert_eq!(manager.proxy().as_deref(), Some("http://proxy.example:8080"));

        // プロキシを解除すると、実行中のFetcherからも外れ、認証情報も消える。
        let (status, _) = send(
            &app,
            put_json_with_cookie("/admin/settings", &token, r#"{"proxy":{"urls":[]}}"#),
        )
        .await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let cleared = settings(&app, &token).await;
        assert_eq!(cleared["proxy"]["urls"], serde_json::json!([]));
        assert_eq!(cleared["proxy"]["hasPassword"], false);
        assert_eq!(cleared["effectiveProxies"], serde_json::json!([]));
        assert_eq!(manager.proxy(), None);
    }

    #[tokio::test]
    async fn an_invalid_proxy_is_rejected_without_changing_anything() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let manager = state.plugin_manager.clone();
        let app = build_api_router(state);

        let good = r#"{"minIntervalMs":700,"proxy":{"urls":["http://good.example:1"]}}"#;
        assert_eq!(
            send(&app, put_json_with_cookie("/admin/settings", &token, good))
                .await
                .0,
            StatusCode::NO_CONTENT
        );

        for bad in ["not a url", "ftp://proxy.example:21"] {
            // 間隔も一緒に送っても、プロキシが不正なら間隔も含めて何も変わらない。
            let body = format!(r#"{{"minIntervalMs":1,"proxy":{{"urls":["{bad}"]}}}}"#);
            let (status, message) = send(&app, put_json_with_cookie("/admin/settings", &token, &body)).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{bad}");
            assert!(
                message.as_str().unwrap_or_default().contains("プロキシのURLが不正です"),
                "{message}"
            );
        }
        let after = settings(&app, &token).await;
        assert_eq!(after["minIntervalMs"], 700);
        assert_eq!(after["proxy"]["urls"][0], "http://good.example:1");
        assert_eq!(manager.proxy().as_deref(), Some("http://good.example:1"));
    }

    #[tokio::test]
    async fn updates_are_partial_and_the_password_is_kept_unless_told_otherwise() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let app = build_api_router(state);
        let put = |body: &str| put_json_with_cookie("/admin/settings", &token, body);

        let body = r#"{"proxy":{"urls":["http://p.example:1"],"username":"u","password":"pw"}}"#;
        assert_eq!(send(&app, put(body)).await.0, StatusCode::NO_CONTENT);

        // 間隔だけの更新は、プロキシに触れない(従来の画面の使い方)。
        assert_eq!(
            send(&app, put(r#"{"minIntervalMs":2000}"#)).await.0,
            StatusCode::NO_CONTENT
        );
        let s = settings(&app, &token).await;
        assert_eq!(
            (s["minIntervalMs"].clone(), s["proxy"]["urls"][0].clone()),
            (2000.into(), "http://p.example:1".into())
        );
        assert_eq!(s["proxy"]["hasPassword"], true);

        // URLだけ変えてパスワードを送らなければ、パスワードは維持される。
        assert_eq!(
            send(&app, put(r#"{"proxy":{"urls":["http://q.example:2"],"username":"u"}}"#))
                .await
                .0,
            StatusCode::NO_CONTENT
        );
        assert_eq!(settings(&app, &token).await["proxy"]["hasPassword"], true);

        // 空文字なら削除される。
        assert_eq!(
            send(
                &app,
                put(r#"{"proxy":{"urls":["http://q.example:2"],"username":"u","password":""}}"#)
            )
            .await
            .0,
            StatusCode::NO_CONTENT
        );
        let s = settings(&app, &token).await;
        assert_eq!(
            (s["proxy"]["hasPassword"].clone(), s["proxy"]["username"].clone()),
            (false.into(), "u".into())
        );
    }

    #[tokio::test]
    async fn webshare_needs_an_api_key_and_can_be_turned_off_with_its_proxies() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let db = state.db.clone();
        let manager = state.plugin_manager.clone();
        let app = build_api_router(state);
        let put = |body: &str| put_json_with_cookie("/admin/settings", &token, body);

        // APIキーが無ければ取得しようがないので400、何も変わらない。
        let (status, message) = send(&app, put(r#"{"webshare":{"enabled":true}}"#)).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(message.as_str().unwrap_or_default().contains("APIキー"), "{message}");

        // 取得済みの一覧があれば(前回の起動時の取得など)、手動のプロキシと合わせて表示・反映される。
        crate::app_settings::set_webshare(
            &db,
            &crate::app_settings::WebshareSettings {
                api_key: Some("secret-key".into()),
                proxies: vec!["http://u:p@1.2.3.4:8080".into(), "http://u:p@5.6.7.8:8080".into()],
                fetched_at: Some("2026-10-11T00:00:00Z".into()),
            },
        )
        .await
        .unwrap();
        let body = r#"{"proxy":{"urls":["http://manual.example:1"],"perProxyConcurrency":true}}"#;
        assert_eq!(send(&app, put(body)).await.0, StatusCode::NO_CONTENT);
        let s = settings(&app, &token).await;
        assert_eq!(s["webshare"]["hasApiKey"], true);
        assert_eq!(s["webshare"]["proxyCount"], 2);
        assert_eq!(s["proxy"]["perProxyConcurrency"], true);
        assert_eq!(
            s["effectiveProxies"],
            serde_json::json!(["http://manual.example:1", "http://1.2.3.4:8080", "http://5.6.7.8:8080"])
        );
        assert!(!s.to_string().contains("secret-key"), "APIキーは返さない");

        // 使わないようにすると、APIキーと一覧が消え、手動のプロキシだけになる。
        assert_eq!(
            send(&app, put(r#"{"webshare":{"enabled":false}}"#)).await.0,
            StatusCode::NO_CONTENT
        );
        let s = settings(&app, &token).await;
        assert_eq!(s["webshare"]["hasApiKey"], false);
        assert_eq!(s["webshare"]["proxyCount"], 0);
        assert_eq!(manager.proxies(), vec!["http://manual.example:1"]);
    }

    // ---- 機能ごとの権限(user_permissions) ----

    #[tokio::test]
    async fn a_freshly_created_non_admin_user_has_general_permissions_but_not_admin_ones_by_default() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "erin", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);

        // 一般3種はデフォルトで許可される。
        assert_eq!(
            request(app.clone(), get_with_cookie("/tasks", &token)).await,
            StatusCode::OK
        );
        assert_eq!(
            request(app.clone(), get_with_cookie("/library/favorites", &token)).await,
            StatusCode::OK
        );
        assert_eq!(
            request(app.clone(), get_with_cookie("/account/api-tokens", &token)).await,
            StatusCode::OK
        );

        // admin系4種はデフォルトで拒否される。
        for uri in [
            "/admin/users",
            "/admin/logs",
            "/admin/settings",
            "/admin/library/rescan/progress?dir=output",
        ] {
            assert_eq!(
                request(app.clone(), get_with_cookie(uri, &token)).await,
                StatusCode::FORBIDDEN,
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn revoking_a_permission_takes_effect_immediately_without_relogin() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "frank", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state.clone());

        assert_eq!(
            request(app.clone(), get_with_cookie("/tasks", &token)).await,
            StatusCode::OK
        );

        crate::permissions::replace_for_user(&state.db, &user.id, &[])
            .await
            .unwrap();

        // 同じセッショントークンのまま、再ログイン無しで即座に403になる
        // (権限は毎リクエストDBから引き直す設計のため)。
        assert_eq!(
            request(app, get_with_cookie("/tasks", &token)).await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn an_admin_passes_every_permission_check_even_with_no_user_permissions_rows() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "grace", "password123", true)
            .await
            .unwrap();
        // is_admin=trueでも`user_permissions`には行が無い(既定付与は一般3種
        // のみ)ことを前提に、それでも全ルート通過することを確認する。
        crate::permissions::replace_for_user(&state.db, &user.id, &[])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);

        for uri in ["/tasks", "/admin/users", "/admin/logs", "/admin/settings"] {
            assert_eq!(
                request(app.clone(), get_with_cookie(uri, &token)).await,
                StatusCode::OK,
                "{uri}"
            );
        }
    }

    #[tokio::test]
    async fn admin_users_permission_alone_cannot_promote_or_demote_admin_status() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "henry", "password123", false)
            .await
            .unwrap();
        crate::permissions::replace_for_user(&state.db, &user.id, &[crate::permissions::Permission::AdminUsers])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let target = crate::users::create(&state.db, "target", "password123", false)
            .await
            .unwrap();
        let app = build_api_router(state);

        // ユーザー管理系のAPI自体は通る。
        assert_eq!(
            request(app.clone(), get_with_cookie("/admin/users", &token)).await,
            StatusCode::OK
        );

        // しかし他ユーザーへのis_admin付与は常にフル管理者限定。
        assert_eq!(
            request(
                app.clone(),
                put_json_with_cookie(
                    &format!("/admin/users/{}/admin", target.id),
                    &token,
                    r#"{"isAdmin":true}"#
                ),
            )
            .await,
            StatusCode::FORBIDDEN
        );

        // 新規 permissions エンドポイントも常にフル管理者限定。
        assert_eq!(
            request(
                app.clone(),
                put_json_with_cookie(
                    &format!("/admin/users/{}/permissions", target.id),
                    &token,
                    r#"{"permissions":["tasks"]}"#,
                ),
            )
            .await,
            StatusCode::FORBIDDEN
        );

        // isAdmin:trueでのユーザー作成・招待URL発行も同様に拒否される。
        assert_eq!(
            request(
                app.clone(),
                post_json_with_cookie(
                    "/admin/users",
                    &token,
                    r#"{"username":"newadmin","password":"password123","isAdmin":true}"#,
                ),
            )
            .await,
            StatusCode::FORBIDDEN
        );
        assert_eq!(
            request(
                app,
                post_json_with_cookie("/admin/invites", &token, r#"{"isAdmin":true}"#),
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn non_admin_user_gets_403_on_excluded_urls_without_the_tasks_permission() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "ivy", "password123", false)
            .await
            .unwrap();
        crate::permissions::replace_for_user(&state.db, &user.id, &[])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(app, get_with_cookie("/excluded-urls", &token)).await,
            StatusCode::FORBIDDEN
        );
    }

    // ---- 代理ログイン(なりすまし) ----

    fn post_with_cookies(uri: &str, cookies: &[(&str, &str)]) -> Request<Body> {
        let header = cookies
            .iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        Request::builder()
            .method("POST")
            .uri(uri)
            .header("cookie", header)
            .body(Body::empty())
            .unwrap()
    }

    fn get_with_cookies(uri: &str, cookies: &[(&str, &str)]) -> Request<Body> {
        let header = cookies
            .iter()
            .map(|(n, v)| format!("{n}={v}"))
            .collect::<Vec<_>>()
            .join("; ");
        Request::builder()
            .uri(uri)
            .header("cookie", header)
            .body(Body::empty())
            .unwrap()
    }

    /// リクエストを送り、ステータス・JSON本文・レスポンスの`Set-Cookie`一覧
    /// (name, value)を返す。なりすまし関連は`Set-Cookie`を次のリクエストへ
    /// 引き継ぐ必要があるため、`send`(本文のみ)とは別に用意する。
    async fn send_with_cookies(
        app: &Router,
        req: Request<Body>,
    ) -> (StatusCode, serde_json::Value, Vec<(String, String)>) {
        let resp = app.clone().oneshot(req).await.unwrap();
        let status = resp.status();
        let cookies = resp
            .headers()
            .get_all(axum::http::header::SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .filter_map(|s| {
                let name_value = s.split(';').next().unwrap_or(s);
                let (name, value) = name_value.split_once('=')?;
                Some((name.to_string(), value.to_string()))
            })
            .collect();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let value = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| serde_json::Value::String(String::from_utf8_lossy(&bytes).to_string()));
        (status, value, cookies)
    }

    fn cookie_value<'a>(cookies: &'a [(String, String)], name: &str) -> &'a str {
        cookies
            .iter()
            .find(|(n, _)| n == name)
            .map(|(_, v)| v.as_str())
            .unwrap_or_else(|| panic!("{name} cookie not found in response"))
    }

    #[tokio::test]
    async fn impersonate_route_requires_full_admin() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "henry", "password123", false)
            .await
            .unwrap();
        crate::permissions::replace_for_user(&state.db, &user.id, &[crate::permissions::Permission::AdminUsers])
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let target = crate::users::create(&state.db, "target", "password123", false)
            .await
            .unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(
                app,
                post_json_with_cookie(&format!("/admin/users/{}/impersonate", target.id), &token, ""),
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn non_admin_user_cannot_call_impersonate_route() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "ivy2", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let target = crate::users::create(&state.db, "target2", "password123", false)
            .await
            .unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(
                app,
                post_json_with_cookie(&format!("/admin/users/{}/impersonate", target.id), &token, ""),
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn admin_cannot_impersonate_another_admin() {
        let state = test_state().await;
        let token = admin_token(&state).await;
        let other_admin = crate::users::create(&state.db, "otheradmin", "password123", true)
            .await
            .unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(
                app,
                post_json_with_cookie(&format!("/admin/users/{}/impersonate", other_admin.id), &token, ""),
            )
            .await,
            StatusCode::FORBIDDEN
        );
    }

    #[tokio::test]
    async fn admin_cannot_impersonate_self() {
        let state = test_state().await;
        let admin = crate::users::create(&state.db, "selfadmin", "password123", true)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &admin.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(
                app,
                post_json_with_cookie(&format!("/admin/users/{}/impersonate", admin.id), &token, ""),
            )
            .await,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn impersonating_switches_the_session_to_the_target_user_and_can_be_stopped() {
        let state = test_state().await;
        let admin_tok = admin_token(&state).await;
        let target = crate::users::create(&state.db, "victim", "password123", false)
            .await
            .unwrap();
        let app = build_api_router(state.clone());

        // 開始: 新しい`csid`(対象ユーザー)と`impersonator_csid`(元の管理者)が発行される。
        let (status, body, cookies) = send_with_cookies(
            &app,
            post_json_with_cookie(&format!("/admin/users/{}/impersonate", target.id), &admin_tok, ""),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(body["isAdmin"], false);
        assert_eq!(body["impersonatedBy"]["username"], "admin");
        let impersonated_csid = cookie_value(&cookies, crate::auth::SESSION_COOKIE).to_string();
        let impersonator_csid = cookie_value(&cookies, crate::auth::IMPERSONATOR_COOKIE).to_string();
        assert_ne!(
            impersonated_csid, admin_tok,
            "対象ユーザー用の新しいセッションに切り替わっているはず"
        );

        // なりすまし中のセッションは対象ユーザーの権限になり、管理者専用ルートは403。
        assert_eq!(
            request(app.clone(), get_with_cookie("/admin/users", &impersonated_csid)).await,
            StatusCode::FORBIDDEN
        );

        // なりすまし中セッションからは(AdminUserを満たさないため)別ユーザーへの
        // なりすましも開始できない(多重なりすましのネストが起こり得ないことの確認)。
        let another = crate::users::create(&state.db, "another", "password123", false)
            .await
            .unwrap();
        assert_eq!(
            request(
                app.clone(),
                post_json_with_cookie(
                    &format!("/admin/users/{}/impersonate", another.id),
                    &impersonated_csid,
                    ""
                ),
            )
            .await,
            StatusCode::FORBIDDEN
        );

        // `/auth/me`はなりすまし対象の情報+`impersonatedBy`を返す
        // (`impersonator_csid`も一緒に送る必要がある)。
        let (status, me_body, _) = send_with_cookies(
            &app,
            get_with_cookies(
                "/auth/me",
                &[
                    (crate::auth::SESSION_COOKIE, &impersonated_csid),
                    (crate::auth::IMPERSONATOR_COOKIE, &impersonator_csid),
                ],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(me_body["username"], "victim");
        assert_eq!(me_body["impersonatedBy"]["username"], "admin");

        // 終了: `csid`が元の管理者トークンに戻り、なりすましセッションは無効化される。
        let (status, stop_body, stop_cookies) = send_with_cookies(
            &app,
            post_with_cookies(
                "/auth/stop-impersonate",
                &[
                    (crate::auth::SESSION_COOKIE, &impersonated_csid),
                    (crate::auth::IMPERSONATOR_COOKIE, &impersonator_csid),
                ],
            ),
        )
        .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(stop_body["username"], "admin");
        assert_eq!(stop_body["impersonatedBy"], serde_json::Value::Null);
        assert_eq!(cookie_value(&stop_cookies, crate::auth::SESSION_COOKIE), admin_tok);

        // 元の管理者トークンで管理者ルートに戻れる。
        assert_eq!(
            request(app.clone(), get_with_cookie("/admin/users", &admin_tok)).await,
            StatusCode::OK
        );
        // なりすましセッションだったトークンは無効化済み。
        assert_eq!(
            request(app, get_with_cookie("/auth/me", &impersonated_csid)).await,
            StatusCode::UNAUTHORIZED
        );
    }

    #[tokio::test]
    async fn stop_impersonate_without_impersonator_cookie_is_400() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "jack", "password123", false)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let app = build_api_router(state);
        assert_eq!(
            request(app, post_json_with_cookie("/auth/stop-impersonate", &token, "")).await,
            StatusCode::BAD_REQUEST
        );
    }

    #[tokio::test]
    async fn impersonate_without_a_session_cookie_is_rejected() {
        let state = test_state().await;
        let admin = crate::users::create(&state.db, "beareradmin", "password123", true)
            .await
            .unwrap();
        let (_row, secret) = crate::api_tokens::create(&state.db, &admin.id, "test token")
            .await
            .unwrap();
        let target = crate::users::create(&state.db, "target3", "password123", false)
            .await
            .unwrap();
        let app = build_api_router(state);
        let req = Request::builder()
            .method("POST")
            .uri(format!("/admin/users/{}/impersonate", target.id))
            .header("authorization", format!("Bearer {secret}"))
            .body(Body::empty())
            .unwrap();
        assert_eq!(request(app, req).await, StatusCode::BAD_REQUEST);
    }
    // ---- タスクの進捗のWebSocket ----

    /// 実サーバーを立ててWebSocketでつなぐ(`oneshot`ではアップグレードできないため)。
    async fn connect_task_events(
        app: Router,
        token: &str,
    ) -> tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>> {
        use tokio_tungstenite::tungstenite::client::IntoClientRequest;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        let mut req = format!("ws://{addr}/tasks/events").into_client_request().unwrap();
        req.headers_mut().insert(
            "cookie",
            format!("{}={token}", crate::auth::SESSION_COOKIE).parse().unwrap(),
        );
        tokio_tungstenite::connect_async(req).await.unwrap().0
    }

    async fn next_json(
        ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>,
    ) -> serde_json::Value {
        use futures_util::StreamExt;
        use tokio_tungstenite::tungstenite::Message;
        loop {
            let msg = tokio::time::timeout(std::time::Duration::from_secs(5), ws.next())
                .await
                .expect("メッセージが届きませんでした")
                .unwrap()
                .unwrap();
            if let Message::Text(text) = msg {
                return serde_json::from_str(&text).unwrap();
            }
        }
    }

    #[tokio::test]
    async fn task_events_sends_progress_of_watched_tasks_and_finished_when_they_end() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        let state = test_state().await;
        let token = admin_token(&state).await;
        let runtime = state.task_runtime.clone();
        let app = build_api_router(state);
        let (_, task) = send(
            &app,
            post_json_with_cookie(
                "/tasks",
                &token,
                r#"{"name":"t","url":"http://1.1.1.1/t","outputDir":"output"}"#,
            ),
        )
        .await;
        let id = task["id"].as_str().unwrap().to_string();
        runtime.start_progress(&id);

        let mut ws = connect_task_events(app, &token).await;
        // 他人のタスク・存在しないIDは、実行中かどうかを区別させず`finished`にする。
        let watch = serde_json::json!({"type": "watch", "ids": [id, "someone-else"]});
        ws.send(Message::Text(watch.to_string().into())).await.unwrap();

        // 登録した時点の状態は、1つの`updates`メッセージにまとめて届く。
        let msg = next_json(&mut ws).await;
        assert_eq!(msg["type"], "updates");
        assert_eq!(msg["finished"], serde_json::json!(["someone-else"]));
        assert_eq!(msg["progress"].as_array().unwrap().len(), 1);
        assert_eq!(msg["progress"][0]["id"], id.as_str());
        assert_eq!(msg["progress"][0]["progress"]["queued"], true);

        // 進捗が変われば送られ、終われば`finished`に入る。
        runtime.update_progress(&id, |p| {
            p.queued = false;
            p.item_total = Some(3);
        });
        let msg = next_json(&mut ws).await;
        assert_eq!(msg["type"], "updates");
        assert_eq!(msg["progress"][0]["progress"]["itemTotal"], 3);
        assert_eq!(msg["finished"], serde_json::json!([]));

        runtime.clear_progress(&id);
        let msg = next_json(&mut ws).await;
        assert_eq!(msg["type"], "updates");
        assert_eq!(msg["progress"], serde_json::json!([]));
        assert_eq!(msg["finished"], serde_json::json!([id]));
    }

    /// 複数のタスクの進捗が同じ間隔の中で変わったら、タスクごとではなく1つの
    /// メッセージにまとめて送る(ブラウザが受信のたびに画面を描き直さないため)。
    #[tokio::test]
    async fn task_events_batches_progress_of_several_tasks_into_one_message() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        let state = test_state().await;
        let token = admin_token(&state).await;
        let runtime = state.task_runtime.clone();
        let app = build_api_router(state);
        let mut ids = Vec::new();
        for name in ["a", "b", "c"] {
            let body = format!(r#"{{"name":"{name}","url":"http://1.1.1.1/{name}","outputDir":"output"}}"#);
            let (_, task) = send(&app, post_json_with_cookie("/tasks", &token, &body)).await;
            let id = task["id"].as_str().unwrap().to_string();
            runtime.start_progress(&id);
            ids.push(id);
        }

        let mut ws = connect_task_events(app, &token).await;
        let watch = serde_json::json!({"type": "watch", "ids": ids});
        ws.send(Message::Text(watch.to_string().into())).await.unwrap();
        let msg = next_json(&mut ws).await;
        assert_eq!(msg["progress"].as_array().unwrap().len(), 3);

        for id in &ids {
            runtime.update_progress(id, |p| p.item_total = Some(5));
        }
        let msg = next_json(&mut ws).await;
        assert_eq!(msg["type"], "updates");
        let mut updated: Vec<&str> = msg["progress"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect();
        updated.sort();
        let mut expected: Vec<&str> = ids.iter().map(String::as_str).collect();
        expected.sort();
        assert_eq!(updated, expected, "3件の変化が1つのメッセージに入る");
    }

    #[tokio::test]
    async fn task_events_sends_the_dashboard_while_subscribed() {
        use futures_util::SinkExt;
        use tokio_tungstenite::tungstenite::Message;

        let state = test_state().await;
        let token = admin_token(&state).await;
        let mut ws = connect_task_events(build_api_router(state), &token).await;
        let sub = serde_json::json!({"type": "dashboard", "enabled": true});
        ws.send(Message::Text(sub.to_string().into())).await.unwrap();

        let msg = next_json(&mut ws).await;
        assert_eq!(msg["type"], "dashboard");
        assert!(msg["dashboard"]["workerCount"].is_number());
    }

    #[tokio::test]
    async fn task_events_requires_authentication() {
        let state = test_state().await;
        let app = build_api_router(state);
        let req = Request::builder()
            .uri("/tasks/events")
            .header("connection", "upgrade")
            .header("upgrade", "websocket")
            .header("sec-websocket-version", "13")
            .header("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ==")
            .body(Body::empty())
            .unwrap();
        assert_eq!(request(app, req).await, StatusCode::UNAUTHORIZED);
    }

    #[tokio::test]
    async fn downloading_works_external_links_needs_debrid_and_paths_inside_the_library() {
        let state = test_state().await;
        let user = crate::users::create(&state.db, "admin", "password123", true)
            .await
            .unwrap();
        let token = crate::session::create(&state.db, &user.id).await.unwrap();
        let body = r#"{"paths":["/etc"]}"#;

        // デブリッドサービスが未設定なら、作品を読む前に断る。
        let app = build_api_router(state.clone());
        assert_eq!(
            request(
                app,
                post_json_with_cookie("/external-links/download-works", &token, body)
            )
            .await,
            StatusCode::BAD_REQUEST
        );

        crate::app_settings::set_debrid(
            &state.db,
            &crate::app_settings::DebridSettings {
                service: Some(fetchtrove::debrid::DebridService::RealDebrid),
                api_key: Some("token".into()),
            },
        )
        .await
        .unwrap();
        // ライブラリの外のパスは読まない。
        let app = build_api_router(state.clone());
        assert_eq!(
            request(
                app,
                post_json_with_cookie("/external-links/download-works", &token, body)
            )
            .await,
            StatusCode::FORBIDDEN
        );
        // 空なら何もせず受け付ける。
        let app = build_api_router(state);
        assert_eq!(
            request(
                app,
                post_json_with_cookie("/external-links/download-works", &token, r#"{"paths":[]}"#)
            )
            .await,
            StatusCode::ACCEPTED
        );
    }
}
