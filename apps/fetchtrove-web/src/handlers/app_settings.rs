//! サーバー全体の設定(ダウンロードのリクエスト間隔・プロキシ・デブリッドサービス)の取得/変更。
//! 対象サイトへの負荷や、すべての外部通信の経路を左右する運用設定なので
//! [`crate::auth::AdminSettingsAccess`]でガードする(`admin_settings`権限が
//! 無ければ403。`is_admin=true`のユーザーは常に許可)。

use std::sync::atomic::Ordering;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use fetchtrove::debrid::DebridService;
use fetchtrove::http::{HttpOptions, MAX_MAX_REQUESTS, parse_proxy_list, redact_proxy};
use fetchtrove::plugin_manager::MAX_LISTING_PREFETCH;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::app_settings::{self, DebridSettings, ProxySettings, WebshareSettings};
use crate::auth::AdminSettingsAccess;
use crate::state::AppState;
use crate::webshare_sync;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProxyDto {
    /// 画面から設定したプロキシのURL(`scheme://[user@]host:port`。パスワードは含まない)。
    /// 複数あればリクエストごとに使い分ける。未設定なら空。
    pub urls: Vec<String>,
    /// 共通のユーザー名(URLにユーザー名が無いプロキシに使う)。
    pub username: Option<String>,
    /// パスワードが保存されているか。パスワード自体は返さない。
    pub has_password: bool,
    /// プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式)。
    pub no_proxy: Option<String>,
    /// 同時実行数の上限をプロキシごとに数えるか(`false`ならホスト全体の合計)。
    pub per_proxy_concurrency: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WebshareDto {
    /// APIキーが保存されているか(=WebShareを使っているか)。APIキー自体は返さない。
    pub has_api_key: bool,
    /// 最後に取得したプロキシの数。
    pub proxy_count: usize,
    /// 最後に取得した日時(RFC 3339)。
    pub fetched_at: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppSettingsDto {
    /// 同一ドメインへのダウンロードリクエストの最小間隔(ミリ秒)。
    /// `0`はスロットル無効化を意味する。プロキシが複数あれば、プロキシごとの間隔。
    pub min_interval_ms: u64,
    /// 一覧のページを先読みする数の上限(`1`なら先読みしない)。実際の先読み数は、
    /// これとそのサイトに使えるプロキシの数の小さい方。
    pub listing_prefetch: usize,
    /// `listingPrefetch`に設定できる最大値。
    pub max_listing_prefetch: usize,
    /// 全サイト合計の同時リクエスト数の上限。プロキシを増やしても、受信した本文を
    /// 書き出すディスクや回線が追いつく範囲に抑えるためのもの。
    pub max_requests: usize,
    /// `maxRequests`に設定できる最大値。
    pub max_max_requests: usize,
    /// 画面から設定したプロキシ。
    pub proxy: ProxyDto,
    /// WebShareから取得するプロキシ。
    pub webshare: WebshareDto,
    /// 実際に使われているプロキシ(`scheme://host:port`。認証情報は伏せてある)。
    /// 画面の設定とWebShare、無ければ環境変数`FETCHTROVE_PROXY`。どれも無ければ空
    /// (標準の`HTTP_PROXY`等が効いている場合も空)。
    pub effective_proxies: Vec<String>,
    /// 環境変数`FETCHTROVE_PROXY`で指定されているプロキシ(認証情報は伏せてある)。
    /// 画面の設定・WebShareがあればそちらが優先される。
    pub env_proxies: Vec<String>,
    /// 外部リンク(Mega等)のダウンロードに使うデブリッドサービス。
    pub debrid: DebridDto,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DebridDto {
    /// `alldebrid`/`realdebrid`。未設定なら`null`。
    pub service: Option<String>,
    /// APIキーが保存されているか。APIキー自体は返さない。
    pub has_api_key: bool,
}

#[utoipa::path(
    get,
    path = "/api/admin/settings",
    tag = "admin-settings",
    responses((status = 200, description = "現在のサーバー設定", body = AppSettingsDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_settings(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
) -> Result<Json<AppSettingsDto>, StatusCode> {
    let proxy = app_settings::get_proxy(&state.db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let webshare = app_settings::get_webshare(&state.db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let debrid = app_settings::get_debrid(&state.db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(AppSettingsDto {
        min_interval_ms: state.min_interval_ms.load(Ordering::Relaxed),
        listing_prefetch: state.plugin_manager.listing_prefetch(),
        max_listing_prefetch: MAX_LISTING_PREFETCH,
        max_requests: state.plugin_manager.fetcher().max_requests(),
        max_max_requests: MAX_MAX_REQUESTS,
        proxy: ProxyDto {
            urls: proxy.urls,
            username: proxy.username,
            has_password: proxy.password.is_some(),
            no_proxy: proxy.no_proxy,
            per_proxy_concurrency: proxy.per_proxy_concurrency,
        },
        webshare: WebshareDto {
            has_api_key: webshare.api_key.is_some(),
            proxy_count: webshare.proxies.len(),
            fetched_at: webshare.fetched_at,
        },
        effective_proxies: state.plugin_manager.proxies(),
        env_proxies: HttpOptions::from_env()
            .proxies
            .iter()
            .map(|url| redact_proxy(url))
            .collect(),
        debrid: DebridDto {
            service: debrid.service.map(|s| s.as_str().to_string()),
            has_api_key: debrid.api_key.is_some(),
        },
    }))
}

/// プロキシ設定の変更。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateProxyRequest {
    /// プロキシ(`http://`/`https://`/`socks5://`/`socks5h://`)。空ならプロキシを使わない
    /// (画面の設定を解除する。ユーザー名・パスワードも消える)。各要素は改行・カンマ区切りで
    /// 複数書いてもよく、`host:port`(`http://`とみなす)やWebShareのダウンロード形式
    /// `host:port:user:pass`も使える。`http://user:pass@host:port`の形で認証情報を含めても
    /// よい(パスワードは共通のパスワードとして分離して保存される)。
    #[serde(default)]
    pub urls: Vec<String>,
    /// 共通のユーザー名(URLにユーザー名が無いプロキシに使う)。
    pub username: Option<String>,
    /// 未指定(`null`)なら保存済みのパスワードを維持する。空文字なら削除、それ以外なら設定する。
    pub password: Option<String>,
    /// プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式。例: `localhost,.internal.example`)。
    pub no_proxy: Option<String>,
    /// 同時実行数の上限をプロキシごとに数える。未指定なら今の設定を維持する。
    pub per_proxy_concurrency: Option<bool>,
}

/// WebShareの設定の変更。保存すると、その場でプロキシの一覧を取得する(取得できなければ
/// 400で、何も変更しない)。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateWebshareRequest {
    /// `false`ならWebShareを使わない(APIキーと取得済みの一覧も消える)。`true`なら、
    /// (`apiKey`か保存済みのAPIキーで)一覧を取得し直す。
    pub enabled: bool,
    /// 未指定(`null`)・空文字なら保存済みのAPIキーを使う。
    pub api_key: Option<String>,
}

/// 各項目は任意で、指定した項目だけを変更する(部分更新)。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAppSettingsRequest {
    pub min_interval_ms: Option<u64>,
    /// 一覧のページを先読みする数の上限(`1`〜`maxListingPrefetch`)。
    pub listing_prefetch: Option<usize>,
    /// 全サイト合計の同時リクエスト数の上限(`1`〜`maxMaxRequests`)。
    pub max_requests: Option<usize>,
    pub proxy: Option<UpdateProxyRequest>,
    pub webshare: Option<UpdateWebshareRequest>,
    pub debrid: Option<UpdateDebridRequest>,
}

/// デブリッドサービスの設定の変更。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDebridRequest {
    /// `alldebrid`/`realdebrid`。空・`null`なら使わない(APIキーも消える)。
    pub service: Option<String>,
    /// 未指定(`null`)・空文字なら保存済みのAPIキーを維持する。
    pub api_key: Option<String>,
}

/// リクエストと保存済みの設定から、新しいデブリッドサービスの設定を作る。
fn build_debrid(current: &DebridSettings, req: UpdateDebridRequest) -> Result<DebridSettings, (StatusCode, String)> {
    let Some(service) = non_empty(req.service) else {
        return Ok(DebridSettings::default());
    };
    let service = DebridService::parse(&service)
        .ok_or_else(|| bad_request(format!("未対応のデブリッドサービスです: {service}")))?;
    Ok(DebridSettings {
        service: Some(service),
        api_key: non_empty(req.api_key).or_else(|| current.api_key.clone()),
    })
}

fn bad_request(message: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::BAD_REQUEST, message.to_string())
}

fn internal(_: impl std::fmt::Display) -> (StatusCode, String) {
    (
        StatusCode::INTERNAL_SERVER_ERROR,
        "設定の保存に失敗しました".to_string(),
    )
}

/// 空・空白のみは未指定として扱う。
fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// リクエストと保存済みの設定から、新しいプロキシ設定を作る。URLは検証し、URLに含まれる
/// 認証情報を分離する(URLそのものを`GET`で返すため、パスワードは残さない)。パスワードは
/// すべてのプロキシで共通にする(WebShareのプロキシリストは全部同じパスワード)。ユーザー名は、
/// 全部のURLで同じなら共通のユーザー名にし、プロキシごとに違えば(WebShareのバックボーン
/// 接続)URLに残す。
fn build_proxy(current: &ProxySettings, req: UpdateProxyRequest) -> Result<ProxySettings, (StatusCode, String)> {
    let per_proxy_concurrency = req.per_proxy_concurrency.unwrap_or(current.per_proxy_concurrency);
    let entries = parse_proxy_list(&req.urls.join("\n"));
    if entries.is_empty() {
        // プロキシを使わない。認証情報も消す。
        return Ok(ProxySettings {
            no_proxy: non_empty(req.no_proxy),
            per_proxy_concurrency,
            ..ProxySettings::default()
        });
    }

    let decode = |s: &str| {
        urlencoding::decode(s)
            .map(|c| c.into_owned())
            .unwrap_or_else(|_| s.to_string())
    };
    let mut parsed = Vec::with_capacity(entries.len());
    let mut url_password: Option<String> = None;
    for entry in &entries {
        let mut url = url::Url::parse(entry)
            .map_err(|e| bad_request(format!("プロキシのURLが不正です({}): {e}", redact_proxy(entry))))?;
        if let Some(password) = url.password().map(decode).filter(|p| !p.is_empty()) {
            if url_password.as_ref().is_some_and(|p| *p != password) {
                return Err(bad_request(
                    "パスワードが異なるプロキシは一緒に設定できません(パスワードはすべてのプロキシで共通です)",
                ));
            }
            url_password = Some(password);
        }
        let username = Some(decode(url.username())).filter(|u| !u.is_empty());
        let _ = url.set_username("");
        let _ = url.set_password(None);
        parsed.push((url, username));
    }

    let first = parsed[0].1.clone();
    let shared_in_urls = parsed.iter().all(|(_, u)| *u == first).then_some(first).flatten();
    let username = non_empty(req.username).or(shared_in_urls);
    // ユーザー名がどこにも無ければ、パスワードだけあっても使えないので持たない。
    let has_username = username.is_some() || parsed.iter().any(|(_, own)| own.is_some());
    let urls = parsed
        .into_iter()
        .map(|(mut url, own)| {
            // 共通のユーザー名と違うものだけ、URLに残す。
            if let Some(own) = own.filter(|own| Some(own) != username.as_ref()) {
                let _ = url.set_username(&own);
            }
            url.to_string().trim_end_matches('/').to_string()
        })
        .collect();
    let password = match req.password {
        Some(password) if password.is_empty() => None, // 削除
        Some(password) => Some(password),
        None => url_password.or_else(|| current.password.clone()), // 維持
    };
    Ok(ProxySettings {
        urls,
        password: password.filter(|_| has_username),
        username,
        no_proxy: non_empty(req.no_proxy),
        per_proxy_concurrency,
    })
}

#[utoipa::path(
    put,
    path = "/api/admin/settings",
    tag = "admin-settings",
    request_body = UpdateAppSettingsRequest,
    responses(
        (status = 204, description = "保存しました(次のリクエストから反映、再起動不要)"),
        (status = 400, description = "プロキシのURLが不正・WebShareから一覧を取得できないなど(何も変更しない)"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_settings(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<UpdateAppSettingsRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    // 先に全部検証して、どれかが不正なら何も変更しない。
    if let Some(limit) = req.listing_prefetch
        && !(1..=MAX_LISTING_PREFETCH).contains(&limit)
    {
        return Err(bad_request(format!(
            "一覧の先読み数の上限は1〜{MAX_LISTING_PREFETCH}で指定してください"
        )));
    }
    if let Some(limit) = req.max_requests
        && !(1..=MAX_MAX_REQUESTS).contains(&limit)
    {
        return Err(bad_request(format!(
            "全体の同時リクエスト数の上限は1〜{MAX_MAX_REQUESTS}で指定してください"
        )));
    }
    let new_proxy = match req.proxy {
        Some(proxy_req) => {
            let current = app_settings::get_proxy(&state.db).await.map_err(internal)?;
            Some(build_proxy(&current, proxy_req)?)
        }
        None => None,
    };
    let new_webshare = match req.webshare {
        Some(webshare_req) if webshare_req.enabled => {
            let current = app_settings::get_webshare(&state.db).await.map_err(internal)?;
            let api_key = non_empty(webshare_req.api_key)
                .or(current.api_key)
                .ok_or_else(|| bad_request("WebShareのAPIキーを入力してください"))?;
            let proxies = webshare_sync::fetch(api_key.clone()).await.map_err(bad_request)?;
            Some(WebshareSettings {
                api_key: Some(api_key),
                proxies,
                fetched_at: Some(webshare_sync::now()),
            })
        }
        Some(_) => Some(WebshareSettings::default()),
        None => None,
    };
    if new_proxy.is_some() || new_webshare.is_some() {
        let proxy = match &new_proxy {
            Some(proxy) => proxy.clone(),
            None => app_settings::get_proxy(&state.db).await.map_err(internal)?,
        };
        let webshare = match &new_webshare {
            Some(webshare) => webshare.clone(),
            None => app_settings::get_webshare(&state.db).await.map_err(internal)?,
        };
        let options = app_settings::effective_http_options(&proxy, &webshare).map_err(bad_request)?;
        // HTTPクライアントの生成・破棄はブロッキング用スレッドで行う(blockingクライアントは
        // 非同期コンテキストの中では扱えない)。
        tokio::task::spawn_blocking(move || options.validate())
            .await
            .map_err(internal)?
            .map_err(bad_request)?;
    }

    let new_debrid = match req.debrid {
        Some(debrid_req) => {
            let current = app_settings::get_debrid(&state.db).await.map_err(internal)?;
            Some(build_debrid(&current, debrid_req)?)
        }
        None => None,
    };

    if let Some(debrid) = new_debrid {
        app_settings::set_debrid(&state.db, &debrid).await.map_err(internal)?;
        crate::logging::log(&format!(
            "デブリッドサービスの設定を変更しました: {}",
            debrid.service.map(|s| s.label()).unwrap_or("なし")
        ));
    }
    if let Some(ms) = req.min_interval_ms {
        app_settings::set_min_interval_ms(&state.db, ms)
            .await
            .map_err(internal)?;
        // ワーカースレッドは`Command::RunTask`を処理する直前にこの値を読む(`worker.rs`)ため、
        // DB保存と同時にここも更新すればサーバー再起動無しに次回のダウンロードから反映される。
        state.min_interval_ms.store(ms, Ordering::Relaxed);
    }
    if let Some(limit) = req.listing_prefetch {
        app_settings::set_listing_prefetch(&state.db, limit)
            .await
            .map_err(internal)?;
        state.plugin_manager.set_listing_prefetch(limit);
        crate::logging::log(&format!("一覧の先読み数の上限を{limit}に変更しました"));
    }
    if let Some(limit) = req.max_requests {
        app_settings::set_max_requests(&state.db, limit)
            .await
            .map_err(internal)?;
        state.plugin_manager.fetcher().set_max_requests(limit);
        crate::logging::log(&format!("全体の同時リクエスト数の上限を{limit}に変更しました"));
    }
    let proxy_changed = new_proxy.is_some() || new_webshare.is_some();
    if let Some(proxy) = new_proxy {
        app_settings::set_proxy(&state.db, &proxy).await.map_err(internal)?;
    }
    if let Some(webshare) = new_webshare {
        app_settings::set_webshare(&state.db, &webshare)
            .await
            .map_err(internal)?;
    }
    if proxy_changed {
        // 共有の`Fetcher`を差し替える(全ワーカーに、次のリクエストから反映される)。
        // 検証済みなので失敗しないはずだが、失敗しても保存済みの値は次回起動で使われる。
        webshare_sync::apply(&state.db, &state.plugin_manager)
            .await
            .map_err(internal)?;
        let proxies = state.plugin_manager.proxies();
        crate::logging::log(&format!(
            "プロキシ設定を変更しました: {}",
            state.plugin_manager.proxy().unwrap_or_else(|| "なし".to_string())
        ));
        if proxies.len() > 1 {
            crate::logging::log(&format!("  {}件のプロキシを使い分けます", proxies.len()));
        }
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn req(url: Option<&str>, username: Option<&str>, password: Option<&str>) -> UpdateProxyRequest {
        UpdateProxyRequest {
            urls: url.map(str::to_string).into_iter().collect(),
            username: username.map(str::to_string),
            password: password.map(str::to_string),
            no_proxy: None,
            per_proxy_concurrency: None,
        }
    }

    fn saved() -> ProxySettings {
        ProxySettings {
            urls: vec!["http://old.example:1".into()],
            username: Some("olduser".into()),
            password: Some("oldpass".into()),
            no_proxy: None,
            per_proxy_concurrency: false,
        }
    }

    #[test]
    fn credentials_in_the_url_are_split_out_of_it() {
        let proxy = build_proxy(
            &ProxySettings::default(),
            req(Some("http://user:p%40ss@proxy.example:8080/"), None, None),
        )
        .unwrap();
        assert_eq!(
            proxy.urls,
            vec!["http://proxy.example:8080"],
            "URLには認証情報もスラッシュも残さない"
        );
        assert_eq!(proxy.username.as_deref(), Some("user"));
        assert_eq!(proxy.password.as_deref(), Some("p@ss"), "パーセントエンコードは戻す");
    }

    #[test]
    fn the_password_is_kept_replaced_or_cleared_by_its_value() {
        let with_password = |password: Option<&str>| {
            build_proxy(&saved(), req(Some("http://new.example:2"), Some("olduser"), password))
                .unwrap()
                .password
        };
        assert_eq!(with_password(None).as_deref(), Some("oldpass"), "未指定なら維持");
        assert_eq!(with_password(Some("")).as_deref(), None, "空文字なら削除");
        assert_eq!(with_password(Some("newpass")).as_deref(), Some("newpass"));
    }

    #[test]
    fn a_password_without_a_username_is_dropped_and_an_empty_url_disables_the_proxy() {
        let proxy = build_proxy(
            &ProxySettings::default(),
            req(Some("http://p.example:1"), None, Some("orphan")),
        )
        .unwrap();
        assert_eq!((proxy.username, proxy.password), (None, None));

        for empty in [None, Some(""), Some("   ")] {
            let disabled = build_proxy(&saved(), req(empty, Some("olduser"), Some("oldpass"))).unwrap();
            assert_eq!(disabled, ProxySettings::default(), "解除すると認証情報も消える");
        }
    }

    #[test]
    fn a_webshare_list_shares_one_password_and_keeps_differing_usernames_in_the_urls() {
        // ダウンロード形式(全部同じユーザー名・パスワード)。
        let list = "1.2.3.4:8080:user:pw\n5.6.7.8:8080:user:pw";
        let proxy = build_proxy(&ProxySettings::default(), req(Some(list), None, None)).unwrap();
        assert_eq!(proxy.urls, vec!["http://1.2.3.4:8080", "http://5.6.7.8:8080"]);
        assert_eq!(proxy.username.as_deref(), Some("user"));
        assert_eq!(proxy.password.as_deref(), Some("pw"));

        // バックボーン接続(ユーザー名がプロキシごとに違う)は、ユーザー名をURLに残す。
        let list = "http://user-1:pw@p.webshare.io:80, http://user-2:pw@p.webshare.io:80";
        let proxy = build_proxy(&ProxySettings::default(), req(Some(list), None, None)).unwrap();
        assert_eq!(
            proxy.urls,
            vec!["http://user-1@p.webshare.io", "http://user-2@p.webshare.io"],
            "httpの既定のポート(80)は省かれる"
        );
        assert_eq!((proxy.username, proxy.password.as_deref()), (None, Some("pw")));

        // パスワードが違うものは一緒に設定できない。
        let list = "1.2.3.4:8080:user:pw1\n5.6.7.8:8080:user:pw2";
        let (status, message) = build_proxy(&ProxySettings::default(), req(Some(list), None, None)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(message.contains("パスワードが異なる"), "{message}");
    }

    #[test]
    fn the_per_proxy_concurrency_is_kept_unless_given() {
        let current = ProxySettings {
            per_proxy_concurrency: true,
            ..saved()
        };
        assert!(
            build_proxy(&current, req(Some("http://p.example:1"), None, None))
                .unwrap()
                .per_proxy_concurrency
        );
        let mut off = req(None, None, None);
        off.per_proxy_concurrency = Some(false);
        assert!(!build_proxy(&current, off).unwrap().per_proxy_concurrency);
    }

    #[test]
    fn an_unparsable_url_is_a_bad_request() {
        let (status, message) = build_proxy(&saved(), req(Some("not a url"), None, None)).unwrap_err();
        assert_eq!(status, StatusCode::BAD_REQUEST);
        assert!(message.contains("プロキシのURLが不正です"), "{message}");
    }

    #[test]
    fn the_debrid_api_key_is_kept_when_omitted_and_cleared_with_the_service() {
        let saved = DebridSettings {
            service: Some(DebridService::AllDebrid),
            api_key: Some("old".into()),
        };
        let debrid = |service: Option<&str>, api_key: Option<&str>| {
            build_debrid(
                &saved,
                UpdateDebridRequest {
                    service: service.map(str::to_string),
                    api_key: api_key.map(str::to_string),
                },
            )
        };
        let kept = debrid(Some("realdebrid"), Some("")).unwrap();
        assert_eq!(kept.service, Some(DebridService::RealDebrid));
        assert_eq!(kept.api_key.as_deref(), Some("old"));
        assert_eq!(
            debrid(Some("alldebrid"), Some("new")).unwrap().api_key.as_deref(),
            Some("new")
        );
        assert_eq!(debrid(None, Some("ignored")).unwrap(), DebridSettings::default());
        assert_eq!(debrid(Some("premiumize"), None).unwrap_err().0, StatusCode::BAD_REQUEST);
    }
}
