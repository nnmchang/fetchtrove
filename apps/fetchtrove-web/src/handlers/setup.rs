//! アカウント作成用の使い捨てURL(`/setup/{token}`)。認証不要
//! (これ自体がアカウントを作る手段なので、当然ログイン前に叩ける必要がある)。
//! トークンは`invite_tokens.rs`が管理し、初回起動時の管理者作成・
//! 管理者が発行する招待URLの両方がここを通る。

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::issue_cookie;
use crate::handlers::auth::{MeResponse, to_me_response};
use crate::invite_tokens;
use crate::state::AppState;
use crate::{session, users};

const INVALID_TOKEN_MESSAGE: &str = "このURLは無効か、有効期限が切れています";

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetupInfoResponse {
    pub is_admin: bool,
}

#[utoipa::path(
    get,
    path = "/api/setup/{token}",
    tag = "setup",
    params(("token" = String, Path, description = "招待/初回起動用の使い捨てトークン")),
    responses(
        (status = 200, description = "有効なトークン", body = SetupInfoResponse),
        (status = 404, description = "無効または期限切れ"),
    ),
)]
pub async fn info(
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> Result<Json<SetupInfoResponse>, (StatusCode, &'static str)> {
    let invite = invite_tokens::find_valid(&state.db, &token)
        .await
        .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "確認に失敗しました"))?
        .ok_or((StatusCode::NOT_FOUND, INVALID_TOKEN_MESSAGE))?;
    Ok(Json(SetupInfoResponse {
        is_admin: invite.is_admin,
    }))
}

#[derive(Deserialize, ToSchema)]
pub struct CompleteSetupRequest {
    pub username: String,
    pub password: String,
}

/// トークンで指定された権限(管理者/一般)のアカウントを、リクエスト側が
/// 選んだユーザー名・パスワードで作成する。成功したらそのままログイン
/// させる(招待URLを踏んだ後にもう一度ログイン画面を挟む必要はないため)。
#[utoipa::path(
    post,
    path = "/api/setup/{token}",
    tag = "setup",
    params(("token" = String, Path, description = "招待/初回起動用の使い捨てトークン")),
    request_body = CompleteSetupRequest,
    responses(
        (status = 200, description = "作成してそのままログインします", body = MeResponse),
        (status = 400, description = "ユーザー名が重複しています等"),
        (status = 404, description = "無効または期限切れ"),
    ),
)]
pub async fn complete(
    State(state): State<AppState>,
    Path(token): Path<String>,
    jar: CookieJar,
    Json(req): Json<CompleteSetupRequest>,
) -> Result<(CookieJar, Json<MeResponse>), (StatusCode, String)> {
    let invite = invite_tokens::find_valid(&state.db, &token)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or((StatusCode::NOT_FOUND, INVALID_TOKEN_MESSAGE.to_string()))?;

    // ユーザー名が重複していた場合等はここで400になるが、トークンは
    // まだ消費しない(同じURLで別のユーザー名を選び直せるようにするため)。
    let user = users::create(&state.db, &req.username, &req.password, invite.is_admin)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let _ = invite_tokens::delete(&state.db, &token).await;
    // bootstrap(初回起動)用の案内ファイル。招待URL経由の作成では
    // そもそも存在しないので、ベストエフォートの削除で問題ない。
    let _ = std::fs::remove_file(state.data_dir.join("INITIAL_SETUP_URL.txt"));

    let session_token = session::create(&state.db, &user.id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    let response = to_me_response(&state.db, user)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok((issue_cookie(jar, session_token), Json(response)))
}
