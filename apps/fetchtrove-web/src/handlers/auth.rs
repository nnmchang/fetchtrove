//! ログイン/ログアウト/現在のユーザー情報API。

use std::net::SocketAddr;

use axum::Json;
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{
    AuthUser, IMPERSONATOR_COOKIE, SESSION_COOKIE, clear_cookie, clear_impersonator_cookie, issue_cookie,
};
use crate::state::AppState;
use crate::{permissions, session, users};

#[derive(Deserialize, ToSchema)]
pub struct LoginRequest {
    pub username: String,
    pub password: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImpersonatorInfo {
    pub id: String,
    pub username: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct MeResponse {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    pub must_change_password: bool,
    pub theme: String,
    /// 実効権限(is_admin込み)のキー文字列一覧。
    pub permissions: Vec<String>,
    /// 代理ログイン中の場合、元の管理者の情報(`impersonator_csid`から
    /// 判定)。呼び出し元(`me`/`impersonate`/`stop_impersonate`)が
    /// 個別に埋める。
    pub impersonated_by: Option<ImpersonatorInfo>,
}

/// `users::User`は`permissions`フィールドをDBアクセス無しには埋められない
/// (`From<UserModel>`では空のまま)ため、常にこのヘルパー経由で
/// `MeResponse`へ変換する(単純な`From`は用意しない)。`impersonated_by`は
/// 常に`None`で返すので、必要な呼び出し元は個別に上書きする。
pub(crate) async fn to_me_response(db: &crate::db::Db, u: users::User) -> Result<MeResponse, sea_orm::DbErr> {
    let effective = permissions::effective_for_user(db, &u.id, u.is_admin).await?;
    Ok(MeResponse {
        id: u.id,
        username: u.username,
        is_admin: u.is_admin,
        must_change_password: u.must_change_password,
        theme: u.theme,
        permissions: effective.into_iter().map(|p| p.as_str().to_string()).collect(),
        impersonated_by: None,
    })
}

/// 現在代理ログイン中なら、元の管理者情報を`impersonator_csid`から引く。
/// Cookieが無い/セッションが無効/対象ユーザーが見つからない場合は単に
/// `None`(バナーが出ないだけで、`/auth/me`自体をエラーにはしない)。
pub(crate) async fn impersonator_info(db: &crate::db::Db, jar: &CookieJar) -> Option<ImpersonatorInfo> {
    let token = jar.get(IMPERSONATOR_COOKIE)?.value().to_string();
    let admin_id = session::touch(db, &token).await.ok().flatten()?;
    let admin = users::find_by_id(db, &admin_id).await.ok().flatten()?;
    Some(ImpersonatorInfo {
        id: admin.id,
        username: admin.username,
    })
}

#[utoipa::path(
    post,
    path = "/api/auth/login",
    tag = "auth",
    request_body = LoginRequest,
    responses(
        (status = 200, description = "ログイン成功。セッションCookieを発行する", body = MeResponse),
        (status = 401, description = "ユーザー名またはパスワードが違います"),
        (status = 429, description = "ログイン試行が多すぎます"),
    ),
)]
pub async fn login(
    State(state): State<AppState>,
    ConnectInfo(addr): ConnectInfo<SocketAddr>,
    jar: CookieJar,
    Json(req): Json<LoginRequest>,
) -> Result<(CookieJar, Json<MeResponse>), (StatusCode, &'static str)> {
    let ip = addr.ip();
    if !state.login_rate_limiter.is_allowed(ip) {
        return Err((
            StatusCode::TOO_MANY_REQUESTS,
            "ログイン試行が多すぎます。しばらく待ってから再試行してください",
        ));
    }

    let user = users::verify_password(&state.db, &req.username, &req.password)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "ログイン処理に失敗しました"))?;
    let Some(user) = user else {
        state.login_rate_limiter.record_failure(ip);
        return Err((StatusCode::UNAUTHORIZED, "ユーザー名またはパスワードが違います"));
    };
    state.login_rate_limiter.record_success(ip);

    let token = session::create(&state.db, &user.id)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "セッションの作成に失敗しました"))?;

    // 初回ログイン成功時、bootstrap用の平文パスワードファイルを消しておく
    // (ベストエフォート、消せなくても致命的ではない)。
    let _ = std::fs::remove_file(state.data_dir.join("INITIAL_ADMIN_PASSWORD.txt"));

    let response = to_me_response(&state.db, user)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "権限の確認に失敗しました"))?;
    Ok((issue_cookie(jar, token), Json(response)))
}

#[utoipa::path(
    post,
    path = "/api/auth/logout",
    tag = "auth",
    responses((status = 204, description = "ログアウトしました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn logout(State(state): State<AppState>, jar: CookieJar) -> (StatusCode, CookieJar) {
    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        let _ = session::invalidate(&state.db, cookie.value()).await;
    }
    (StatusCode::NO_CONTENT, clear_cookie(jar))
}

#[utoipa::path(
    get,
    path = "/api/auth/me",
    tag = "auth",
    responses(
        (status = 200, description = "現在のユーザー情報", body = MeResponse),
        (status = 401, description = "ログインが必要です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn me(
    user: AuthUser,
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, Json<MeResponse>), StatusCode> {
    let full = users::find_by_id(&state.db, &user.id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::UNAUTHORIZED)?;
    let mut response = to_me_response(&state.db, full)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let impersonator = impersonator_info(&state.db, &jar).await;

    // `impersonator_csid`が自分自身のセッションを指している場合、代理
    // ログイン中ではなく古いCookie(削除用Set-CookieのPath不一致等で
    // ブラウザに残ってしまったもの)なので無視し、この機会に消しておく
    // (自分自身へのなりすましは`impersonate`エンドポイントが常に拒否して
    // いるため、実際の代理ログインでこの状態にはなり得ない)。
    let jar = if impersonator.as_ref().is_some_and(|i| i.id == user.id) {
        response.impersonated_by = None;
        clear_impersonator_cookie(jar)
    } else {
        response.impersonated_by = impersonator;
        jar
    };

    Ok((jar, Json(response)))
}

/// 代理ログイン(なりすまし)を終了し、元の管理者セッションに戻る。
/// なりすまし用に発行したセッション(現在の`csid`)は破棄する
/// (再利用されないように)。
#[utoipa::path(
    post,
    path = "/api/auth/stop-impersonate",
    tag = "auth",
    responses(
        (status = 200, description = "終了し、元の管理者に戻りました", body = MeResponse),
        (status = 400, description = "代理ログイン中ではありません"),
    ),
    security(("session_cookie" = [])),
)]
pub async fn stop_impersonate(
    user: AuthUser,
    State(state): State<AppState>,
    jar: CookieJar,
) -> Result<(CookieJar, Json<MeResponse>), (StatusCode, &'static str)> {
    let Some(impersonator_token) = jar.get(IMPERSONATOR_COOKIE).map(|c| c.value().to_string()) else {
        return Err((StatusCode::BAD_REQUEST, "代理ログイン中ではありません"));
    };

    let admin_id = session::touch(&state.db, &impersonator_token)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "セッションの確認に失敗しました"))?
        .ok_or((StatusCode::BAD_REQUEST, "元の管理者セッションが無効です"))?;
    let admin = users::find_by_id(&state.db, &admin_id)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "ユーザー情報の取得に失敗しました"))?
        .ok_or((StatusCode::BAD_REQUEST, "元の管理者アカウントが見つかりません"))?;

    if let Some(cookie) = jar.get(SESSION_COOKIE) {
        let _ = session::invalidate(&state.db, cookie.value()).await;
    }

    crate::logging::log(&format!(
        "impersonate-stop: admin={}({}) target={}({})",
        admin.username, admin.id, user.username, user.id
    ));

    let jar = issue_cookie(jar, impersonator_token);
    let jar = clear_impersonator_cookie(jar);
    let response = to_me_response(&state.db, admin)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "権限の確認に失敗しました"))?;
    Ok((jar, Json(response)))
}
