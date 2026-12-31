//! 作品の外部リンク(Mega・Rapidgator等のファイル共有サービス)の一覧と、
//! デブリッドサービス経由のダウンロード(`crate::external_downloads`)の操作。
//! 作品の詳細画面から、タスク実行時にダウンロードされなかったリンクを個別に
//! ダウンロードするために使う。保存した画像・動画は作品のページには混ぜず、
//! リンクごとの「外部コンテンツ」として別に表示する([`ExternalLinkDto::media`]・[`page`])。

use axum::Json;
use axum::extract::{Query, State};
use std::collections::HashMap;
use std::path::{Path, PathBuf};

use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library::{PageLocation, SavedMedia};

use crate::app_settings;
use crate::auth::{AuthUser, TasksAccess};
use crate::external_downloads::{self, DownloadStatus, EnqueueError};
use crate::state::AppState;

#[derive(Deserialize, IntoParams)]
pub struct ExternalLinksQuery {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLinksDto {
    /// デブリッドサービスが設定されているか(`false`ならダウンロードできない)。
    pub configured: bool,
    pub links: Vec<ExternalLinkDto>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalLinkDto {
    pub url: String,
    /// リンク先のサービスのホスト名(表示用)。
    pub host: String,
    /// ダウンロードの状況。一度も試していなければ`null`。
    pub status: Option<DownloadStatus>,
    /// 保存したファイル名(完了時)。
    pub file_name: Option<String>,
    pub file_size: Option<u64>,
    /// 失敗時のエラーメッセージ。
    pub error: Option<String>,
    /// ダウンロード中の受信済みバイト数と、全体の大きさ(分かれば)。
    pub received_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
    /// 保存したファイルを取得するURL(完了時)。
    pub file_url: Option<String>,
    /// 保存したもののうち、画面で表示できる画像・動画・テキスト(完了時。それ以外は空)。
    pub media: Vec<ExternalMediaDto>,
}

/// 外部リンクから保存した画像・動画・テキストの1つ。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExternalMediaDto {
    /// 本体を取得するURL(`GET /api/work/external-page`)。
    pub url: String,
    /// 保存したフォルダからの相対パス(表示用。保存したもの自体が1つのファイルなら
    /// そのファイル名)。
    pub name: String,
    pub is_wide: bool,
    pub is_video: bool,
    pub is_text: bool,
}

fn host_of(link: &str) -> String {
    url::Url::parse(link)
        .ok()
        .and_then(|u| u.host_str().map(|h| h.trim_start_matches("www.").to_string()))
        .unwrap_or_default()
}

/// 作品の外部リンク(`ComicInfo.xml`に保存したもの・概要文に書かれたもの)を読む。
async fn read_links(state: &AppState, path: &str) -> Result<(std::path::PathBuf, Vec<String>), (StatusCode, String)> {
    let work_path = state
        .library_roots
        .resolve(path)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let read_path = work_path.clone();
    let links = tokio::task::spawn_blocking(move || fetchtrove::library::external_links(&read_path))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    Ok((work_path, links))
}

fn internal(e: impl std::fmt::Display) -> (StatusCode, String) {
    (StatusCode::INTERNAL_SERVER_ERROR, e.to_string())
}

#[utoipa::path(
    get,
    path = "/api/work/external-links",
    tag = "work",
    params(ExternalLinksQuery),
    responses(
        (status = 200, description = "外部リンクとダウンロード状況", body = ExternalLinksDto),
        (status = 403, description = "許可されていないパスです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ExternalLinksQuery>,
) -> Result<Json<ExternalLinksDto>, (StatusCode, String)> {
    let (_, links) = read_links(&state, &q.path).await?;
    let configured = app_settings::get_debrid(&state.db)
        .await
        .map_err(internal)?
        .config()
        .is_some();
    let mut records = external_downloads::get_many(&state.db, &links)
        .await
        .map_err(internal)?;
    let encoded_path = urlencoding::encode(&q.path).into_owned();
    let mut media = saved_media(&encoded_path, &links, &records).await;
    let links = links
        .into_iter()
        .map(|url| {
            let media = media.remove(&url).unwrap_or_default();
            let record = records.remove(&url);
            let status = record.as_ref().map(|r| r.status);
            let progress = status
                .filter(|s| *s == DownloadStatus::Running)
                .and_then(|_| state.external_downloads.progress(&url));
            let file_url = (status == Some(DownloadStatus::Done)).then(|| {
                format!(
                    "/api/work/external-file?path={encoded_path}&url={}",
                    urlencoding::encode(&url)
                )
            });
            ExternalLinkDto {
                host: host_of(&url),
                status,
                file_name: record.as_ref().and_then(|r| r.file_name.clone()),
                file_size: record.as_ref().and_then(|r| r.file_size),
                error: record
                    .as_ref()
                    .filter(|r| r.status == DownloadStatus::Failed)
                    .and_then(|r| r.error.clone().or_else(|| Some("ファイルが見つかりません".into()))),
                received_bytes: progress.map(|(received, _)| received),
                total_bytes: progress.and_then(|(_, total)| total),
                file_url,
                media,
                url,
            }
        })
        .collect();
    Ok(Json(ExternalLinksDto { configured, links }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DownloadExternalLinkRequest {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
    /// ダウンロードするリンク(その作品の外部リンクのどれか)。
    pub url: String,
}

#[utoipa::path(
    post,
    path = "/api/work/external-links/download",
    tag = "work",
    request_body = DownloadExternalLinkRequest,
    responses(
        (status = 202, description = "ダウンロード待ちに追加しました(既にダウンロード中・済みなら何もしない)"),
        (status = 400, description = "デブリッドサービスが未設定、またはその作品のリンクではありません"),
        (status = 403, description = "許可されていないパスです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn download(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<DownloadExternalLinkRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let (work_path, links) = read_links(&state, &req.path).await?;
    // 作品に書かれていない任意のURLを、サーバーにダウンロードさせないため。
    if !links.contains(&req.url) {
        return Err((StatusCode::BAD_REQUEST, "この作品の外部リンクではありません".into()));
    }
    match external_downloads::enqueue(&state, &work_path, &req.url, false).await {
        Ok(_) => Ok(StatusCode::ACCEPTED),
        Err(e @ EnqueueError::NotConfigured) => Err((StatusCode::BAD_REQUEST, e.to_string())),
        Err(e) => Err(internal(e)),
    }
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingExternalLinksDto {
    /// デブリッドサービスが設定されているか(`false`ならダウンロードできない)。
    pub configured: bool,
    pub links: Vec<PendingExternalLinkDto>,
}

/// まだダウンロードを終えていない外部リンク1件(作品をまたいだ一覧の要素)。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PendingExternalLinkDto {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
    pub title: String,
    pub url: String,
    pub host: String,
    /// ダウンロードの状況。一度も試していなければ`null`(完了したものは含めない)。
    pub status: Option<DownloadStatus>,
    pub error: Option<String>,
    pub received_bytes: Option<u64>,
    pub total_bytes: Option<u64>,
}

/// ライブラリ全体(許可されている全ルート)の、まだダウンロードを終えていない
/// 外部リンクの一覧。作品はライブラリの索引から読むため、索引にまだ無い作品
/// (一覧の更新前)は含まれない。同じリンクを複数の作品が持つ場合は最初の1件だけ。
#[utoipa::path(
    get,
    path = "/api/external-links/pending",
    tag = "work",
    responses((status = 200, description = "未ダウンロードの外部リンク", body = PendingExternalLinksDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn pending(
    _user: AuthUser,
    State(state): State<AppState>,
) -> Result<Json<PendingExternalLinksDto>, (StatusCode, String)> {
    let roots = state.library_roots.roots().to_vec();
    let works = tokio::task::spawn_blocking(move || -> anyhow::Result<Vec<fetchtrove::library::WorkExternalLinks>> {
        let mut works = Vec::new();
        for root in &roots {
            works.extend(fetchtrove::library::external_links_indexed(root)?);
        }
        Ok(works)
    })
    .await
    .map_err(internal)?
    .map_err(internal)?;

    let configured = app_settings::get_debrid(&state.db)
        .await
        .map_err(internal)?
        .config()
        .is_some();
    let all_links: Vec<String> = works.iter().flat_map(|w| w.links.iter().cloned()).collect();
    let records = external_downloads::get_many(&state.db, &all_links)
        .await
        .map_err(internal)?;

    let mut seen = std::collections::HashSet::new();
    let mut links = Vec::new();
    for work in works {
        let path = work.path.display().to_string();
        for url in work.links {
            if !seen.insert(url.clone()) {
                continue;
            }
            let record = records.get(&url);
            let status = record.map(|r| r.status);
            if status == Some(DownloadStatus::Done) {
                continue;
            }
            let progress = status
                .filter(|s| *s == DownloadStatus::Running)
                .and_then(|_| state.external_downloads.progress(&url));
            links.push(PendingExternalLinkDto {
                path: path.clone(),
                title: work.title.clone(),
                host: host_of(&url),
                status,
                error: record
                    .filter(|r| r.status == DownloadStatus::Failed)
                    .and_then(|r| r.error.clone().or_else(|| Some("ファイルが見つかりません".into()))),
                received_bytes: progress.map(|(received, _)| received),
                total_bytes: progress.and_then(|(_, total)| total),
                url,
            });
        }
    }
    Ok(Json(PendingExternalLinksDto { configured, links }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DownloadExternalLinksRequest {
    pub items: Vec<DownloadExternalLinkRequest>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DownloadExternalLinksResponse {
    /// ダウンロード待ちに追加した件数。
    pub queued: usize,
    /// 既にダウンロード中・済みだった件数。
    pub skipped: usize,
}

/// 複数の外部リンクをまとめてダウンロード待ちに追加する(未ダウンロード一覧の
/// 一括ダウンロード)。どれか1件でも作品のリンクでなければ、何も追加せず400。
#[utoipa::path(
    post,
    path = "/api/external-links/download",
    tag = "work",
    request_body = DownloadExternalLinksRequest,
    responses(
        (status = 202, description = "ダウンロード待ちに追加しました", body = DownloadExternalLinksResponse),
        (status = 400, description = "デブリッドサービスが未設定、またはその作品のリンクではありません"),
        (status = 403, description = "許可されていないパスです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn download_many(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<DownloadExternalLinksRequest>,
) -> Result<(StatusCode, Json<DownloadExternalLinksResponse>), (StatusCode, String)> {
    // 作品ごとにリンクを1回だけ読み、全件が作品のリンクであることを先に確かめる
    // (作品に書かれていない任意のURLを、サーバーにダウンロードさせないため)。
    let mut works: HashMap<String, (PathBuf, Vec<String>)> = HashMap::new();
    for item in &req.items {
        if !works.contains_key(&item.path) {
            let read = read_links(&state, &item.path).await?;
            works.insert(item.path.clone(), read);
        }
        if !works[&item.path].1.contains(&item.url) {
            return Err((
                StatusCode::BAD_REQUEST,
                format!("この作品の外部リンクではありません: {}", item.url),
            ));
        }
    }
    let (mut queued, mut skipped) = (0, 0);
    for item in &req.items {
        match external_downloads::enqueue(&state, &works[&item.path].0, &item.url, false).await {
            Ok(external_downloads::EnqueueOutcome::Queued) => queued += 1,
            Ok(_) => skipped += 1,
            Err(e @ EnqueueError::NotConfigured) => return Err((StatusCode::BAD_REQUEST, e.to_string())),
            Err(e) => return Err(internal(e)),
        }
    }
    Ok((
        StatusCode::ACCEPTED,
        Json(DownloadExternalLinksResponse { queued, skipped }),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DownloadWorksExternalLinksRequest {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub paths: Vec<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DownloadWorksExternalLinksResponse {
    /// ダウンロード待ちに追加したリンクの件数。
    pub queued: usize,
    /// 既にダウンロード中・済みだったリンクの件数。
    pub skipped: usize,
    /// 外部リンクを1件も持っていなかった作品の数。
    pub works_without_links: usize,
    /// 作品ファイルを読めず、外部リンクを調べられなかった作品の数。
    pub unreadable_works: usize,
}

/// 作品の外部リンクを読み、`(作品のパス, リンク)`の組にする。読めなかった作品は
/// `Err`として返す(1件が壊れていても、ほかの作品は続けられるように)。
fn read_works_links(work_paths: Vec<PathBuf>) -> Vec<(PathBuf, anyhow::Result<Vec<String>>)> {
    work_paths
        .into_iter()
        .map(|path| {
            let links = fetchtrove::library::external_links(&path);
            (path, links)
        })
        .collect()
}

/// 選んだ作品(作品一覧で表示中のものから選んだもの)の外部リンクを、まとめて
/// ダウンロード待ちに追加する。リンクは作品ファイルから読むため、どのリンクを
/// 落とすかを呼び出し側が知っている必要はない。失敗したことのあるリンクも
/// 試し直す(既にダウンロード中・済みのものは何もしない)。
#[utoipa::path(
    post,
    path = "/api/external-links/download-works",
    tag = "work",
    request_body = DownloadWorksExternalLinksRequest,
    responses(
        (status = 202, description = "ダウンロード待ちに追加しました", body = DownloadWorksExternalLinksResponse),
        (status = 400, description = "デブリッドサービスが未設定です"),
        (status = 403, description = "許可されていないパスです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn download_works(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<DownloadWorksExternalLinksRequest>,
) -> Result<(StatusCode, Json<DownloadWorksExternalLinksResponse>), (StatusCode, String)> {
    // 何千件もの作品ファイルを読んでから未設定と分かるのを避けるため、先に確かめる。
    if app_settings::get_debrid(&state.db)
        .await
        .map_err(internal)?
        .config()
        .is_none()
    {
        return Err((StatusCode::BAD_REQUEST, EnqueueError::NotConfigured.to_string()));
    }
    // 許可されていないパスが1件でもあれば、何も追加しない。
    let mut work_paths = Vec::with_capacity(req.paths.len());
    let mut seen = std::collections::HashSet::new();
    for path in &req.paths {
        if !seen.insert(path.as_str()) {
            continue;
        }
        work_paths.push(
            state
                .library_roots
                .resolve(path)
                .map_err(|e| (StatusCode::FORBIDDEN, e))?,
        );
    }
    let works = tokio::task::spawn_blocking(move || read_works_links(work_paths))
        .await
        .map_err(internal)?;

    let mut response = DownloadWorksExternalLinksResponse {
        queued: 0,
        skipped: 0,
        works_without_links: 0,
        unreadable_works: 0,
    };
    for (work_path, links) in works {
        let links = match links {
            Ok(links) => links,
            Err(e) => {
                crate::logging::log(&format!(
                    "警告: 作品の外部リンクを読めませんでした({}): {e}",
                    work_path.display()
                ));
                response.unreadable_works += 1;
                continue;
            }
        };
        if links.is_empty() {
            response.works_without_links += 1;
        }
        for link in &links {
            match external_downloads::enqueue(&state, &work_path, link, false).await {
                Ok(external_downloads::EnqueueOutcome::Queued) => response.queued += 1,
                Ok(_) => response.skipped += 1,
                Err(e @ EnqueueError::NotConfigured) => return Err((StatusCode::BAD_REQUEST, e.to_string())),
                Err(e) => return Err(internal(e)),
            }
        }
    }
    Ok((StatusCode::ACCEPTED, Json(response)))
}

#[derive(Deserialize, IntoParams)]
pub struct ExternalFileQuery {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
    /// ダウンロード済みのリンク。
    pub url: String,
}

#[utoipa::path(
    get,
    path = "/api/work/external-file",
    tag = "work",
    params(ExternalFileQuery),
    responses(
        (status = 200, description = "ダウンロード済みのファイル本体"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "まだダウンロードしていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn file(_user: AuthUser, State(state): State<AppState>, Query(q): Query<ExternalFileQuery>) -> Response {
    let (path, record) = match saved_record(&state, &q.path, &q.url).await {
        Ok(saved) => saved,
        Err(e) => return e.into_response(),
    };
    // フォルダのリンクは中のファイルをまとめたフォルダなので、その場でzipにして返す
    // (`work::download_work`の作品フォルダと同じ)。
    let is_dir = path.is_dir();
    let opened = tokio::task::spawn_blocking(move || -> std::io::Result<(std::fs::File, u64)> {
        if is_dir {
            let mut archive = tempfile::tempfile()?;
            let len = fetchtrove::cbz::archive_work_dir(&path, &archive).map_err(std::io::Error::other)?;
            std::io::Seek::rewind(&mut archive)?;
            Ok((archive, len))
        } else {
            let file = std::fs::File::open(&path)?;
            let len = file.metadata()?.len();
            Ok((file, len))
        }
    })
    .await;
    let (file, len) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(e)) => return (StatusCode::NOT_FOUND, e.to_string()).into_response(),
        Err(e) => return internal(e).into_response(),
    };
    // 制御文字混入時のヘッダーインジェクション対策(`work::download_work`と同じ)。
    let mut file_name: String = record
        .file_name
        .unwrap_or_else(|| "file".into())
        .chars()
        .filter(|c| !c.is_control())
        .collect();
    if is_dir {
        file_name.push_str(".zip");
    }
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        file_name.replace('"', "'").replace(|c: char| !c.is_ascii(), "_"),
        urlencoding::encode(&file_name)
    );
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file)));
    (
        [
            (header::CONTENT_TYPE, "application/octet-stream".to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        body,
    )
        .into_response()
}

/// 作品(`path`)の外部リンク`url`の、保存済みのファイル・フォルダのパスと記録。
async fn saved_record(
    state: &AppState,
    path: &str,
    url: &str,
) -> Result<(PathBuf, external_downloads::DownloadRecord), (StatusCode, String)> {
    let (_, links) = read_links(state, path).await?;
    if !links.iter().any(|l| l == url) {
        return Err((StatusCode::NOT_FOUND, "この作品の外部リンクではありません".into()));
    }
    let not_yet = || (StatusCode::NOT_FOUND, "まだダウンロードしていません".to_string());
    let record = match external_downloads::get(&state.db, url).await.map_err(internal)? {
        Some(record) if record.status == DownloadStatus::Done => record,
        _ => return Err(not_yet()),
    };
    let saved = record.file_path.clone().ok_or_else(not_yet)?;
    Ok((saved, record))
}

/// 保存済みの外部リンク(`records`のうち完了したもの)ごとの、表示できる画像・動画。
/// 中身を読めなくても一覧自体は返せるよう、エラーにはせず空にする。
async fn saved_media(
    encoded_path: &str,
    links: &[String],
    records: &HashMap<String, external_downloads::DownloadRecord>,
) -> HashMap<String, Vec<ExternalMediaDto>> {
    let saved: Vec<(String, PathBuf)> = links
        .iter()
        .filter_map(|url| {
            let record = records.get(url)?;
            let file = record
                .file_path
                .clone()
                .filter(|_| record.status == DownloadStatus::Done)?;
            Some((url.clone(), file))
        })
        .collect();
    if saved.is_empty() {
        return HashMap::new();
    }
    let encoded_path = encoded_path.to_string();
    tokio::task::spawn_blocking(move || {
        saved
            .into_iter()
            .map(|(url, file)| {
                let encoded_url = urlencoding::encode(&url).into_owned();
                let file_name = file
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let media = fetchtrove::library::saved_media(&file)
                    .into_iter()
                    .map(|m: SavedMedia| ExternalMediaDto {
                        url: format!(
                            "/api/work/external-page?path={encoded_path}&url={encoded_url}&file={}",
                            urlencoding::encode(&m.relative)
                        ),
                        name: if m.relative.is_empty() {
                            file_name.clone()
                        } else {
                            m.relative
                        },
                        is_wide: m.is_wide,
                        is_video: m.is_video,
                        is_text: m.is_text,
                    })
                    .collect();
                (url, media)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// 保存したフォルダ`saved`の中の`relative`(`/`区切りの相対パス)を、フォルダの外を
/// 指していないことを確かめてから実際のパスにする。`relative`が空なら`saved`自体。
fn resolve_saved_file(saved: &Path, relative: &str) -> Option<PathBuf> {
    if relative.is_empty() {
        return Some(saved.to_path_buf());
    }
    let mut path = saved.to_path_buf();
    for part in relative.split('/') {
        let mut components = Path::new(part).components();
        match (components.next(), components.next()) {
            (Some(std::path::Component::Normal(name)), None) => path.push(name),
            _ => return None,
        }
    }
    // フォルダ内のシンボリックリンクで外へ出ていないことも確かめる。
    let real = path.canonicalize().ok()?;
    real.starts_with(saved.canonicalize().ok()?).then_some(real)
}

#[derive(Deserialize, IntoParams)]
pub struct ExternalPageQuery {
    pub path: String,
    pub url: String,
    /// 保存したフォルダの中のファイルの相対パス(`/`区切り)。保存したもの自体が
    /// 1つのファイルなら空。
    #[serde(default)]
    pub file: String,
}

/// 外部リンクから保存した画像・動画・テキストを返す(`Range`に対応)。
#[utoipa::path(
    get,
    path = "/api/work/external-page",
    tag = "work",
    params(ExternalPageQuery),
    responses(
        (status = 200, description = "画像・動画・テキストの本体"),
        (status = 206, description = "`Range`で要求された部分"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn page(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ExternalPageQuery>,
    headers: HeaderMap,
) -> Response {
    let (saved, _) = match saved_record(&state, &q.path, &q.url).await {
        Ok(saved) => saved,
        Err(e) => return e.into_response(),
    };
    let not_found = || (StatusCode::NOT_FOUND, "ファイルが見つかりません").into_response();
    let Some(file) = resolve_saved_file(&saved, &q.file) else {
        return not_found();
    };
    let Some(file_name) = file.file_name().and_then(|n| n.to_str()).map(str::to_string) else {
        return not_found();
    };
    let is_text = fetchtrove::library::is_saved_text_entry(&file_name);
    let is_media = is_text
        || fetchtrove::library::is_page_image_entry(&file_name)
        || fetchtrove::library::is_page_video_entry(&file_name);
    let len = match std::fs::metadata(&file) {
        Ok(meta) if meta.is_file() && is_media => meta.len(),
        _ => return not_found(),
    };
    let location = PageLocation {
        file_name,
        file,
        offset: 0,
        len,
    };
    let mut response = crate::range::serve_location(location, &headers).await;
    if is_text {
        // 保存したHTML等をブラウザに解釈させず、あくまでテキストとして扱わせる。
        response.headers_mut().insert(
            header::X_CONTENT_TYPE_OPTIONS,
            header::HeaderValue::from_static("nosniff"),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resolve_saved_file_stays_inside_the_saved_folder() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-web-test-saved-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("saved/sub")).unwrap();
        std::fs::write(dir.join("saved/sub/a.mp4"), b"v").unwrap();
        std::fs::write(dir.join("secret.png"), b"s").unwrap();
        let saved = dir.join("saved");

        assert_eq!(
            resolve_saved_file(&saved, "sub/a.mp4"),
            Some(saved.join("sub/a.mp4").canonicalize().unwrap())
        );
        assert_eq!(
            resolve_saved_file(&saved, ""),
            Some(saved.clone()),
            "空なら保存したもの自体"
        );
        for outside in [
            "../secret.png",
            "sub/../../secret.png",
            "/etc/passwd",
            "sub//a.mp4",
            "missing.mp4",
        ] {
            assert_eq!(resolve_saved_file(&saved, outside), None, "{outside}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.join("secret.png"), saved.join("link.png")).unwrap();
            assert_eq!(resolve_saved_file(&saved, "link.png"), None, "リンクで外へ出られない");
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn host_of_strips_www() {
        assert_eq!(host_of("https://www.mediafire.com/file/x"), "mediafire.com");
        assert_eq!(host_of("https://mega.nz/file/x#k"), "mega.nz");
        assert_eq!(host_of("not a url"), "");
    }
}
