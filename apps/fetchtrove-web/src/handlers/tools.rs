//! 外部ツール(yt-dlp・ffmpeg)の状態確認・自動導入・削除API。サーバー上で
//! 実行ファイルを入れ替える操作なので、[`crate::auth::AdminSettingsAccess`]で
//! ガードする(`admin_settings`権限が無ければ403。`is_admin=true`のユーザーは
//! 常に許可)。導入はバックグラウンドで行い、進捗は`GET /api/admin/tools`を
//! ポーリングして追う([`crate::tools_runtime`]参照)。

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use fetchtrove::tools::{self, Tool, ToolSource};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::AdminSettingsAccess;
use crate::logging;
use crate::state::AppState;
use crate::tools_runtime::ToolJob;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolStatusDto {
    /// `yt-dlp`/`ffmpeg`。
    pub id: String,
    /// 実行ファイルが見つかり、起動してバージョンを取得できたか。
    pub installed: bool,
    pub version: Option<String>,
    /// 見つかったが起動できない場合などの理由。
    pub error: Option<String>,
    pub path: Option<String>,
    /// `env`(環境変数で指定)/`managed`(自動導入)。見つからなければ`null`。
    pub source: Option<String>,
    /// 場所を指定できる環境変数の名前。
    pub env_var: String,
    /// この環境で自動導入に対応しているか(環境変数で指定されている場合は、
    /// そちらが優先されるため`false`)。
    pub auto_install: bool,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolsDto {
    pub tools: Vec<ToolStatusDto>,
    /// 直近の導入ジョブ(実行中または完了後の最終状態)。
    pub job: Option<ToolJob>,
    pub settings: YtDlpSettingsDto,
}

/// yt-dlpでの取得の設定。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct YtDlpSettingsDto {
    /// 画質の上限(縦のピクセル数)。`null`なら上限なし(最高画質)。
    pub max_height: Option<u32>,
    /// ログイン用のcookies.txtが登録されているか(内容自体は返さない)。
    pub has_cookies: bool,
}

/// 画質の上限として選べる値(縦のピクセル数)。
pub const MAX_HEIGHT_CHOICES: [u32; 6] = [2160, 1440, 1080, 720, 480, 360];

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateYtDlpSettingsRequest {
    /// 画質の上限(`2160`/`1440`/`1080`/`720`/`480`/`360`)。`null`なら上限なし。
    pub max_height: Option<u32>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PutCookiesRequest {
    /// cookies.txt(Netscape形式)の内容。
    pub content: String,
}

/// 登録できるcookies.txtの大きさの上限。
const MAX_COOKIES_BYTES: usize = 1024 * 1024;

fn parse_tool(id: &str) -> Result<Tool, (StatusCode, String)> {
    Tool::parse(id).ok_or_else(|| (StatusCode::NOT_FOUND, format!("不明なツールです: {id}")))
}

/// 各ツールの状態と、直近の導入ジョブを返す。
#[utoipa::path(
    get,
    path = "/api/admin/tools",
    tag = "admin-tools",
    responses((status = 200, description = "外部ツールの状態", body = ToolsDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(_admin: AdminSettingsAccess, State(state): State<AppState>) -> Json<ToolsDto> {
    let runtime = state.tools.clone();
    // バージョン確認は実行ファイルの起動を伴うため、ブロッキングスレッドで行う。
    let tools = tokio::task::spawn_blocking(move || {
        Tool::ALL
            .into_iter()
            .map(|tool| {
                let location = tools::locate(runtime.dir(), tool);
                let version = location.as_ref().map(|loc| runtime.version(tool, loc));
                let from_env = location.as_ref().is_some_and(|l| l.source == ToolSource::Env);
                ToolStatusDto {
                    id: tool.id().to_string(),
                    installed: matches!(version, Some(Ok(_))),
                    version: version.clone().and_then(Result::ok),
                    error: version.and_then(Result::err),
                    path: location.as_ref().map(|l| l.path.display().to_string()),
                    source: location.as_ref().map(|l| {
                        match l.source {
                            ToolSource::Env => "env",
                            ToolSource::Managed => "managed",
                        }
                        .to_string()
                    }),
                    env_var: tool.env_var().to_string(),
                    auto_install: !from_env && tools::current_assets(tool).is_some(),
                }
            })
            .collect()
    })
    .await
    .unwrap_or_default();

    let max_height = crate::app_settings::get_ytdlp_max_height(&state.db)
        .await
        .unwrap_or_default();
    Json(ToolsDto {
        tools,
        job: state.tools.job(),
        settings: YtDlpSettingsDto {
            max_height,
            has_cookies: tools::cookies_path(state.tools.dir()).is_file(),
        },
    })
}

/// yt-dlpでの取得の設定(画質の上限)を変更する。次の取得から反映される。
#[utoipa::path(
    put,
    path = "/api/admin/tools/settings",
    tag = "admin-tools",
    request_body = UpdateYtDlpSettingsRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "選べない値です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_settings(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<UpdateYtDlpSettingsRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    if let Some(height) = req.max_height
        && !MAX_HEIGHT_CHOICES.contains(&height)
    {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("画質の上限は{MAX_HEIGHT_CHOICES:?}のいずれか(または上限なし)にしてください: {height}"),
        ));
    }
    crate::app_settings::set_ytdlp_max_height(&state.db, req.max_height)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.plugin_manager.set_yt_dlp_max_height(req.max_height);
    Ok(StatusCode::NO_CONTENT)
}

/// ログインが必要な動画のために、yt-dlpへ渡すcookies.txtを登録する(上書き)。
/// 認証情報そのものなので、所有者だけが読める権限で保存し、APIからは返さない。
#[utoipa::path(
    put,
    path = "/api/admin/tools/cookies",
    tag = "admin-tools",
    request_body = PutCookiesRequest,
    responses(
        (status = 204, description = "登録しました"),
        (status = 400, description = "cookies.txt(Netscape形式)ではありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn put_cookies(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<PutCookiesRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    if req.content.len() > MAX_COOKIES_BYTES {
        return Err((
            StatusCode::BAD_REQUEST,
            "cookies.txtが大きすぎます(1MBまで)".to_string(),
        ));
    }
    if !tools::looks_like_cookies_txt(&req.content) {
        return Err((
            StatusCode::BAD_REQUEST,
            "cookies.txt(Netscape形式。ブラウザ拡張の「Get cookies.txt」等で書き出したもの)を指定してください"
                .to_string(),
        ));
    }
    let dir = state.tools.dir().to_path_buf();
    tokio::task::spawn_blocking(move || -> std::io::Result<()> {
        crate::secure_fs::create_private_dir_all(&dir)?;
        crate::secure_fs::write_private(&tools::cookies_path(&dir), req.content)
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("cookies.txtを保存できません: {e}"),
        )
    })?;
    logging::log("yt-dlp用のcookies.txtを登録しました");
    Ok(StatusCode::NO_CONTENT)
}

/// 登録したcookies.txtを削除する。
#[utoipa::path(
    delete,
    path = "/api/admin/tools/cookies",
    tag = "admin-tools",
    responses((status = 204, description = "削除しました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete_cookies(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
) -> Result<StatusCode, (StatusCode, String)> {
    let path = tools::cookies_path(state.tools.dir());
    match tokio::task::spawn_blocking(move || std::fs::remove_file(path)).await {
        Ok(Ok(())) => logging::log("yt-dlp用のcookies.txtを削除しました"),
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {}
        Ok(Err(e)) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
        Err(e) => return Err((StatusCode::INTERNAL_SERVER_ERROR, e.to_string())),
    }
    Ok(StatusCode::NO_CONTENT)
}

/// 最新版の自動導入(導入済みなら更新)をバックグラウンドで開始する。
#[utoipa::path(
    post,
    path = "/api/admin/tools/{id}/install",
    tag = "admin-tools",
    params(("id" = String, Path, description = "`yt-dlp`または`ffmpeg`")),
    responses(
        (status = 202, description = "導入を開始しました"),
        (status = 400, description = "この環境では自動導入できません"),
        (status = 404, description = "不明なツールです"),
        (status = 409, description = "別の導入処理が実行中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn install(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    let tool = parse_tool(&id)?;
    if std::env::var_os(tool.env_var()).is_some_and(|v| !v.is_empty()) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "環境変数{}で場所が指定されているため、自動導入は使えません",
                tool.env_var()
            ),
        ));
    }
    let assets = tools::current_assets(tool).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            format!(
                "この環境({}/{})向けの{}は自動導入に対応していません。手動で導入し、環境変数{}で場所を指定してください",
                std::env::consts::OS,
                std::env::consts::ARCH,
                tool.id(),
                tool.env_var()
            ),
        )
    })?;
    if !state.tools.try_start(tool) {
        return Err((StatusCode::CONFLICT, "別の導入処理が実行中です".to_string()));
    }

    let runtime = state.tools.clone();
    let fetcher = state.plugin_manager.fetcher().clone();
    // 導入はダウンロード・展開・起動確認を含む長い同期処理なので、専用のスレッドで行う。
    std::thread::spawn(move || {
        let urls: Vec<_> = assets.iter().map(|a| a.url.as_str()).collect();
        logging::log(&format!("{}の自動導入を開始します: {}", tool.id(), urls.join(", ")));
        let result = tools::install(&fetcher, runtime.dir(), tool, &assets, &|| false, &|p| {
            runtime.update(p)
        })
        .map_err(|e| format!("{e:#}"));
        match &result {
            Ok(version) => logging::log(&format!("{} {version} を導入しました", tool.id())),
            Err(e) => logging::log(&format!("{}の自動導入に失敗しました: {e}", tool.id())),
        }
        runtime.finish(result);
    });
    Ok(StatusCode::ACCEPTED)
}

/// 自動導入したツールを削除する(環境変数で指定したものには触れない)。
#[utoipa::path(
    delete,
    path = "/api/admin/tools/{id}",
    tag = "admin-tools",
    params(("id" = String, Path, description = "`yt-dlp`または`ffmpeg`")),
    responses(
        (status = 204, description = "削除しました"),
        (status = 404, description = "不明なツールです"),
        (status = 409, description = "導入処理が実行中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn uninstall(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    let tool = parse_tool(&id)?;
    if state.tools.is_running() {
        return Err((StatusCode::CONFLICT, "導入処理が実行中です".to_string()));
    }
    let dir = state.tools.dir().to_path_buf();
    tokio::task::spawn_blocking(move || tools::uninstall(&dir, tool))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    logging::log(&format!("{}を削除しました", tool.id()));
    Ok(StatusCode::NO_CONTENT)
}
