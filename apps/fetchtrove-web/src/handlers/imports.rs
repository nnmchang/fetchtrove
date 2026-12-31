//! 手元のファイル(画像・動画・cbz)をアップロードして作品にするAPI。プラグインが
//! 無くても使える。保存の処理は[`fetchtrove::import`]。

use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::multipart::{Field, Multipart, MultipartError};
use axum::extract::{FromRequest, Request, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use tokio::io::AsyncWriteExt;
use utoipa::ToSchema;

use fetchtrove::import::{ImportError, ImportFile, ImportMetadata, import_work};
use fetchtrove::library::set_video_thumbnail;
use fetchtrove::model::WorkKind;

use crate::auth::TasksAccess;
use crate::downloader_registry::SharedDownloader;
use crate::handlers::folders::ensure_folder;
use crate::handlers::library::WorkKindDto;
use crate::state::AppState;

/// 作品の情報(`work`の部分)の最大の大きさ。
const MAX_WORK_JSON_BYTES: usize = 1024 * 1024;
/// サムネイル(`thumbnail`の部分)の最大の大きさ。
const MAX_THUMBNAIL_BYTES: usize = 5 * 1024 * 1024;

pub(crate) type ApiError = (StatusCode, String);

/// 登録する作品の情報。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportWorkRequest {
    /// 保存先のライブラリ(`GET /api/library/roots`が返す許可済みルート、またはその配下)。
    pub dir: String,
    /// タイトル。cbzでは省略でき、`ComicInfo.xml`のタイトル、無ければファイル名になる。
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub description: Option<String>,
    /// 取得元のURL。指定すると、タスクからは取得済みの作品として扱われる。
    #[serde(default)]
    pub source_url: Option<String>,
    /// 画像の種別(省略時は漫画)。漫画はcbz、それ以外はフォルダで保存する。動画を含む作品は、
    /// 指定によらず`illustration`(ギャラリー)になる。cbzを登録するときは使わない。
    #[serde(default)]
    pub kind: Option<WorkKindDto>,
    /// 保存先の、ライブラリ直下のフォルダ(`GET /api/library/folders`)。
    #[serde(default)]
    pub folder: Option<String>,
}

/// `multipart/form-data`の内容(OpenAPI用)。
#[derive(ToSchema)]
#[allow(dead_code)]
pub struct ImportWorkForm {
    /// 作品の情報(JSON)。ファイルより先に送る。
    pub work: ImportWorkRequest,
    /// 動画だけの作品のサムネイルにする画像(省略可)。静止画のページがあれば使わない。
    #[schema(value_type = Option<String>, format = Binary)]
    pub thumbnail: Option<Vec<u8>>,
    /// 画像・動画(送った順にページになる)、またはcbz・画像入りのzipを1つ。
    #[schema(value_type = Vec<String>, format = Binary)]
    pub file: Vec<Vec<u8>>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ImportedWorkDto {
    /// 保存した作品のパス(`GET /api/work`の`path`)。
    pub path: String,
}

/// 手元のファイルを1つの作品として保存する。
#[utoipa::path(
    post,
    path = "/api/library/imports",
    tag = "library",
    request_body(content = ImportWorkForm, content_type = "multipart/form-data"),
    responses(
        (status = 200, description = "保存しました", body = ImportedWorkDto),
        (status = 400, description = "ファイル・入力内容が正しくありません"),
        (status = 403, description = "許可されていないフォルダです・権限がありません"),
        (status = 409, description = "同じ取得元URLの作品が既にあります"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    _user: TasksAccess,
    State(state): State<AppState>,
    request: Request,
) -> Result<Json<ImportedWorkDto>, ApiError> {
    let mut multipart = Multipart::from_request(request, &state)
        .await
        .map_err(|e| (e.status(), e.body_text()))?;
    let work = match multipart.next_field().await.map_err(multipart_error)? {
        Some(field) if field.name() == Some("work") => read_work(field).await?,
        _ => return Err(bad_request("作品の情報(work)を最初に送ってください")),
    };
    let dir = state
        .library_roots
        .resolve(&work.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;

    if let Some(folder) = &work.folder {
        // 大きなファイルを受け取り終えてから断らない。保存する直前にも確かめる。
        ensure_folder(dir.clone(), folder.clone())
            .await
            .map_err(|(_, message)| bad_request(message))?;
    }

    let (downloader, staging_dir) = staging_dir_for(&state, dir).await?;

    let mut files = Vec::new();
    let mut thumbnail = None;
    while let Some(field) = multipart.next_field().await.map_err(multipart_error)? {
        match field.name() {
            Some("file") => files.push(receive_file(field, &staging_dir).await?),
            Some("thumbnail") => {
                thumbnail = Some(read_limited(field, MAX_THUMBNAIL_BYTES, "サムネイルが大きすぎます").await?);
            }
            _ => {}
        }
    }

    let metadata = ImportMetadata {
        title: work.title,
        author: work.author,
        tags: work.tags,
        description: work.description,
        source_url: work.source_url,
        kind: work.kind.map(WorkKind::from).unwrap_or_default(),
        folder: work.folder,
    };
    let manager = state.plugin_manager.clone();
    let result = tokio::task::spawn_blocking(move || {
        let path = import_work(&downloader, &manager, metadata, files)?;
        if let Some(thumbnail) = thumbnail {
            set_video_thumbnail(&path, &thumbnail);
        }
        Ok(path)
    });
    let path = result.await.map_err(internal_error)?.map_err(|e| {
        let status = match e {
            ImportError::Invalid(_) => StatusCode::BAD_REQUEST,
            ImportError::Duplicate(_) => StatusCode::CONFLICT,
            ImportError::Write(_) => StatusCode::INTERNAL_SERVER_ERROR,
        };
        (status, e.to_string())
    })?;
    Ok(Json(ImportedWorkDto {
        path: path.display().to_string(),
    }))
}

/// 出力先`dir`の、受信中のファイルを置く作業フォルダ。同じ出力先に置き、保存時にコピー
/// せず移動できるようにする。返した[`SharedDownloader`]が作業フォルダを保持する。
///
/// 初めて使うフォルダでは、履歴とファイル名の読み込みに時間がかかる。
pub(crate) async fn staging_dir_for(state: &AppState, dir: PathBuf) -> Result<(SharedDownloader, PathBuf), ApiError> {
    let registry = state.downloader_registry.clone();
    tokio::task::spawn_blocking(move || {
        let downloader = registry
            .get_or_create(&dir)
            .map_err(|e| internal_error(format!("{e:#}")))?;
        let staging_dir = downloader
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .staging_path()
            .to_path_buf();
        Ok((downloader, staging_dir))
    })
    .await
    .map_err(internal_error)?
}

/// 小さい部分を、`max`バイトまでメモリに読み込む。
pub(crate) async fn read_limited(mut field: Field<'_>, max: usize, too_large: &str) -> Result<Vec<u8>, ApiError> {
    let mut bytes = Vec::new();
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        if bytes.len() + chunk.len() > max {
            return Err(bad_request(too_large));
        }
        bytes.extend_from_slice(&chunk);
    }
    Ok(bytes)
}

async fn read_work(field: Field<'_>) -> Result<ImportWorkRequest, ApiError> {
    let json = read_limited(field, MAX_WORK_JSON_BYTES, "作品の情報が大きすぎます").await?;
    serde_json::from_slice(&json).map_err(|e| bad_request(format!("作品の情報を読めません: {e}")))
}

/// 1ファイルを、メモリに溜めずに`staging_dir`の一時ファイルへ書き出す。
pub(crate) async fn receive_file(mut field: Field<'_>, staging_dir: &Path) -> Result<ImportFile, ApiError> {
    static COUNTER: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

    // フォルダごと選ばれた場合などに付くパスは落とす。
    let name = field.file_name().unwrap_or_default();
    let name = name.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    if name.is_empty() {
        return Err(bad_request("ファイル名がありません"));
    }
    // `NamedTempFile`は所有者しか読めない権限で作られ、移動した先の作品もそのままに
    // なるため、通常の権限で作る。
    let n = COUNTER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let path = staging_dir.join(format!("upload-{n}.tmp"));
    let mut file = tokio::fs::File::create_new(&path).await.map_err(internal_error)?;
    let path = tempfile::TempPath::try_from_path(path).map_err(internal_error)?;
    let mut size = 0;
    while let Some(chunk) = field.chunk().await.map_err(multipart_error)? {
        size += chunk.len();
        file.write_all(&chunk).await.map_err(internal_error)?;
    }
    file.flush().await.map_err(internal_error)?;
    if size == 0 {
        return Err(bad_request(format!("{name}は空のファイルです")));
    }
    Ok(ImportFile { name, path })
}

pub(crate) fn bad_request(message: impl Into<String>) -> ApiError {
    (StatusCode::BAD_REQUEST, message.into())
}

pub(crate) fn internal_error(e: impl ToString) -> ApiError {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

pub(crate) fn multipart_error(e: MultipartError) -> ApiError {
    (e.status(), e.body_text())
}
