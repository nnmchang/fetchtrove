//! SSO(OpenID Connect)のログイン・アカウントの連携・設定のAPI([`crate::sso`]参照)。

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::Redirect;
use axum_extra::extract::CookieJar;
use axum_extra::extract::cookie::{Cookie, SameSite};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::auth::{AdminUser, AuthUser, IMPERSONATOR_COOKIE, SESSION_COOKIE, clear_impersonator_cookie, issue_cookie};
use crate::sso::{self, SsoSettings};
use crate::state::AppState;
use crate::{session, users};

/// 認証を始めたブラウザだけが続きを行えるよう、`state`を覚えておくCookie。
const STATE_COOKIE: &str = "sso_state";
const STATE_COOKIE_PATH: &str = "/api/auth/sso";

type ApiError = (StatusCode, String);

fn internal(e: impl std::fmt::Display) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SsoInfoDto {
    pub enabled: bool,
    /// ログイン画面のボタンに出す名前。
    pub display_name: String,
}

/// ログイン画面にSSOのボタンを出すかどうか。
#[utoipa::path(
    get,
    path = "/api/auth/sso",
    tag = "auth",
    responses((status = 200, description = "SSOが使えるか(認証不要)", body = SsoInfoDto)),
)]
pub async fn info(State(state): State<AppState>) -> Result<Json<SsoInfoDto>, ApiError> {
    let s = sso::get_settings(&state.db).await.map_err(internal)?;
    Ok(Json(SsoInfoDto {
        enabled: s.enabled,
        display_name: s.display_name,
    }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct StartSsoRequest {
    /// ブラウザで開いているこのサーバーのオリジン(`location.origin`)。リバースプロキシの
    /// 後ろではサーバーから正しいURLが分からないため、画面から受け取る。
    pub origin: String,
    /// ログインの後に開くパス。
    #[serde(default)]
    pub return_to: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct StartSsoResponse {
    /// 認証画面のURL。
    pub url: String,
}

/// 同じサーバーの中のパスだけにする(外部のサイトへ転送させないため)。
fn local_path(path: &str) -> String {
    let base = url::Url::parse("http://local.invalid/").expect("固定のURL");
    match base.join(path) {
        // パスが`//`で始まると、ブラウザは別のホストとして開く。
        Ok(url) if url.origin() == base.origin() && !url.path().starts_with("//") => match url.query() {
            Some(query) => format!("{}?{query}", url.path()),
            None => url.path().to_string(),
        },
        _ => "/".to_string(),
    }
}

async fn begin(
    state: &AppState,
    jar: CookieJar,
    req: StartSsoRequest,
    link_user_id: Option<String>,
) -> Result<(CookieJar, Json<StartSsoResponse>), ApiError> {
    let settings = sso::get_settings(&state.db).await.map_err(internal)?;
    if !settings.enabled {
        return Err((StatusCode::NOT_FOUND, "SSOは使えません".to_string()));
    }
    let origin = url::Url::parse(&req.origin)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"))
        .ok_or((StatusCode::BAD_REQUEST, "originが不正です".to_string()))?;
    let return_to = local_path(req.return_to.as_deref().unwrap_or("/"));
    let (url, token) = sso::begin(&state.sso_pending, settings, &origin, link_user_id, return_to)
        .await
        .map_err(|e| {
            crate::logging::log(&format!("SSO: 認証サーバーに接続できませんでした: {e:#}"));
            (
                StatusCode::BAD_GATEWAY,
                "認証サーバーに接続できませんでした。しばらく待ってから試してください".to_string(),
            )
        })?;
    let cookie = Cookie::build((STATE_COOKIE, token))
        .path(STATE_COOKIE_PATH)
        .http_only(true)
        // 認証サーバーからの転送(別サイトからのGET)でも送られるよう、Strictにはしない。
        .same_site(SameSite::Lax)
        .max_age(time::Duration::seconds(sso::PENDING_TTL.as_secs() as i64))
        .build();
    Ok((jar.add(cookie), Json(StartSsoResponse { url })))
}

/// SSOでのログインを始める。
#[utoipa::path(
    post,
    path = "/api/auth/sso/start",
    tag = "auth",
    request_body = StartSsoRequest,
    responses(
        (status = 200, description = "開く認証画面のURL", body = StartSsoResponse),
        (status = 404, description = "SSOが無効です"),
        (status = 502, description = "認証サーバーに接続できません"),
    ),
)]
pub async fn start(
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<StartSsoRequest>,
) -> Result<(CookieJar, Json<StartSsoResponse>), ApiError> {
    begin(&state, jar, req, None).await
}

#[derive(Deserialize, IntoParams)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
}

/// 画面に出す失敗の理由。文言は画面側(`ssoErrors.ts`)が持つ。
#[derive(Clone, Copy)]
enum Failure {
    /// 認証画面で拒否・中止された。
    Denied,
    /// 期限切れ、または別のブラウザで始めた認証。
    Expired,
    /// 通信や検証の失敗。詳しくはログに書く。
    Failed,
    /// 連携しているアカウントが無い。
    NotLinked,
    /// 作ろうとしたユーザー名が既に使われている。
    UsernameTaken,
    /// どちらかが、既に別の相手と連携している。
    AlreadyLinked,
}

impl Failure {
    fn as_str(self) -> &'static str {
        match self {
            Failure::Denied => "denied",
            Failure::Expired => "expired",
            Failure::Failed => "failed",
            Failure::NotLinked => "not_linked",
            Failure::UsernameTaken => "username_taken",
            Failure::AlreadyLinked => "already_linked",
        }
    }
}

fn failed(e: impl std::fmt::Display) -> Failure {
    crate::logging::log(&format!("SSO: ログインに失敗しました: {e:#}"));
    Failure::Failed
}

/// 認証サーバーから戻ってくる先。結果にかかわらず画面へ転送する。
#[utoipa::path(
    get,
    path = "/api/auth/sso/callback",
    tag = "auth",
    params(CallbackQuery),
    responses((status = 303, description = "画面へ転送する。失敗した場合は`ssoError`に理由が入る")),
)]
pub async fn callback(
    State(state): State<AppState>,
    jar: CookieJar,
    Query(query): Query<CallbackQuery>,
) -> (CookieJar, Redirect) {
    let started_here = jar
        .get(STATE_COOKIE)
        .is_some_and(|c| Some(c.value()) == query.state.as_deref());
    let pending = query
        .state
        .as_deref()
        .filter(|_| started_here)
        .and_then(|s| state.sso_pending.take(s));
    let jar = jar.remove(Cookie::build(STATE_COOKIE).path(STATE_COOKIE_PATH).build());
    let Some(pending) = pending else {
        return (jar, fail_to("/", Failure::Expired));
    };
    let error_page = if pending.link_user_id.is_some() {
        "/settings"
    } else {
        "/"
    };
    let return_to = pending.return_to.clone();
    match complete(&state, &jar, pending, query).await {
        Ok(Some(token)) => (
            clear_impersonator_cookie(issue_cookie(jar, token)),
            Redirect::to(&return_to),
        ),
        Ok(None) => (jar, Redirect::to(&return_to)),
        Err(failure) => (jar, fail_to(error_page, failure)),
    }
}

fn fail_to(page: &str, failure: Failure) -> Redirect {
    Redirect::to(&format!("{page}?ssoError={}", failure.as_str()))
}

/// ログインなら新しいセッションのトークンを、連携だけなら`None`を返す。
async fn complete(
    state: &AppState,
    jar: &CookieJar,
    pending: sso::Pending,
    query: CallbackQuery,
) -> Result<Option<String>, Failure> {
    let db = &state.db;
    if let Some(error) = query.error {
        crate::logging::log(&format!("SSO: 認証サーバーがエラーを返しました: {error:?}"));
        return Err(Failure::Denied);
    }
    let code = query.code.ok_or(Failure::Failed)?;
    let settings = sso::get_settings(db).await.map_err(failed)?;
    if !settings.enabled || settings != pending.settings {
        return Err(Failure::Expired);
    }
    let link_user_id = pending.link_user_id.clone();
    let account = sso::finish(pending, code).await.map_err(failed)?;
    let linked = sso::find_user_id(db, &settings.issuer, &account.subject)
        .await
        .map_err(failed)?;

    if let Some(user_id) = link_user_id {
        // 認証している間に、ログアウトや別のユーザーへの切り替えがあれば連携しない。
        let current = match jar.get(SESSION_COOKIE) {
            Some(cookie) => session::touch(db, cookie.value()).await.map_err(failed)?,
            None => None,
        };
        if current.as_deref() != Some(user_id.as_str()) || jar.get(IMPERSONATOR_COOKIE).is_some() {
            return Err(Failure::Expired);
        }
        if linked.as_deref() == Some(user_id.as_str()) {
            return Ok(None);
        }
        let has_other = sso::linked_label(db, &settings.issuer, &user_id)
            .await
            .map_err(failed)?
            .is_some();
        if linked.is_some() || has_other {
            return Err(Failure::AlreadyLinked);
        }
        sso::link(db, &settings.issuer, &account, &user_id)
            .await
            .map_err(failed)?;
        return Ok(None);
    }

    let user_id = match linked {
        Some(user_id) => user_id,
        None if settings.auto_create => create_user(state, &settings, &account).await?,
        None => return Err(Failure::NotLinked),
    };
    session::create(db, &user_id).await.map(Some).map_err(failed)
}

async fn create_user(
    state: &AppState,
    settings: &SsoSettings,
    account: &sso::ExternalAccount,
) -> Result<String, Failure> {
    let db = &state.db;
    let username = account
        .username
        .as_deref()
        .ok_or_else(|| failed("ユーザー名(preferred_username)が返されませんでした"))?;
    if users::find_by_username(db, username).await.map_err(failed)?.is_some() {
        return Err(Failure::UsernameTaken);
    }
    // パスワードではログインできないよう、誰も知らない値にする(管理者が後から設定できる)。
    let password = openidconnect::CsrfToken::new_random().into_secret();
    let user = users::create(db, username, &password, false).await.map_err(failed)?;
    if let Err(e) = sso::link(db, &settings.issuer, account, &user.id).await {
        // 連携の無いアカウントを残すと、次から名前の重複でログインできなくなる。
        let _ = users::delete(db, &user.id).await;
        return Err(failed(e));
    }
    crate::logging::log(&format!("SSO: ユーザー「{}」を作成しました", user.username));
    Ok(user.id)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AccountSsoDto {
    pub enabled: bool,
    pub display_name: String,
    pub linked: bool,
    /// 連携している相手側のユーザー名。
    pub linked_name: Option<String>,
}

/// 自分のアカウントの、SSOとの連携の状態。
#[utoipa::path(
    get,
    path = "/api/account/sso",
    tag = "account",
    responses((status = 200, description = "連携の状態", body = AccountSsoDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn account_status(user: AuthUser, State(state): State<AppState>) -> Result<Json<AccountSsoDto>, ApiError> {
    let s = sso::get_settings(&state.db).await.map_err(internal)?;
    let label = sso::linked_label(&state.db, &s.issuer, &user.id)
        .await
        .map_err(internal)?;
    Ok(Json(AccountSsoDto {
        enabled: s.enabled,
        display_name: s.display_name,
        linked: label.is_some(),
        linked_name: label.filter(|l| !l.is_empty()),
    }))
}

/// 自分のアカウントとの連携を始める。
#[utoipa::path(
    post,
    path = "/api/account/sso/link",
    tag = "account",
    request_body = StartSsoRequest,
    responses(
        (status = 200, description = "開く認証画面のURL", body = StartSsoResponse),
        (status = 400, description = "代理ログイン中です"),
    ),
    security(("session_cookie" = [])),
)]
pub async fn link(
    user: AuthUser,
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<StartSsoRequest>,
) -> Result<(CookieJar, Json<StartSsoResponse>), ApiError> {
    if jar.get(IMPERSONATOR_COOKIE).is_some() {
        return Err((StatusCode::BAD_REQUEST, "代理ログイン中は連携できません".to_string()));
    }
    begin(&state, jar, req, Some(user.id)).await
}

/// 自分のアカウントの連携を解除する。
#[utoipa::path(
    delete,
    path = "/api/account/sso",
    tag = "account",
    responses((status = 204, description = "解除しました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn unlink(user: AuthUser, State(state): State<AppState>) -> Result<StatusCode, ApiError> {
    let s = sso::get_settings(&state.db).await.map_err(internal)?;
    sso::unlink(&state.db, &s.issuer, &user.id).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SsoSettingsDto {
    pub enabled: bool,
    pub display_name: String,
    pub issuer: String,
    pub client_id: String,
    /// クライアントシークレットが保存されているか(値は返さない)。
    pub has_client_secret: bool,
    pub auto_create: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateSsoSettingsRequest {
    pub enabled: bool,
    pub display_name: String,
    pub issuer: String,
    pub client_id: String,
    /// 省略すると、保存済みの値を使い続ける。発行者を変えるときは省略できない。
    #[serde(default)]
    pub client_secret: Option<String>,
    pub auto_create: bool,
}

/// SSOの設定を返す。誰としてログインできるかを左右するので、「サーバー設定」の権限ではなく
/// 管理者だけに限る(`update_settings`も同じ)。
#[utoipa::path(
    get,
    path = "/api/admin/sso",
    tag = "admin-settings",
    responses((status = 200, description = "SSOの設定", body = SsoSettingsDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_settings(_admin: AdminUser, State(state): State<AppState>) -> Result<Json<SsoSettingsDto>, ApiError> {
    let s = sso::get_settings(&state.db).await.map_err(internal)?;
    Ok(Json(SsoSettingsDto {
        enabled: s.enabled,
        display_name: s.display_name,
        issuer: s.issuer,
        client_id: s.client_id,
        has_client_secret: !s.client_secret.is_empty(),
        auto_create: s.auto_create,
    }))
}

/// SSOの設定を保存する。有効にするときは、認証サーバーに問い合わせて発行者のURLを確かめる。
#[utoipa::path(
    put,
    path = "/api/admin/sso",
    tag = "admin-settings",
    request_body = UpdateSsoSettingsRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "入力が足りないか、認証サーバーを確認できません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_settings(
    _admin: AdminUser,
    State(state): State<AppState>,
    Json(req): Json<UpdateSsoSettingsRequest>,
) -> Result<StatusCode, ApiError> {
    let bad = |message: &str| (StatusCode::BAD_REQUEST, message.to_string());
    let old = sso::get_settings(&state.db).await.map_err(internal)?;
    let mut issuer = req.issuer.trim().to_string();
    let client_id = req.client_id.trim().to_string();
    if req.enabled {
        if issuer.is_empty() || client_id.is_empty() {
            return Err(bad("発行者のURLとクライアントIDを入力してください"));
        }
        issuer = sso::resolve_issuer(&issuer).await.map_err(|e| {
            crate::logging::log(&format!("SSO: 発行者のURLを確認できませんでした: {e:#}"));
            (
                StatusCode::BAD_REQUEST,
                format!("認証サーバーを確認できませんでした。発行者のURLを確かめてください({e})"),
            )
        })?;
    }
    let new_secret = req
        .client_secret
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());
    let client_secret = match new_secret {
        Some(secret) => secret,
        // 保存済みのシークレットを、別のサーバーへ送らない。
        None if issuer == old.issuer => old.client_secret,
        None => String::new(),
    };
    if req.enabled && client_secret.is_empty() {
        return Err(bad("クライアントシークレットを入力してください"));
    }
    let display_name = match req.display_name.trim() {
        "" => sso::DEFAULT_DISPLAY_NAME.to_string(),
        name => name.to_string(),
    };
    let settings = SsoSettings {
        enabled: req.enabled,
        display_name,
        issuer,
        client_id,
        client_secret,
        auto_create: req.auto_create,
    };
    sso::set_settings(&state.db, &settings).await.map_err(internal)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests;
