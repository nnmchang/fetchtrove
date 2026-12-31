//! 404等で恒久的に失敗するURLの除外設定API。タスク詳細画面の失敗項目
//! から個別に除外登録し、除外済みURL一覧はタスク一覧画面で確認・解除する
//! (`excluded_urls.rs`参照)。

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use crate::auth::TasksAccess;
use crate::excluded_urls::{self, ExcludedUrl};
use crate::state::AppState;

#[utoipa::path(
    get,
    path = "/api/excluded-urls",
    tag = "excluded-urls",
    responses((status = 200, description = "除外済みURL一覧", body = [ExcludedUrl])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<ExcludedUrl>>, StatusCode> {
    let rows = excluded_urls::list(&state.db, &user.id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExcludeUrlRequest {
    pub url: String,
    #[serde(default)]
    pub reason: Option<String>,
}

#[utoipa::path(
    post,
    path = "/api/excluded-urls",
    tag = "excluded-urls",
    request_body = ExcludeUrlRequest,
    responses(
        (status = 200, description = "除外登録しました(既に除外済みならreasonのみ更新)", body = ExcludedUrl),
        (status = 400, description = "URLが空です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<ExcludeUrlRequest>,
) -> Result<Json<ExcludedUrl>, (StatusCode, String)> {
    if req.url.trim().is_empty() {
        return Err((StatusCode::BAD_REQUEST, "URLを指定してください".to_string()));
    }
    let excluded = excluded_urls::exclude(&state.db, &user.id, &req.url, req.reason)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(excluded))
}

#[derive(Deserialize, IntoParams)]
pub struct DeleteExcludedUrlQuery {
    pub url: String,
}

#[utoipa::path(
    delete,
    path = "/api/excluded-urls",
    tag = "excluded-urls",
    params(DeleteExcludedUrlQuery),
    responses(
        (status = 204, description = "除外を解除しました"),
        (status = 404, description = "除外登録されていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Query(q): Query<DeleteExcludedUrlQuery>,
) -> Result<StatusCode, StatusCode> {
    let removed = excluded_urls::unexclude(&state.db, &user.id, &q.url)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(if removed {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    })
}
