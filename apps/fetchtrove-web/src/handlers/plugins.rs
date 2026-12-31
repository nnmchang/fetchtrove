//! ロード済みプラグインの一覧と、保存先フォルダのテンプレート(全体の既定値と、
//! プラグインごとの上書き)・一覧で作品をフォルダにまとめる方法・プラグインの導入と
//! 削除のAPI。サーバーの動作を変える操作なので、[`crate::auth::AdminSettingsAccess`]で
//! ガードする。

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use fetchtrove::folder_template;
use fetchtrove::plugin_manager::{InstallError, InstallRecord};
use fetchtrove::plugin_source;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::AdminSettingsAccess;
use crate::plugin_settings::LibraryGroupingSetting;
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginDto {
    /// プラグインの識別名。
    pub name: String,
    /// 対応するドメインのパターン一覧。
    pub domains: Vec<String>,
    /// 保存先フォルダのテンプレート。`null`なら既定値を使う。
    pub folder_template: Option<String>,
    /// プラグインが宣言したクリエイターのページのパスのパターン(`/*/user/*`)。
    /// `null`ならクリエイター別にはまとめられない。
    pub creator_page: Option<String>,
    /// 一覧で作品をフォルダにまとめる方法。`null`ならプラグインの宣言に従う
    /// (`creatorPage`があればクリエイター別、無ければまとめない)。
    pub library_grouping: Option<LibraryGroupingSetting>,
    /// 画面から導入したものか(`false`なら本体に同梱。同梱のものは削除できない)。
    pub installed: bool,
    /// 導入元のGitHubリポジトリ(`owner/name`)。同梱のもの・ファイルから追加したものは`null`。
    pub repo: Option<String>,
    /// 導入した版(リリースのタグ)。
    pub version: Option<String>,
    /// 導入元のリリースでのファイル名(分かる場合)。更新するときに`asset`へ渡す。
    pub asset: Option<String>,
}

/// 読み込めなかったプラグイン。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginLoadErrorDto {
    pub path: String,
    pub message: String,
    /// 画面から導入したものなら、その名前(`DELETE /api/admin/plugins/{name}`で削除できる)。
    pub installed_name: Option<String>,
    /// 導入元のGitHubリポジトリ(分かる場合)。
    pub repo: Option<String>,
    /// 導入元のリリースでのファイル名(分かる場合)。
    pub asset: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstallPluginRequest {
    /// GitHubのリポジトリ(`owner/name`か、ページのURL)。最新のリリースの`.wasm`を導入する。
    pub repo: String,
    /// 導入する`.wasm`のファイル名。リリースに1つしか無ければ省略できる。
    #[serde(default)]
    pub asset: Option<String>,
    /// 別の導入元の同じ名前のプラグインがあっても置き換える。
    #[serde(default)]
    pub replace: bool,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct UploadPluginQuery {
    /// 別の導入元の同じ名前のプラグインがあっても置き換える。
    #[serde(default)]
    pub replace: bool,
}

#[derive(Deserialize, utoipa::IntoParams)]
#[into_params(parameter_in = Query)]
pub struct PluginReleaseQuery {
    /// GitHubのリポジトリ(`owner/name`か、ページのURL)。
    pub repo: String,
}

/// リポジトリの最新のリリースと、そこから導入できるもの。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginReleaseDto {
    /// リリースのタグ。
    pub version: String,
    /// 添付された`.wasm`のファイル名(1つ以上)。
    pub assets: Vec<String>,
}

/// 導入したプラグイン。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct InstalledPluginDto {
    pub name: String,
    pub version: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateGithubTokenRequest {
    /// GitHubのアクセストークン。`null`・空文字なら削除する。
    pub token: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FolderTemplateVariableDto {
    /// テンプレートには`{name}`と書く。
    pub name: String,
    pub description: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PluginsDto {
    pub plugins: Vec<PluginDto>,
    /// 保存先フォルダのテンプレートの既定値(プラグインに設定が無いときに使う)。
    pub default_folder_template: String,
    /// 既定値を画面から変更していないときの値。
    pub builtin_folder_template: String,
    /// テンプレートに書ける変数。
    pub folder_template_variables: Vec<FolderTemplateVariableDto>,
    pub load_errors: Vec<PluginLoadErrorDto>,
    /// GitHubのアクセストークンが登録されているか(トークン自体は返さない)。
    pub has_github_token: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdatePluginSettingsRequest {
    /// 保存先フォルダのテンプレート(例: `<domain>/{kind}/{author}`)。`null`・空文字なら
    /// 既定値を使う。
    pub folder_template: Option<String>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateLibraryGroupingRequest {
    /// 一覧で作品をフォルダにまとめる方法。`null`ならプラグインの宣言に従う。
    pub library_grouping: Option<LibraryGroupingSetting>,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateDefaultFolderTemplateRequest {
    /// 保存先フォルダのテンプレートの既定値。`null`なら組み込みの既定値に戻す。
    /// 空文字は「出力先の直下に保存する」を表す。
    pub folder_template: Option<String>,
}

/// ロード済みプラグインと、それぞれの設定を返す。
#[utoipa::path(
    get,
    path = "/api/admin/plugins",
    tag = "admin-plugins",
    responses((status = 200, description = "プラグインの一覧", body = PluginsDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
) -> Result<Json<PluginsDto>, (StatusCode, String)> {
    let mut templates = crate::plugin_settings::folder_templates(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut groupings = crate::plugin_settings::library_groupings(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let mut plugins: Vec<PluginDto> = state
        .plugin_manager
        .loaded()
        .iter()
        .map(|plugin| {
            let name = plugin.name();
            let record = plugin.installed();
            PluginDto {
                name: name.to_string(),
                domains: plugin.domains().to_vec(),
                folder_template: templates.remove(name),
                creator_page: plugin.creator_page().map(str::to_string),
                library_grouping: groupings.remove(name),
                installed: record.is_some(),
                repo: record.and_then(|r| r.repo.clone()),
                version: record.and_then(|r| r.version.clone()),
                asset: record.and_then(|r| r.asset.clone()),
            }
        })
        .collect();
    plugins.sort_by(|a, b| a.name.cmp(&b.name));
    let default_folder_template = crate::app_settings::get_default_folder_template(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .unwrap_or_else(|| folder_template::DEFAULT.to_string());
    let has_github_token = crate::app_settings::get_github_token(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .is_some();
    let load_errors = state
        .plugin_manager
        .load_errors()
        .into_iter()
        .map(|error| {
            let (installed_name, record) = error.installed.unzip();
            let record = record.unwrap_or_default();
            PluginLoadErrorDto {
                path: error.path.display().to_string(),
                message: error.message,
                installed_name,
                repo: record.repo,
                asset: record.asset,
            }
        })
        .collect();
    Ok(Json(PluginsDto {
        load_errors,
        has_github_token,
        plugins,
        default_folder_template,
        builtin_folder_template: folder_template::DEFAULT.to_string(),
        folder_template_variables: folder_template::VARIABLES
            .iter()
            .map(|(name, description)| FolderTemplateVariableDto {
                name: name.to_string(),
                description: description.to_string(),
            })
            .collect(),
    }))
}

/// プラグインの設定を変更する。次にダウンロードする作品から反映される
/// (保存済みの作品は移動しない)。
#[utoipa::path(
    put,
    path = "/api/admin/plugins/{name}",
    tag = "admin-plugins",
    params(("name" = String, Path, description = "プラグインの識別名")),
    request_body = UpdatePluginSettingsRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "テンプレートが正しくありません"),
        (status = 404, description = "そのプラグインはロードされていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<UpdatePluginSettingsRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let template = req
        .folder_template
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty());
    if let Some(template) = &template {
        folder_template::validate(template).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    }
    if state.plugin_manager.find_by_name(&name).is_none() {
        return Err((StatusCode::NOT_FOUND, format!("不明なプラグインです: {name}")));
    }
    crate::plugin_settings::set_folder_template(&state.db, &name, template.clone())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.plugin_manager.set_folder_template(&name, template);
    Ok(StatusCode::NO_CONTENT)
}

/// 一覧で作品をフォルダにまとめる方法を変更する。次に一覧を表示したときから反映される。
#[utoipa::path(
    put,
    path = "/api/admin/plugins/{name}/library-grouping",
    tag = "admin-plugins",
    params(("name" = String, Path, description = "プラグインの識別名")),
    request_body = UpdateLibraryGroupingRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "クリエイターのページを宣言していないプラグインです"),
        (status = 404, description = "そのプラグインはロードされていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_library_grouping(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Path(name): Path<String>,
    Json(req): Json<UpdateLibraryGroupingRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let Some(plugin) = state.plugin_manager.find_by_name(&name) else {
        return Err((StatusCode::NOT_FOUND, format!("不明なプラグインです: {name}")));
    };
    if req.library_grouping == Some(LibraryGroupingSetting::Creator) && plugin.creator_page().is_none() {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("{name}はクリエイターのページを宣言していないため、クリエイター別にはまとめられません"),
        ));
    }
    crate::plugin_settings::set_library_grouping(&state.db, &name, req.library_grouping)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 保存先フォルダのテンプレートの既定値を変更する。次にダウンロードする作品から
/// 反映される(保存済みの作品は移動しない)。
#[utoipa::path(
    put,
    path = "/api/admin/folder-template",
    tag = "admin-plugins",
    request_body = UpdateDefaultFolderTemplateRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "テンプレートが正しくありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_default_folder_template(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<UpdateDefaultFolderTemplateRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let template = req.folder_template.map(|t| t.trim().to_string());
    if let Some(template) = &template {
        folder_template::validate(template).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    }
    crate::app_settings::set_default_folder_template(&state.db, template.clone())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state.plugin_manager.set_default_folder_template(template);
    Ok(StatusCode::NO_CONTENT)
}

/// GitHubのAPIの接続先。環境変数`FETCHTROVE_GITHUB_API_BASE`で差し替えられる
/// (テスト用のモックサーバーへ向けるため)。
fn github_api_base() -> String {
    std::env::var("FETCHTROVE_GITHUB_API_BASE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| plugin_source::GITHUB_API.to_string())
}

/// 導入の処理(通信・コンパイルを伴う)を、ブロッキング用スレッドで行う。
async fn install_with(
    state: &AppState,
    replace: bool,
    source: impl FnOnce(&AppState) -> Result<(Vec<u8>, InstallRecord), (StatusCode, String)> + Send + 'static,
) -> Result<Json<InstalledPluginDto>, (StatusCode, String)> {
    let state = state.clone();
    let result = tokio::task::spawn_blocking(move || {
        let (wasm, record) = source(&state)?;
        let plugin = state.plugin_manager.install(&wasm, record, replace).map_err(|e| {
            let status = match e {
                InstallError::Conflict(_) => StatusCode::CONFLICT,
                InstallError::Invalid(_) => StatusCode::BAD_REQUEST,
                InstallError::Io(_) => StatusCode::INTERNAL_SERVER_ERROR,
            };
            (status, e.to_string())
        })?;
        let record = plugin.installed();
        let version = record.and_then(|r| r.version.clone());
        crate::logging::log(&format!(
            "プラグイン「{}」{}を導入しました(導入元: {})",
            plugin.name(),
            version.as_deref().unwrap_or(""),
            record.and_then(|r| r.repo.as_deref()).unwrap_or("ファイル")
        ));
        Ok(InstalledPluginDto {
            name: plugin.name().to_string(),
            version,
        })
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    if let Err((_, message)) = &result {
        crate::logging::log(&format!("プラグインを導入できませんでした: {message}"));
    }
    result.map(Json)
}

fn parse_repo(input: &str) -> Result<String, (StatusCode, String)> {
    plugin_source::parse_repo(input).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "GitHubのリポジトリを「所有者/名前」かURLで指定してください".to_string(),
        )
    })
}

/// GitHubのリポジトリの最新のリリースから導入できるプラグイン(`.wasm`)の一覧を返す。
#[utoipa::path(
    get,
    path = "/api/admin/plugin-releases",
    tag = "admin-plugins",
    params(PluginReleaseQuery),
    responses(
        (status = 200, description = "導入できるものの一覧", body = PluginReleaseDto),
        (status = 400, description = "リポジトリの指定が正しくありません"),
        (status = 502, description = "GitHubから取得できません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn latest_release(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Query(query): Query<PluginReleaseQuery>,
) -> Result<Json<PluginReleaseDto>, (StatusCode, String)> {
    let repo = parse_repo(&query.repo)?;
    let token = crate::app_settings::get_github_token(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let release = tokio::task::spawn_blocking(move || {
        plugin_source::list_latest(
            state.plugin_manager.fetcher(),
            &github_api_base(),
            &repo,
            token.as_deref(),
        )
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
    Ok(Json(PluginReleaseDto {
        version: release.tag,
        assets: release.assets,
    }))
}

/// GitHubのリポジトリの最新のリリースから、プラグインを導入する(導入済みなら更新)。
/// 再起動無しで、次の作業から使われる。
#[utoipa::path(
    post,
    path = "/api/admin/plugin-installs",
    tag = "admin-plugins",
    request_body = InstallPluginRequest,
    responses(
        (status = 200, description = "導入しました", body = InstalledPluginDto),
        (status = 400, description = "リポジトリの指定が正しくない・プラグインとして読み込めません"),
        (status = 409, description = "別の導入元の同じ名前のプラグインがあります(`replace`で置き換えられます)"),
        (status = 502, description = "GitHubから取得できません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn install(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<InstallPluginRequest>,
) -> Result<Json<InstalledPluginDto>, (StatusCode, String)> {
    let repo = parse_repo(&req.repo)?;
    let token = crate::app_settings::get_github_token(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    install_with(&state, req.replace, move |state| {
        let fetcher = state.plugin_manager.fetcher();
        let release = plugin_source::fetch_latest(
            fetcher,
            &github_api_base(),
            &repo,
            req.asset.as_deref(),
            token.as_deref(),
        )
        .map_err(|e| (StatusCode::BAD_GATEWAY, format!("{e:#}")))?;
        let record = InstallRecord {
            repo: Some(repo),
            version: Some(release.tag),
            asset: Some(release.asset),
        };
        Ok((release.wasm, record))
    })
    .await
}

/// `.wasm`ファイルからプラグインを追加する。再起動無しで、次の作業から使われる。
#[utoipa::path(
    post,
    path = "/api/admin/plugin-uploads",
    tag = "admin-plugins",
    params(UploadPluginQuery),
    request_body(content = Vec<u8>, content_type = "application/wasm", description = "`.wasm`の内容"),
    responses(
        (status = 200, description = "追加しました", body = InstalledPluginDto),
        (status = 400, description = "プラグインとして読み込めません"),
        (status = 409, description = "別の導入元の同じ名前のプラグインがあります(`replace`で置き換えられます)"),
        (status = 413, description = "ファイルが大きすぎます"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn upload(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Query(query): Query<UploadPluginQuery>,
    body: Bytes,
) -> Result<Json<InstalledPluginDto>, (StatusCode, String)> {
    install_with(&state, query.replace, move |_| {
        Ok((body.to_vec(), InstallRecord::default()))
    })
    .await
}

/// 画面から導入したプラグインを削除する(保存先などの設定は、入れ直したときのために残す)。
/// 同じ名前の同梱のプラグインがあれば、それに戻る。
#[utoipa::path(
    delete,
    path = "/api/admin/plugins/{name}",
    tag = "admin-plugins",
    params(("name" = String, Path, description = "プラグインの識別名")),
    responses(
        (status = 204, description = "削除しました"),
        (status = 404, description = "画面から導入したプラグインではありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn uninstall(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Path(name): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    let manager = state.plugin_manager.clone();
    let target = name.clone();
    let removed = tokio::task::spawn_blocking(move || manager.uninstall(&target))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, format!("{e:#}")))?;
    if !removed {
        return Err((
            StatusCode::NOT_FOUND,
            format!("画面から導入したプラグインではありません: {name}"),
        ));
    }
    crate::logging::log(&format!("プラグイン「{name}」を削除しました"));
    Ok(StatusCode::NO_CONTENT)
}

/// 非公開のリポジトリからプラグインを導入するための、GitHubのアクセストークンを登録・削除する。
#[utoipa::path(
    put,
    path = "/api/admin/plugin-github-token",
    tag = "admin-plugins",
    request_body = UpdateGithubTokenRequest,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "トークンに使えない文字が含まれています"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_github_token(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<UpdateGithubTokenRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let token = req.token.map(|t| t.trim().to_string()).filter(|t| !t.is_empty());
    if token.as_ref().is_some_and(|t| !t.chars().all(|c| c.is_ascii_graphic())) {
        return Err((
            StatusCode::BAD_REQUEST,
            "トークンに使えない文字が含まれています".to_string(),
        ));
    }
    crate::app_settings::set_github_token(&state.db, token)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}
