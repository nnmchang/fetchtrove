//! 自分自身のアカウント設定API(パスワード変更・APIトークン管理)。
//! 管理者権限は不要(アカウントの作成/削除/他人のパスワードリセットのみ
//! `handlers::admin_users`で管理者限定にする)。

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::{ApiAccessGranted, AuthUser, SESSION_COOKIE};
use crate::state::AppState;
use crate::{api_tokens, session, users};

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ChangePasswordRequest {
    pub current_password: String,
    pub new_password: String,
}

/// 現在のパスワードを確認した上で変更する。変更後は今使っているタブの
/// セッションだけ残し、他のセッションは無効化する(パスワード変更前の
/// トークンが漏れていた場合に締め出すため)。
#[utoipa::path(
    put,
    path = "/api/account/password",
    tag = "account",
    request_body = ChangePasswordRequest,
    responses(
        (status = 204, description = "変更しました。今のセッション以外は無効化されます"),
        (status = 400, description = "現在のパスワードが違います"),
        (status = 401, description = "ログインが必要です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn change_password(
    user: AuthUser,
    State(state): State<AppState>,
    jar: CookieJar,
    Json(req): Json<ChangePasswordRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let verified = users::verify_password(&state.db, &user.username, &req.current_password)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if verified.is_none() {
        return Err((StatusCode::BAD_REQUEST, "現在のパスワードが違います".to_string()));
    }

    users::set_password(&state.db, &user.id, &req.new_password, false)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    match jar.get(SESSION_COOKIE) {
        Some(cookie) => {
            let _ = session::invalidate_all_for_user_except(&state.db, &user.id, cookie.value()).await;
        }
        None => {
            let _ = session::invalidate_all_for_user(&state.db, &user.id).await;
        }
    }

    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
pub struct SetThemeRequest {
    pub theme: String,
}

/// 表示テーマ(ホワイト/ブラック)を保存する。localStorageだけに頼ると
/// アクセス元URL(localhost/LAN IP/Tailscaleのホスト名等)ごとに別の
/// 保存先として扱われ、URLを変えると設定が消えて見えるため、アカウントに
/// 紐づけて保存する。
#[utoipa::path(
    put,
    path = "/api/account/theme",
    tag = "account",
    request_body = SetThemeRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "不正なテーマ値です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn set_theme(
    user: AuthUser,
    State(state): State<AppState>,
    Json(req): Json<SetThemeRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    users::set_theme(&state.db, &user.id, &req.theme)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[utoipa::path(
    get,
    path = "/api/account/api-tokens",
    tag = "account",
    responses((status = 200, description = "自分が発行したAPIトークン一覧(トークン本体は含まない)", body = [api_tokens::ApiToken])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list_api_tokens(
    ApiAccessGranted(user): ApiAccessGranted,
    State(state): State<AppState>,
) -> Result<Json<Vec<api_tokens::ApiToken>>, StatusCode> {
    let tokens = api_tokens::list(&state.db, &user.id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(tokens))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateApiTokenRequest {
    #[serde(default)]
    pub name: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateApiTokenResponse {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
    /// トークン本体。この応答でしか取得できない(以後は`api_tokens::list`が
    /// 返すDTOに含まれない)。
    pub token: String,
}

/// 新しいAPIトークンを発行する。`Authorization: Bearer <token>`として
/// 使うと、このユーザー自身と同じ権限でAPIを叩ける(auth.rs参照)。
#[utoipa::path(
    post,
    path = "/api/account/api-tokens",
    tag = "account",
    request_body = CreateApiTokenRequest,
    responses((status = 200, description = "発行しました。トークン本体はこの応答でしか取得できません", body = CreateApiTokenResponse)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create_api_token(
    ApiAccessGranted(user): ApiAccessGranted,
    State(state): State<AppState>,
    Json(req): Json<CreateApiTokenRequest>,
) -> Result<Json<CreateApiTokenResponse>, StatusCode> {
    let (created, token) = api_tokens::create(&state.db, &user.id, &req.name)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(CreateApiTokenResponse {
        id: created.id,
        name: created.name,
        created_at: created.created_at,
        last_used_at: created.last_used_at,
        token,
    }))
}

#[utoipa::path(
    delete,
    path = "/api/account/api-tokens/{id}",
    tag = "account",
    params(("id" = String, Path, description = "APIトークンのID(トークン本体ではない)")),
    responses(
        (status = 204, description = "削除しました"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete_api_token(
    ApiAccessGranted(user): ApiAccessGranted,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let deleted = api_tokens::delete(&state.db, &user.id, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(if deleted {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    })
}
