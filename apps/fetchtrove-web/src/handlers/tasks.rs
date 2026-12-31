//! タスク管理API: URL+オプションの保存(CRUD)と、手動実行(NDJSON進捗配信)。
//! 自動実行そのものはバックグラウンドスケジューラ(`main.rs`)が担う。

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use tokio::sync::mpsc;
use tokio_stream::StreamExt;
use tokio_stream::wrappers::UnboundedReceiverStream;
use utoipa::{IntoParams, ToSchema};

use serde::Serialize;

use crate::auth::{AuthUser, TasksAccess};
use crate::downloader_registry::LibraryLoad;
use crate::state::AppState;
use crate::task_runner::{self, RunKind};
use crate::task_runtime::{TaskProgress, TaskRuntime};
use crate::tasks::{self, ScrapeTask, TaskPatch};
use crate::url_safety;
use crate::worker::DownloadEvent;

/// フロントエンドへ返す実際のタスク表現。`ScrapeTask`(保存データ)に、
/// 「今まさに実行中か」を実行時状態から合成して付け足す。この`running`は
/// DBには保存しない一時情報なので、`ScrapeTask`自体には持たせず
/// レスポンス組み立て時にここで合成する。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskDto {
    #[serde(flatten)]
    pub task: ScrapeTask,
    pub running: bool,
}

fn to_dto(runtime: &TaskRuntime, task: ScrapeTask) -> TaskDto {
    let running = runtime.is_running(&task.id);
    TaskDto { task, running }
}

#[utoipa::path(
    get,
    path = "/api/tasks",
    tag = "tasks",
    responses((status = 200, description = "保存済みタスク一覧", body = [TaskDto])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<TaskDto>>, StatusCode> {
    let tasks = tasks::list(&state.db, &user.id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(
        tasks
            .into_iter()
            .map(|task| to_dto(&state.task_runtime, task))
            .collect(),
    ))
}

/// タスクの作成時に指定する、URL・タスク名以外のオプション。単体作成
/// ([`CreateTaskRequest`])と一括作成([`BulkCreateTasksRequest`])で共通。
#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskOptions {
    pub output_dir: String,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub auto_run: bool,
    #[serde(default)]
    pub skip_known_listing: bool,
    #[serde(default)]
    pub use_page_cache: bool,
    #[serde(default)]
    pub download_external_links: bool,
    #[serde(default)]
    pub interval_minutes: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateTaskRequest {
    pub name: String,
    pub url: String,
    #[serde(flatten)]
    pub options: TaskOptions,
}

/// 新規作成するタスクの保存データを組み立てる(実行結果フィールドは空)。
fn new_task(name: String, url: String, options: &TaskOptions) -> ScrapeTask {
    ScrapeTask {
        id: tasks::generate_id(),
        name,
        url,
        output_dir: options.output_dir.clone(),
        force: options.force,
        enabled: true,
        auto_run: options.auto_run,
        skip_known_listing: options.skip_known_listing,
        use_page_cache: options.use_page_cache,
        download_external_links: options.download_external_links,
        // 0(未指定)なら1時間ごとを既定にする。
        interval_minutes: if options.interval_minutes == 0 {
            60
        } else {
            options.interval_minutes
        },
        last_run_at: None,
        last_result: None,
        last_succeeded: None,
        last_failed: None,
        last_skipped: None,
        last_failed_items: Vec::new(),
        last_unavailable: None,
        last_unavailable_items: Vec::new(),
        created_at: 0,
    }
}

#[utoipa::path(
    post,
    path = "/api/tasks",
    tag = "tasks",
    request_body = CreateTaskRequest,
    responses(
        (status = 200, description = "作成しました", body = TaskDto),
        (status = 400, description = "URLが不正/危険、または出力先フォルダが許可範囲外です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<CreateTaskRequest>,
) -> Result<Json<TaskDto>, (StatusCode, String)> {
    url_safety::validate_public_url(&req.url)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    state
        .library_roots
        .resolve(&req.options.output_dir)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let task = new_task(req.name, req.url, &req.options);
    let created = tasks::create(&state.db, &user.id, task)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(to_dto(&state.task_runtime, created)))
}

/// 一括作成で1回に受け付けるURLの上限(URLごとにDNS解決を伴う検証を
/// 行うため、際限なく受け付けてリクエストが返らなくならないようにする)。
const MAX_BULK_CREATE_ITEMS: usize = 500;

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkTaskItem {
    pub url: String,
    /// タスク名。省略・空ならURLをそのまま使う。
    #[serde(default)]
    pub name: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkCreateTasksRequest {
    pub items: Vec<BulkTaskItem>,
    /// 全タスクに共通のオプション。
    #[serde(flatten)]
    pub options: TaskOptions,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase", tag = "status")]
pub enum BulkCreateResult {
    /// 作成した。
    Created { url: String, task: Box<TaskDto> },
    /// 既に同じURLのタスクがある(またはリクエスト内で重複している)ため作成しなかった。
    Skipped { url: String, reason: String },
    /// URLが不正/危険等の理由で作成できなかった。
    Failed { url: String, error: String },
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BulkCreateTasksResponse {
    /// リクエストの`items`と同じ順の、URLごとの結果。
    pub results: Vec<BulkCreateResult>,
}

/// 複数のURLから、共通のオプションでタスクをまとめて作成する。一部のURLが
/// 不正でも他のURLは作成し、URLごとの結果を返す(全体を400にはしない)。
/// 同じユーザーが既に同じURLのタスクを持っている場合と、リクエスト内で
/// 重複したURLはスキップする(同じ一覧を二重に巡回させないため)。
#[utoipa::path(
    post,
    path = "/api/tasks/bulk",
    tag = "tasks",
    request_body = BulkCreateTasksRequest,
    responses(
        (status = 200, description = "URLごとの作成結果", body = BulkCreateTasksResponse),
        (status = 400, description = "出力先フォルダが許可範囲外、URLが空、または件数が多すぎます"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn bulk_create(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<BulkCreateTasksRequest>,
) -> Result<Json<BulkCreateTasksResponse>, (StatusCode, String)> {
    if req.items.is_empty() {
        return Err((StatusCode::BAD_REQUEST, "URLが指定されていません".to_string()));
    }
    if req.items.len() > MAX_BULK_CREATE_ITEMS {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("一度に登録できるのは{MAX_BULK_CREATE_ITEMS}件までです"),
        ));
    }
    state
        .library_roots
        .resolve(&req.options.output_dir)
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let mut known_urls: std::collections::HashSet<String> = tasks::list(&state.db, &user.id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .into_iter()
        .map(|t| t.url)
        .collect();
    // 検証結果はホスト(とポート)だけで決まるので、同じサイトのURLが
    // 並んでいてもDNS解決は1回で済ませる。
    let mut validated_hosts: std::collections::HashMap<String, Result<(), String>> = std::collections::HashMap::new();

    let mut results = Vec::with_capacity(req.items.len());
    for item in req.items {
        let url = item.url.trim().to_string();
        if known_urls.contains(&url) {
            results.push(BulkCreateResult::Skipped {
                url,
                reason: "同じURLのタスクが既にあります".to_string(),
            });
            continue;
        }
        let host_key = url::Url::parse(&url).ok().and_then(|u| {
            Some(format!(
                "{}://{}:{}",
                u.scheme(),
                u.host_str()?,
                u.port_or_known_default()?
            ))
        });
        let validation = match host_key.as_ref().and_then(|k| validated_hosts.get(k)) {
            Some(cached) => cached.clone(),
            None => {
                let result = url_safety::validate_public_url(&url).await;
                if let Some(key) = host_key {
                    validated_hosts.insert(key, result.clone());
                }
                result
            }
        };
        if let Err(error) = validation {
            results.push(BulkCreateResult::Failed { url, error });
            continue;
        }

        let name = item
            .name
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| url.clone());
        match tasks::create(&state.db, &user.id, new_task(name, url.clone(), &req.options)).await {
            Ok(created) => {
                known_urls.insert(url.clone());
                results.push(BulkCreateResult::Created {
                    url,
                    task: Box::new(to_dto(&state.task_runtime, created)),
                });
            }
            Err(e) => results.push(BulkCreateResult::Failed {
                url,
                error: e.to_string(),
            }),
        }
    }
    Ok(Json(BulkCreateTasksResponse { results }))
}

#[derive(Deserialize, IntoParams)]
pub struct FetchTitleQuery {
    pub url: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FetchTitleResponse {
    /// ページの`<title>`から取れた値。見つからなければ`null`
    /// (タスク名欄は空のままにし、利用者に手入力してもらう)。
    pub title: Option<String>,
}

/// タスク作成フォームの補助: 指定URLへアクセスし、`<title>`タグの内容を
/// タスク名の候補として返す。既存のスクレイピングと同じ共有`Fetcher`
/// (SSRF検証込み・スロットリング・リトライ)を使い、プラグインのパース処理は経由しない。
#[utoipa::path(
    get,
    path = "/api/tasks/fetch-title",
    tag = "tasks",
    params(FetchTitleQuery),
    responses(
        (status = 200, description = "取得結果(見つからなければtitleはnull)", body = FetchTitleResponse),
        (status = 400, description = "URLが不正/危険です"),
        (status = 502, description = "ページの取得に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn fetch_title(
    TasksAccess(_user): TasksAccess,
    State(state): State<AppState>,
    Query(q): Query<FetchTitleQuery>,
) -> Result<Json<FetchTitleResponse>, (StatusCode, String)> {
    url_safety::validate_public_url(&q.url)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;

    let plugin_manager = state.plugin_manager.clone();
    let url = q.url.clone();
    let bytes = tokio::task::spawn_blocking(move || plugin_manager.fetch_bytes(&url, &|| false))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("内部エラー: {e}")))?
        .map_err(|e| (StatusCode::BAD_GATEWAY, e.to_string()))?;

    Ok(Json(FetchTitleResponse {
        title: extract_html_title(&bytes),
    }))
}

/// HTMLバイト列から`<title>`タグの中身を取り出す(大文字小文字は無視)。
/// 見つからない、または空白のみなら`None`。
fn extract_html_title(bytes: &[u8]) -> Option<String> {
    let html = String::from_utf8_lossy(bytes);
    let lower = html.to_ascii_lowercase();
    let open = lower.find("<title")?;
    let content_start = lower[open..].find('>').map(|i| open + i + 1)?;
    let content_end = content_start + lower[content_start..].find("</title")?;
    let decoded = decode_html_entities(&html[content_start..content_end]);
    let normalized = decoded.split_whitespace().collect::<Vec<_>>().join(" ");
    if normalized.is_empty() { None } else { Some(normalized) }
}

/// タイトル抽出専用の最小限のHTMLエンティティデコード
/// (フルのHTMLパーサを導入するほどの用途ではないため)。
fn decode_html_entities(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        let end = tail.find(';').filter(|&i| i <= 10);
        match end {
            Some(end) => {
                let entity = &tail[1..end];
                let replacement = match entity {
                    "amp" => Some('&'),
                    "lt" => Some('<'),
                    "gt" => Some('>'),
                    "quot" => Some('"'),
                    "apos" => Some('\''),
                    _ => decode_numeric_entity(entity),
                };
                match replacement {
                    Some(c) => {
                        out.push(c);
                        rest = &tail[end + 1..];
                    }
                    None => {
                        out.push('&');
                        rest = &tail[1..];
                    }
                }
            }
            None => {
                out.push('&');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// 数値文字参照(`&#39;` / `&#x27;`)を1文字にデコードする。
fn decode_numeric_entity(entity: &str) -> Option<char> {
    let digits = entity.strip_prefix('#')?;
    if let Some(hex) = digits.strip_prefix('x').or_else(|| digits.strip_prefix('X')) {
        u32::from_str_radix(hex, 16).ok().and_then(char::from_u32)
    } else {
        digits.parse::<u32>().ok().and_then(char::from_u32)
    }
}

#[utoipa::path(
    put,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    request_body = TaskPatch,
    responses(
        (status = 200, description = "更新しました(渡したフィールドのみ変更)", body = TaskDto),
        (status = 400, description = "URLが不正/危険、または出力先フォルダが許可範囲外です"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(patch): Json<TaskPatch>,
) -> Result<Json<TaskDto>, (StatusCode, String)> {
    if let Some(url) = &patch.url {
        url_safety::validate_public_url(url)
            .await
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    }
    if let Some(output_dir) = &patch.output_dir {
        state
            .library_roots
            .resolve(output_dir)
            .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    }

    let updated = tasks::update(&state.db, &user.id, &id, patch)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or((StatusCode::NOT_FOUND, "タスクが見つかりません".to_string()))?;
    Ok(Json(to_dto(&state.task_runtime, updated)))
}

#[utoipa::path(
    delete,
    path = "/api/tasks/{id}",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    responses(
        (status = 204, description = "削除しました"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let deleted = tasks::delete(&state.db, &user.id, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(if deleted {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    })
}

/// 保存済みタスクを今すぐ実行する。応答ボディはダウンロードと同じNDJSON
/// (1行1 [`DownloadEvent`])で、完了時にDBへ結果概要も記録する。
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/run",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    responses(
        (status = 200, description = "NDJSONストリーム。1行ごとにDownloadEventのJSON", content_type = "application/x-ndjson", body = DownloadEvent),
        (status = 404, description = "見つかりません"),
        (status = 409, description = "既に実行中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn run(TasksAccess(user): TasksAccess, State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match tasks::get(&state.db, &user.id, &id).await {
        Ok(Some(task)) => task,
        Ok(None) => return (StatusCode::NOT_FOUND, "タスクが見つかりません").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let Some(cancel) = state.task_runtime.try_start(&id) else {
        return (StatusCode::CONFLICT, "このタスクは既に実行中です").into_response();
    };

    let (client_tx, client_rx) = mpsc::unbounded_channel::<DownloadEvent>();
    let spawned = task_runner::spawn_run(&state, user.id.clone(), task, RunKind::Full, cancel, move |event| {
        let _ = client_tx.send(event);
    })
    .await;

    if let Err(e) = spawned {
        state.task_runtime.finish(&id);
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }

    let stream = UnboundedReceiverStream::new(client_rx).map(|event| {
        let mut line = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
        line.push('\n');
        Ok::<_, std::io::Error>(line)
    });

    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(Body::from_stream(stream))
        .expect("valid response")
}

/// 保存済みタスクの実行を開始だけして、完了を待たずに202を返す。進捗は
/// タスクの進捗のWebSocket(`GET /api/tasks/events`)で追う。`run`のNDJSONストリームは完了まで
/// 接続を占有するため、一括実行で多数のタスクを同時に`run`すると、
/// HTTP/1.1のブラウザの同一ホスト同時接続数上限(6)を超えた分がサーバーに
/// 届かないまま待たされる(=実行されない)。それを避けるための入口。
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/start",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    responses(
        (status = 202, description = "実行を開始しました"),
        (status = 404, description = "見つかりません"),
        (status = 409, description = "既に実行中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn start(TasksAccess(user): TasksAccess, State(state): State<AppState>, Path(id): Path<String>) -> Response {
    let task = match tasks::get(&state.db, &user.id, &id).await {
        Ok(Some(task)) => task,
        Ok(None) => return (StatusCode::NOT_FOUND, "タスクが見つかりません").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };

    let Some(cancel) = state.task_runtime.try_start(&id) else {
        return (StatusCode::CONFLICT, "このタスクは既に実行中です").into_response();
    };

    if let Err(e) = task_runner::spawn_run(&state, user.id.clone(), task, RunKind::Full, cancel, |_| {}).await {
        state.task_runtime.finish(&id);
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }

    StatusCode::ACCEPTED.into_response()
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RetryItemRequest {
    /// 直近実行の失敗項目(`lastFailedItems`)のURL。
    pub url: String,
}

/// 直近実行で失敗した項目1件だけを単独で再実行する。`run`と同じNDJSON
/// ストリームを返すが、完了時は失敗項目一覧・件数だけを更新し、最終実行時刻や
/// 他の項目には触れない。実行中フラグはタスクと共有なので、タスク全体の実行中は
/// 409になる。
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/retry-item",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    request_body = RetryItemRequest,
    responses(
        (status = 200, description = "NDJSONストリーム。1行ごとにDownloadEventのJSON", content_type = "application/x-ndjson", body = DownloadEvent),
        (status = 400, description = "指定URLが直近実行の失敗項目にありません"),
        (status = 404, description = "見つかりません"),
        (status = 409, description = "既に実行中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn retry_item(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<RetryItemRequest>,
) -> Response {
    let task = match tasks::get(&state.db, &user.id, &id).await {
        Ok(Some(task)) => task,
        Ok(None) => return (StatusCode::NOT_FOUND, "タスクが見つかりません").into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    // 任意URLを実行させない(SSRF等の防止): 失敗項目として記録済みのURLに限る。
    if !task.last_failed_items.iter().any(|i| i.url == req.url) {
        return (StatusCode::BAD_REQUEST, "指定のURLは直近実行の失敗項目にありません").into_response();
    }

    let Some(cancel) = state.task_runtime.try_start(&id) else {
        return (StatusCode::CONFLICT, "このタスクは既に実行中です").into_response();
    };

    let (client_tx, client_rx) = mpsc::unbounded_channel::<DownloadEvent>();
    let spawned = task_runner::spawn_run(
        &state,
        user.id.clone(),
        task,
        RunKind::RetryItem { url: req.url },
        cancel,
        move |event| {
            let _ = client_tx.send(event);
        },
    )
    .await;

    if let Err(e) = spawned {
        state.task_runtime.finish(&id);
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }

    let stream = UnboundedReceiverStream::new(client_rx).map(|event| {
        let mut line = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
        line.push('\n');
        Ok::<_, std::io::Error>(line)
    });

    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(Body::from_stream(stream))
        .expect("valid response")
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunOnceRequest {
    /// クライアント側で生成したID。保存しない一度きりの実行だが、
    /// `TaskRuntime`(実行中フラグ・進捗)はタスクIDをキーにした
    /// ただのインメモリMapなので、ここだけ好きな文字列を使ってよい。
    pub id: String,
    pub url: String,
    pub output_dir: String,
    #[serde(default)]
    pub force: bool,
    #[serde(default)]
    pub download_external_links: bool,
}

/// 保存せずにURLを1回だけ実行する(旧スクレイプ画面の代替)。`run`と同じ
/// NDJSONストリームを返すが、`tasks`テーブルには何も残らない
/// (`task_runner::spawn_run`はDB行を読み書きする際にIDが見つからなくても
/// 無害にno-opする設計になっている)。
#[utoipa::path(
    post,
    path = "/api/tasks/run-once",
    tag = "tasks",
    request_body = RunOnceRequest,
    responses(
        (status = 200, description = "NDJSONストリーム。1行ごとにDownloadEventのJSON(保存はしない)", content_type = "application/x-ndjson", body = DownloadEvent),
        (status = 400, description = "URLが不正/危険です"),
        (status = 409, description = "既に実行中です"),
        (status = 429, description = "このユーザーの同時実行数上限を超えています"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn run_once(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<RunOnceRequest>,
) -> Response {
    if let Err(e) = url_safety::validate_public_url(&req.url).await {
        return (StatusCode::BAD_REQUEST, e).into_response();
    }

    // `run_once`のIDはクライアントが自由な文字列を選べる(=連打すれば
    // 無制限に増やせる)ため、ワーカーのコマンドキュー(無制限のチャネル)や
    // `TaskRuntime`のMapが際限なく肥大しないよう、ユーザーごとの同時実行数
    // に上限を設ける。
    const MAX_CONCURRENT_RUN_ONCE_PER_USER: usize = 4;
    if state.task_runtime.count_running_once_for_user(&user.id) >= MAX_CONCURRENT_RUN_ONCE_PER_USER {
        return (
            StatusCode::TOO_MANY_REQUESTS,
            format!("同時に実行できる「URLを直接実行」の数({MAX_CONCURRENT_RUN_ONCE_PER_USER}件)を超えています。いずれかの完了を待ってから再試行してください"),
        )
            .into_response();
    }

    // `req.id`はクライアント(ブラウザ)が自由に決めた文字列で、`TaskRuntime`は
    // 全ユーザー共有のグローバルなMapなので、そのまま使うと他人の保存済み
    // タスクIDや他人のrun_once実行のIDを故意に指定して、そのスロットを
    // 占有(=本来の持ち主の実行を409でブロック)できてしまう。ユーザーIDを
    // 名前空間として前置し、他ユーザーの領域と絶対に衝突しないようにする。
    let id = format!("once:{}:{}", user.id, req.id);
    let task = ScrapeTask {
        id: id.clone(),
        name: req.url.clone(),
        url: req.url,
        output_dir: req.output_dir,
        force: req.force,
        enabled: true,
        auto_run: false,
        // 一回限りの実行では繰り返し呼ぶ前提が無いため対象外
        // (保存済みタスクの「一覧の巡回を差分のみにする」オプションのみ)。
        skip_known_listing: false,
        // ページキャッシュも次回実行があってこそ意味を持つ最適化なので、
        // 保存しない一回実行では常に無効にする。
        use_page_cache: false,
        download_external_links: req.download_external_links,
        interval_minutes: 60,
        last_run_at: None,
        last_result: None,
        last_succeeded: None,
        last_failed: None,
        last_skipped: None,
        last_failed_items: Vec::new(),
        last_unavailable: None,
        last_unavailable_items: Vec::new(),
        created_at: 0,
    };

    let Some(cancel) = state.task_runtime.try_start(&id) else {
        return (StatusCode::CONFLICT, "既に実行中です").into_response();
    };

    let (client_tx, client_rx) = mpsc::unbounded_channel::<DownloadEvent>();
    let spawned = task_runner::spawn_run(&state, user.id.clone(), task, RunKind::Full, cancel, move |event| {
        let _ = client_tx.send(event);
    })
    .await;

    if let Err(e) = spawned {
        state.task_runtime.finish(&id);
        return (StatusCode::INTERNAL_SERVER_ERROR, e).into_response();
    }

    let stream = UnboundedReceiverStream::new(client_rx).map(|event| {
        let mut line = serde_json::to_string(&event).unwrap_or_else(|_| "{}".to_string());
        line.push('\n');
        Ok::<_, std::io::Error>(line)
    });

    Response::builder()
        .header("content-type", "application/x-ndjson")
        .body(Body::from_stream(stream))
        .expect("valid response")
}

/// 実行中タスクの進捗スナップショットを返す。ブラウザがリロードされて
/// `POST .../run` のNDJSONストリームを失っても、これを取得すれば
/// 進捗表示を復元できる(ブラウザは同じ内容をWebSocket(`GET /api/tasks/events`)で
/// 受け取る。これは外部からAPIを使う場合のためのもの)。実行中でなければ404(=完了しているので一覧の
/// `lastRunAt`/`lastResult`を見ればよい、という合図)。
///
/// `task_runtime`はユーザーをまたいでグローバルに共有されている(タスクIDが
/// システム全体で一意なため)ので、他人のタスクIDを推測されて進捗を覗き見
/// られないよう、`TaskRuntime`を見る前に必ずDBで所有権を確認する。
#[utoipa::path(
    get,
    path = "/api/tasks/{id}/progress",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    responses(
        (status = 200, description = "実行中タスクの進捗スナップショット", body = TaskProgress),
        (status = 404, description = "実行中でない、または存在しません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn progress(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<Json<TaskProgress>, StatusCode> {
    tasks::get(&state.db, &user.id, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    state
        .task_runtime
        .get_progress(&id)
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

/// 実行中タスクに中断を要求する。フラグを立てるだけで、実際に処理が
/// 止まるのは次のアイテム境界(`worker.rs`)まで待つ必要がある(即座には
/// 止まらない)。`progress`と同様、他人のタスクIDを推測されて中断
/// させられないよう、`TaskRuntime`を見る前に必ずDBで所有権を確認する
/// (保存しない一回実行(`run_once`)はこのエンドポイントの対象外)。
#[utoipa::path(
    post,
    path = "/api/tasks/{id}/cancel",
    tag = "tasks",
    params(("id" = String, Path, description = "タスクID")),
    responses(
        (status = 204, description = "中断を要求しました(反映は次のアイテム境界まで遅れることがある)"),
        (status = 404, description = "実行中でない、または存在しません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn cancel(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    tasks::get(&state.db, &user.id, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .ok_or(StatusCode::NOT_FOUND)?;
    Ok(if state.task_runtime.request_cancel(&id) {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    })
}

#[cfg(test)]
mod tests {
    use super::{extract_html_title, proxy_usage_dtos};

    #[test]
    fn extracts_simple_title() {
        let html =
            b"<html><head><title>\xe4\xbe\x8b\xe3\x81\xae\xe3\x82\xb5\xe3\x82\xa4\xe3\x83\x88</title></head></html>";
        assert_eq!(extract_html_title(html).as_deref(), Some("例のサイト"));
    }

    #[test]
    fn is_case_insensitive_and_trims_whitespace() {
        let html = b"<HTML><TITLE>\n  Foo Bar  \n</TITLE></HTML>";
        assert_eq!(extract_html_title(html).as_deref(), Some("Foo Bar"));
    }

    #[test]
    fn decodes_common_entities() {
        let html = b"<title>Tom &amp; Jerry &mdash; &lt;fun&gt; &#39;quote&#39; &#x2764;</title>";
        assert_eq!(
            extract_html_title(html).as_deref(),
            Some("Tom & Jerry &mdash; <fun> 'quote' \u{2764}")
        );
    }

    #[test]
    fn returns_none_when_title_is_missing_or_blank() {
        assert_eq!(extract_html_title(b"<html><body>no title here</body></html>"), None);
        assert_eq!(extract_html_title(b"<title>   </title>"), None);
    }

    #[test]
    fn returns_none_when_title_tag_is_unclosed() {
        assert_eq!(extract_html_title(b"<title>oops"), None);
    }

    #[test]
    fn proxy_addresses_are_shown_only_to_users_who_can_see_the_proxy_settings() {
        let usage = |proxy: Option<&str>| fetchtrove::http::ProxyUsage {
            proxy: proxy.map(str::to_string),
            requests_total: 5,
            requests_last_minute: 2,
            bytes_total: 2048,
            bytes_last_minute: 1024,
            rate_limited: 1,
            errors: 0,
            last_used: Some(100),
            benched_secs: None,
        };
        let all = || {
            vec![
                usage(Some("http://1.2.3.4:80")),
                usage(Some("http://5.6.7.8:80")),
                usage(None),
            ]
        };
        let labels = |reveal| {
            proxy_usage_dtos(all(), reveal)
                .into_iter()
                .map(|d| d.label)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            labels(true),
            [
                Some("http://1.2.3.4:80".to_string()),
                Some("http://5.6.7.8:80".to_string()),
                None
            ]
        );
        assert_eq!(
            labels(false),
            [Some("プロキシ1".to_string()), Some("プロキシ2".to_string()), None]
        );
    }
}

/// 稼働状況画面に出す、実行中タスク1件ぶんの進捗。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RunningTaskDto {
    pub id: String,
    /// タスク名。保存しない一度きりの実行(`run_once`)は`None`。
    pub name: Option<String>,
    #[serde(flatten)]
    pub progress: TaskProgress,
}

/// 稼働状況画面に出す、タスクの出力先フォルダ1つぶんの読み込み状況。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryLoadDto {
    /// タスクに設定されている出力先(画面表示用。解決前の値)。
    pub output_dir: String,
    #[serde(flatten)]
    pub load: LibraryLoad,
}

/// 稼働状況画面に出す、プロキシ1つ(または直接の通信)の使用状況。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ProxyUsageDto {
    /// 表示名。プロキシの設定を見られる(`admin_settings`権限の)ユーザーには
    /// `http://host:port`(認証情報は伏せてある)を、それ以外には`プロキシ1`のような番号を返す。
    /// プロキシを通さない(直接の)通信なら`null`。
    pub label: Option<String>,
    /// これまでに送ったリクエストの数(リトライを含む。サーバーの起動から)。
    pub requests_total: u64,
    /// 直近1分に送ったリクエストの数。
    pub requests_last_minute: u64,
    /// これまでに受信した本文のバイト数(サーバーの起動から)。
    pub bytes_total: u64,
    /// 直近1分に受信した本文のバイト数。大きなファイルは1回のリクエストで長く
    /// 受信し続けるため、使われているかはリクエストの数ではなくこちらで分かる。
    pub bytes_last_minute: u64,
    /// 429(送信元のIPへの制限)を受けた数。
    pub rate_limited: u64,
    /// 接続・認証・ゲートウェイの失敗の数。
    pub errors: u64,
    /// 最後に送信または受信した時刻(unix秒)。
    pub last_used: Option<u64>,
    /// 失敗が続いたため選ばないようにしている場合の、残りの秒数。
    pub benched_secs: Option<u64>,
}

/// プロキシの使用状況を画面に出す形にする。`reveal`が偽なら、プロキシのアドレスを番号に置き換える。
fn proxy_usage_dtos(usage: Vec<fetchtrove::http::ProxyUsage>, reveal: bool) -> Vec<ProxyUsageDto> {
    let mut number = 0;
    usage
        .into_iter()
        .map(|u| ProxyUsageDto {
            label: u.proxy.map(|proxy| {
                number += 1;
                if reveal { proxy } else { format!("プロキシ{number}") }
            }),
            requests_total: u.requests_total,
            requests_last_minute: u.requests_last_minute,
            bytes_total: u.bytes_total,
            bytes_last_minute: u.bytes_last_minute,
            rate_limited: u.rate_limited,
            errors: u.errors,
            last_used: u.last_used,
            benched_secs: u.benched_secs,
        })
        .collect()
}

/// 稼働状況画面(`GET /api/tasks/dashboard`)の応答。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskDashboardDto {
    /// 同時に処理できるタスク数の上限(ワーカースレッドの数)。
    pub worker_count: usize,
    /// 処理中のタスク数(全ユーザー合計、上限は`worker_count`)。
    pub workers_busy: usize,
    /// 処理待ちのタスク数(全ユーザー合計)。
    pub queued_total: usize,
    /// `speedHistory`の最後の要素の時刻(unix秒)。
    pub now: u64,
    /// 自分のタスクの、直近の1秒ごとのダウンロードバイト数(古い順)。
    pub speed_history: Vec<u64>,
    /// 自分の実行中タスク(キュー待ちを含む)。
    pub running: Vec<RunningTaskDto>,
    /// 自分のタスクの出力先フォルダの読み込み状況(サーバー起動直後の
    /// 事前読み込みが終わり、すぐにスクレイピングを始められるかを見せる)。
    pub libraries: Vec<LibraryLoadDto>,
    /// プロキシごとの使用状況(全ユーザー合計。プロキシが実際に使われているかを見せる)。
    /// プロキシを設定していなければ、直接の通信1件だけ。
    pub proxies: Vec<ProxyUsageDto>,
}

/// 稼働状況画面向けに、ワーカーの使用状況・ダウンロード速度の推移・実行中
/// タスクの進捗をまとめて返す。ワーカーは全ユーザーで共有しているため件数
/// だけは全体の値を返すが、タスクの中身と速度は自分の分に限る。
#[utoipa::path(
    get,
    path = "/api/tasks/dashboard",
    tag = "tasks",
    responses((status = 200, description = "タスクの稼働状況", body = TaskDashboardDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn dashboard(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
) -> Result<Json<TaskDashboardDto>, StatusCode> {
    build_dashboard(&state, &user)
        .await
        .map(Json)
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)
}

/// [`dashboard`]の応答を組み立てる。タスクの進捗のWebSocket
/// (`handlers/task_events.rs`)からも、同じ内容を定期的に送るのに使う。
pub async fn build_dashboard(state: &AppState, user: &AuthUser) -> Result<TaskDashboardDto, sea_orm::DbErr> {
    let user_tasks = tasks::list(&state.db, &user.id).await?;
    // 同じフォルダを指す出力先(`output`と`./output`等)は1つにまとめる。
    let mut seen_dirs = std::collections::HashSet::new();
    let libraries: Vec<LibraryLoadDto> = user_tasks
        .iter()
        .filter_map(|t| {
            let dir = state.library_roots.resolve(&t.output_dir).ok()?;
            seen_dirs.insert(dir.clone()).then(|| LibraryLoadDto {
                output_dir: t.output_dir.clone(),
                load: state.downloader_registry.load_status(&dir),
            })
        })
        .collect();
    let names: std::collections::HashMap<String, String> = user_tasks.into_iter().map(|t| (t.id, t.name)).collect();
    let all = state.task_runtime.all_progress();
    let queued_total = all.iter().filter(|(_, p)| p.queued).count();
    let worker_count = crate::worker::worker_count();
    let workers_busy = (all.len() - queued_total).min(worker_count);
    let once_prefix = format!("once:{}:", user.id);
    let mut running: Vec<RunningTaskDto> = all
        .into_iter()
        .filter_map(|(id, progress)| {
            let name = match names.get(&id) {
                Some(name) => Some(name.clone()),
                None if id.starts_with(&once_prefix) => None,
                None => return None,
            };
            Some(RunningTaskDto { id, name, progress })
        })
        .collect();
    running.sort_by(|a, b| {
        a.progress
            .started_at
            .cmp(&b.progress.started_at)
            .then_with(|| a.id.cmp(&b.id))
    });
    let now = crate::task_runtime::now_unix();
    Ok(TaskDashboardDto {
        worker_count,
        workers_busy,
        queued_total,
        now,
        speed_history: state.task_runtime.speed_history(&user.id, now),
        running,
        libraries,
        proxies: proxy_usage_dtos(
            state.plugin_manager.proxy_usage(),
            user.has_permission(crate::permissions::Permission::AdminSettings),
        ),
    })
}
