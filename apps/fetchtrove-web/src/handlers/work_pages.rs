//! 保存済みの作品に、アップロードしたファイルをページ・添付ファイルとして足すAPIと、
//! ページを削除・並び替えるAPI。処理は[`fetchtrove::append`]と[`crate::trash`]。

use std::path::Path;

use axum::Json;
use axum::extract::multipart::Multipart;
use axum::extract::{FromRequest, Request, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use fetchtrove::append::{AppendError, AppendedFiles, append_files};

use crate::auth::TasksAccess;
use crate::handlers::imports::{
    ApiError, bad_request, internal_error, multipart_error, read_limited, receive_file, staging_dir_for,
};
use crate::state::AppState;
use crate::trash;

/// 作品のパス(`path`の部分)の最大の大きさ。
const MAX_PATH_BYTES: usize = 64 * 1024;
/// 保存のID(`requestId`の部分)の最大の大きさ。
const MAX_REQUEST_ID_BYTES: usize = 128;

/// `multipart/form-data`の内容(OpenAPI用)。
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct AppendFilesForm {
    /// 作品のパス(`GET /api/work`の`path`)。ファイルより先に送る。
    pub path: String,
    /// 保存1回ごとの、重ならない文字列(省略可)。応答が届かずにやり直すときに同じものを
    /// 送ると、前回保存できていれば重ねて足さない。
    #[schema(rename = "requestId")]
    pub request_id: Option<String>,
    /// 足すファイル。ページは送った順に、既にあるページの後へ並ぶ。
    #[schema(value_type = Vec<String>, format = Binary)]
    pub file: Vec<Vec<u8>>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AppendedFilesDto {
    /// 足した後の総ページ数。
    pub page_count: usize,
    pub added_pages: usize,
    pub added_attachments: usize,
    /// サムネイルが変わったか。
    pub thumbnail_changed: bool,
}

impl From<AppendedFiles> for AppendedFilesDto {
    fn from(a: AppendedFiles) -> Self {
        Self {
            page_count: a.page_count,
            added_pages: a.added_pages,
            added_attachments: a.added_attachments,
            thumbnail_changed: a.thumbnail_changed,
        }
    }
}

/// 保存済みの作品の末尾にファイルを足す。コミックは画像だけを受け付ける。それ以外は画像・
/// 動画がページに、その他が添付ファイルになる(cbzの作品では、動画も添付ファイルにする)。
#[utoipa::path(
    post,
    path = "/api/work/pages",
    tag = "work",
    request_body(content = AppendFilesForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "追加しました", body = AppendedFilesDto),
        (status = 400, description = "この作品には追加できないファイルです"),
        (status = 403, description = "許可されていないパスです・権限がありません"),
        (status = 404, description = "作品がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn append(
    _user: TasksAccess,
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<AppendedFilesDto>, ApiError> {
    let mut multipart = Multipart::from_request(request, &state)
        .await
        .map_err(|e| (e.status(), e.body_text()))?;
    let path = match multipart.next_field().await.map_err(multipart_error)? {
        Some(field) if field.name() == Some("path") => {
            read_limited(field, MAX_PATH_BYTES, "作品のパスが長すぎます").await?
        }
        _ => return Err(bad_request("作品のパス(path)を最初に送ってください")),
    };
    let path = String::from_utf8(path).map_err(|_| bad_request("作品のパスを読めません"))?;
    let forbidden = |e| (StatusCode::FORBIDDEN, e);
    let work = state.library_roots.resolve(&path).map_err(forbidden)?;
    let root = state.library_roots.root_of(&work).map(Path::to_path_buf);
    let root = root.ok_or_else(|| forbidden("許可されていないパスです".to_string()))?;

    let (_downloader, staging_dir) = staging_dir_for(&state, root).await?;
    let mut files = Vec::new();
    let mut request_id = None;
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("file") => files.push(receive_file(field, &staging_dir).await?),
            Some("requestId") => {
                let id = read_limited(field, MAX_REQUEST_ID_BYTES, "requestIdが長すぎます").await?;
                request_id = Some(String::from_utf8(id).map_err(|_| bad_request("requestIdを読めません"))?);
            }
            _ => {}
        }
    }

    let appended = tokio::task::spawn_blocking(move || append_files(&work, files, &staging_dir, request_id.as_deref()))
        .await
        .map_err(internal_error)?
        .map_err(|e| {
            let status = match e {
                AppendError::Invalid(_) => StatusCode::BAD_REQUEST,
                AppendError::NotFound(_) => StatusCode::NOT_FOUND,
                AppendError::Write(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (status, e.to_string())
        })?;
    Ok(Json(appended.into()))
}

#[derive(Deserialize, ToSchema)]
pub struct EditPagesRequest {
    /// 作品のパス(`GET /api/work`の`path`)。
    pub path: String,
    /// 画面が読み込んだときの、作品の`version`。
    pub version: String,
    /// 画面が読み込んだときの、全ページの`name`の並び。
    pub expected: Vec<String>,
    /// 残すページの`name`の新しい並び。
    pub order: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct EditedPagesDto {
    /// 編集した後の総ページ数。
    pub page_count: usize,
    /// サムネイルが変わったか。
    pub thumbnail_changed: bool,
}

/// ページを並び替え、`order`に無いページをゴミ箱へ移す。編集すると版と
/// ページの名前が変わるので、続けて編集するなら`GET /api/work`を読み直す。
#[utoipa::path(
    put,
    path = "/api/work/pages",
    tag = "work",
    request_body = EditPagesRequest,
    responses(
        (status = 200, description = "変更しました", body = EditedPagesDto),
        (status = 400, description = "受け付けられない並びです(すべて削除・作品に無いページ・重複)"),
        (status = 403, description = "許可されていないパスです・権限がありません"),
        (status = 404, description = "作品がありません"),
        (status = 409, description = "読み込んだ後に作品のページが変わっています"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn edit(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<EditPagesRequest>,
) -> Result<Json<EditedPagesDto>, ApiError> {
    let edited =
        trash::edit_work_pages(&state, &user.username, &req.path, req.version, req.expected, req.order).await?;
    Ok(Json(EditedPagesDto {
        page_count: edited.names.len(),
        thumbnail_changed: edited.thumbnail_changed,
    }))
}
