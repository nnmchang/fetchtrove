//! ゴミ箱と、再収集のブロックのAPI。処理は[`crate::trash`]・[`crate::blocked_urls`]。

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::auth::TasksAccess;
use crate::blocked_urls::{self, BlockedUrl};
use crate::handlers::imports::{ApiError, bad_request, internal_error};
use crate::mime::{IMAGE_CACHE_CONTROL, etag_for, guess_media_mime, if_none_match_matches, not_modified};
use crate::state::AppState;
use crate::trash::{self, Kind, TrashItem, TrashOpError};

impl From<TrashOpError> for ApiError {
    fn from(e: TrashOpError) -> Self {
        let status = match e {
            TrashOpError::BadRequest(_) => StatusCode::BAD_REQUEST,
            TrashOpError::Forbidden(_) => StatusCode::FORBIDDEN,
            TrashOpError::NotFound(_) => StatusCode::NOT_FOUND,
            TrashOpError::Conflict(_) => StatusCode::CONFLICT,
            TrashOpError::Internal(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, e.to_string())
    }
}

#[derive(Deserialize, ToSchema)]
pub struct TrashWorksRequest {
    /// 作品のパス(`GET /api/work`の`path`)。
    pub paths: Vec<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct RestoreTrashRequest {
    pub ids: Vec<String>,
}

/// `ids`か`all: true`の、どちらか一方だけを指定する。
#[derive(Deserialize, ToSchema)]
pub struct PurgeTrashRequest {
    #[serde(default)]
    pub ids: Option<Vec<String>>,
    /// ゴミ箱を空にする。
    #[serde(default)]
    pub all: bool,
}

/// 1件ごとの結果。並びは処理した順で、リクエストと同じとは限らない。同じ`key`を重ねて
/// 送っても1つにまとめる。
#[derive(Default, Serialize, ToSchema)]
pub struct TrashResultsDto {
    pub results: Vec<TrashResultDto>,
}

#[derive(Serialize, ToSchema)]
pub struct TrashResultDto {
    /// リクエストで指定したパスかID。
    pub key: String,
    /// 失敗した理由。成功なら`null`。
    pub error: Option<String>,
}

impl TrashResultsDto {
    fn push(&mut self, key: String, result: Result<(), TrashOpError>) {
        let error = result.err().map(|e| e.to_string());
        self.results.push(TrashResultDto { key, error });
    }
}

/// `items`(ゴミ箱の一覧)のうち`ids`のものを、`first`の種類から順に、同じ種類の中では
/// 一覧の順に並べる。一覧に無いIDは最後に置く。
fn in_list_order(items: Vec<TrashItem>, ids: Vec<String>, first: Kind) -> Vec<String> {
    let mut rest: HashSet<&str> = ids.iter().map(String::as_str).collect();
    let (mut ordered, others): (Vec<_>, Vec<_>) = items
        .into_iter()
        .filter(|item| rest.remove(item.id.as_str()))
        .partition(|item| item.kind == first);
    ordered.extend(others);
    let unknown = ids.iter().filter(|id| rest.remove(id.as_str())).cloned();
    ordered.into_iter().map(|item| item.id).chain(unknown).collect()
}

/// まとめて行う操作を別のタスクで進める。途中で接続が切れても、残りの項目を黙って飛ばさない。
pub(crate) async fn run_to_end<T: Send + 'static>(
    operation: impl Future<Output = Result<T, ApiError>> + Send + 'static,
) -> Result<T, ApiError> {
    tokio::spawn(operation).await.map_err(internal_error)?
}

/// 作品をゴミ箱へ移す。
#[utoipa::path(
    post,
    path = "/api/library/trash",
    tag = "trash",
    request_body = TrashWorksRequest,
    responses(
        (status = 200, description = "1件ごとの結果(`key`はパス)", body = TrashResultsDto),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<TrashWorksRequest>,
) -> Result<Json<TrashResultsDto>, ApiError> {
    run_to_end(async move {
        let mut seen = HashSet::new();
        let mut done = TrashResultsDto::default();
        for path in req.paths {
            if seen.insert(path.clone()) {
                let result = trash::trash_work(&state, &user.username, &path).await;
                done.push(path, result);
            }
        }
        Ok(Json(done))
    })
    .await
}

/// ゴミ箱の項目を元の場所へ戻す。
#[utoipa::path(
    post,
    path = "/api/library/trash/restore",
    tag = "trash",
    request_body = RestoreTrashRequest,
    responses(
        (status = 200, description = "1件ごとの結果(`key`はID)", body = TrashResultsDto),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn restore(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<RestoreTrashRequest>,
) -> Result<Json<TrashResultsDto>, ApiError> {
    run_to_end(async move {
        let items = trash::list(&state.db).await.map_err(internal_error)?;
        // ページは、作品が戻っていないと戻せない。
        let mut done = TrashResultsDto::default();
        for id in in_list_order(items, req.ids, Kind::Work) {
            let result = trash::restore(&state, &id).await;
            done.push(id, result.map(|_path| ()));
        }
        Ok(Json(done))
    })
    .await
}

/// ゴミ箱の項目を完全に削除する。元には戻せない。
#[utoipa::path(
    delete,
    path = "/api/library/trash",
    tag = "trash",
    request_body = PurgeTrashRequest,
    responses(
        (status = 200, description = "1件ごとの結果(`key`はID)", body = TrashResultsDto),
        (status = 400, description = "`ids`と`all: true`のどちらか一方だけを指定してください"),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn purge(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<PurgeTrashRequest>,
) -> Result<Json<TrashResultsDto>, ApiError> {
    if req.ids.is_some() == req.all {
        return Err(bad_request("idsかall: trueのどちらか一方だけを指定してください"));
    }
    run_to_end(async move {
        let items = trash::list(&state.db).await.map_err(internal_error)?;
        let ids = req
            .ids
            .unwrap_or_else(|| items.iter().map(|item| item.id.clone()).collect());
        // 作品を先に消すと、その作品から外したページも消え、ページの分が失敗になる。
        let mut done = TrashResultsDto::default();
        for id in in_list_order(items, ids, Kind::Page) {
            let result = trash::purge(&state, &id).await;
            done.push(id, result);
        }
        Ok(Json(done))
    })
    .await
}

#[utoipa::path(
    get,
    path = "/api/library/trash",
    tag = "trash",
    responses(
        (status = 200, description = "ゴミ箱の項目(削除日時の新しい順)", body = [TrashItem]),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(_user: TasksAccess, State(state): State<AppState>) -> Result<Json<Vec<TrashItem>>, ApiError> {
    Ok(Json(trash::list(&state.db).await.map_err(internal_error)?))
}

#[derive(Deserialize, IntoParams)]
pub struct TrashThumbnailQuery {
    /// ゴミ箱の項目のID。
    pub id: String,
}

#[utoipa::path(
    get,
    path = "/api/library/trash/thumbnail",
    tag = "trash",
    params(TrashThumbnailQuery),
    responses(
        (status = 200, description = "サムネイル画像バイナリ(image/jpeg)"),
        (status = 403, description = "権限がありません"),
        (status = 404, description = "項目かサムネイルがありません(動画のページなど)"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn thumbnail(
    _user: TasksAccess,
    State(state): State<AppState>,
    Query(q): Query<TrashThumbnailQuery>,
    headers: HeaderMap,
) -> Result<Response, ApiError> {
    let bytes = trash::thumbnail(&state.db, &q.id).await?;
    let etag = etag_for(&bytes);
    if if_none_match_matches(&headers, &etag) {
        return Ok(not_modified(etag));
    }
    let headers = [
        (header::CONTENT_TYPE, guess_media_mime(&bytes).to_string()),
        (header::CACHE_CONTROL, IMAGE_CACHE_CONTROL.to_string()),
        (header::ETAG, etag),
    ];
    Ok((headers, bytes).into_response())
}

/// 削除したため、タスクが再びダウンロードしないURLの一覧。
#[utoipa::path(
    get,
    path = "/api/library/blocked-urls",
    tag = "trash",
    responses(
        (status = 200, description = "ブロックしているURL(新しい順)", body = [BlockedUrl]),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list_blocked_urls(
    _user: TasksAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<BlockedUrl>>, ApiError> {
    Ok(Json(blocked_urls::list(&state.db).await.map_err(internal_error)?))
}

#[derive(Deserialize, IntoParams)]
pub struct UnblockUrlQuery {
    pub url: String,
}

#[utoipa::path(
    delete,
    path = "/api/library/blocked-urls",
    tag = "trash",
    params(UnblockUrlQuery),
    responses(
        (status = 204, description = "ブロックを解除しました"),
        (status = 403, description = "権限がありません"),
        (status = 404, description = "ブロックされていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn unblock_url(
    _user: TasksAccess,
    State(state): State<AppState>,
    Query(q): Query<UnblockUrlQuery>,
) -> Result<StatusCode, ApiError> {
    let unblocked = state
        .blocked_urls
        .unblock(&state.db, &q.url)
        .await
        .map_err(internal_error)?;
    if !unblocked {
        return Err((StatusCode::NOT_FOUND, "このURLはブロックされていません".to_string()));
    }
    Ok(StatusCode::NO_CONTENT)
}
