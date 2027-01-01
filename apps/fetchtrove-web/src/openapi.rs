//! Swagger UI(`/swagger-ui`)から参照できるOpenAPI仕様の定義。実際の
//! ルーティングはこれを見ておらず(`main.rs`の`Router`定義が正、ここは
//! あくまでドキュメント)、パスがずれた場合は`cargo test`等では検出
//! できないので、エンドポイントを追加/変更したら必ずここも合わせて直す。
//!
//! ダウンロード/タスク実行のNDJSONストリーム、サムネイル/ページ画像の
//! バイナリ応答は標準的なJSON Schemaで正確には表現できないため、
//! `content_type`とおおまかな`body`型(該当行1件分の形)をコメント代わりに
//! 添えるだけの割り切った記述にしている。

use utoipa::openapi::security::{ApiKey, ApiKeyValue, HttpAuthScheme, HttpBuilder, SecurityScheme};
use utoipa::{Modify, OpenApi};

use crate::api_tokens::ApiToken;
use crate::blocked_urls::BlockedUrl;
use crate::excluded_urls::ExcludedUrl;
use crate::external_downloads::DownloadStatus;
use crate::favorites::SearchFavorite;
use crate::handlers::account::{ChangePasswordRequest, CreateApiTokenRequest, CreateApiTokenResponse, SetThemeRequest};
use crate::handlers::admin_library::RescanRequest;
use crate::handlers::admin_users::{CreateUserRequest, ResetPasswordRequest, SetAdminRequest, SetPermissionsRequest};
use crate::handlers::app_settings::{
    AppSettingsDto, DebridDto, ProxyDto, UpdateAppSettingsRequest, UpdateDebridRequest, UpdateProxyRequest,
    UpdateWebshareRequest, WebshareDto,
};
use crate::handlers::attachments::{AttachmentDto, AttachmentsDto};
use crate::handlers::auth::{ImpersonatorInfo, LoginRequest, MeResponse};
use crate::handlers::domain_settings::{DomainRuleDto, DomainSettingsDto};
use crate::handlers::excluded_urls::ExcludeUrlRequest;
use crate::handlers::external_links::{
    DownloadExternalLinkRequest, DownloadExternalLinksRequest, DownloadExternalLinksResponse,
    DownloadWorksExternalLinksRequest, DownloadWorksExternalLinksResponse, ExternalLinkDto, ExternalLinksDto,
    ExternalMediaDto, PendingExternalLinkDto, PendingExternalLinksDto,
};
use crate::handlers::folders::{
    CreateFolderRequest, ExistingFolderDto, FolderDto, MoveResultDto, MoveResultsDto, MoveWorksRequest,
    RenameFolderRequest,
};
use crate::handlers::imports::{ImportWorkForm, ImportWorkRequest, ImportedWorkDto};
use crate::handlers::invites::{CreateInviteRequest, Invite};
use crate::handlers::library::{
    CreateFavoriteRequest, LibraryFacetsDto, LibraryFolderDto, LibraryGroupDto, LibraryGroupingDto,
    LibraryGroupsResponse, LibraryListResponse, NameCountDto, SetRatingRequest, SourceGroupDto, UpdateFavoriteRequest,
    WorkEntryDto,
};
use crate::handlers::plugins::{
    FolderTemplateVariableDto, InstallPluginRequest, InstalledPluginDto, PluginDto, PluginLoadErrorDto,
    PluginReleaseDto, PluginsDto, UpdateDefaultFolderTemplateRequest, UpdateGithubTokenRequest,
    UpdateLibraryGroupingRequest, UpdatePluginSettingsRequest,
};
use crate::handlers::series::{
    LookupSeriesRequest, SeriesDto, SetSeriesRequest, SetSeriesResultDto, SetSeriesResultsDto, SetSeriesWork,
    WorkSeriesDto,
};
use crate::handlers::setup::{CompleteSetupRequest, SetupInfoResponse};
use crate::handlers::sso::{
    AccountSsoDto, SsoInfoDto, SsoSettingsDto, StartSsoRequest, StartSsoResponse, UpdateSsoSettingsRequest,
};
use crate::handlers::tasks::{
    BulkCreateResult, BulkCreateTasksRequest, BulkCreateTasksResponse, BulkTaskItem, CreateTaskRequest,
    FetchTitleResponse, LibraryLoadDto, ProxyUsageDto, RetryItemRequest, RunOnceRequest, RunningTaskDto,
    TaskDashboardDto, TaskDto, TaskOptions,
};
use crate::handlers::tools::{
    PutCookiesRequest, ToolStatusDto, ToolsDto, UpdateYtDlpSettingsRequest, YtDlpSettingsDto,
};
use crate::handlers::trash::{
    PurgeTrashRequest, RestoreTrashRequest, TrashResultDto, TrashResultsDto, TrashWorksRequest,
};
use crate::handlers::version::VersionDto;
use crate::handlers::work::{PutViewerSettingsRequest, WorkDto, WorkPageDto};
use crate::handlers::work_pages::{AppendFilesForm, AppendedFilesDto, EditPagesRequest, EditedPagesDto};
use crate::handlers::{
    account, admin_library, admin_users, app_settings, attachments, auth, domain_settings, excluded_urls,
    external_links, folders, imports, invites, library, logs, opds, plugins, series, setup, sites, sso, task_events,
    tasks, tools, trash, version, work, work_pages,
};
use crate::library_rescan::LibraryRescanProgress;
use crate::permissions::Permission;
use crate::settings::ViewerSettings;
use crate::task_runtime::TaskProgress;
use crate::tasks::{FailedTaskItem, ScrapeTask, TaskPatch, UnavailableTaskItem};
use crate::tools_runtime::ToolJob;
use crate::trash::TrashItem;
use crate::users::User;
use crate::worker::DownloadEvent;

#[derive(OpenApi)]
#[openapi(
    info(
        title = "fetchtrove-web API",
        description = "FetchTroveの検索/閲覧/ダウンロードを外部から操作するためのAPI。\
            ブラウザからはセッションCookie、外部スクリプトからは`Authorization: Bearer <token>`\
            (設定画面で発行するAPIトークン)、OPDSクライアントからはHTTP Basic認証\
            (ログインと同じユーザー名/パスワード)のいずれかで認証する。",
        version = "1.0.0",
    ),
    paths(
        auth::login,
        auth::logout,
        auth::me,
        auth::stop_impersonate,
        sso::info,
        sso::start,
        sso::callback,
        sso::account_status,
        sso::link,
        sso::unlink,
        sso::get_settings,
        sso::update_settings,
        account::change_password,
        account::set_theme,
        account::list_api_tokens,
        account::create_api_token,
        account::delete_api_token,
        admin_users::list,
        admin_users::create,
        admin_users::delete,
        admin_users::reset_password,
        admin_users::set_admin,
        admin_users::set_permissions,
        admin_users::impersonate,
        admin_library::rescan,
        admin_library::rescan_progress,
        tools::list,
        tools::install,
        tools::uninstall,
        tools::update_settings,
        tools::put_cookies,
        tools::delete_cookies,
        plugins::list,
        plugins::update,
        plugins::latest_release,
        plugins::install,
        plugins::upload,
        plugins::uninstall,
        plugins::update_github_token,
        plugins::update_library_grouping,
        plugins::update_default_folder_template,
        domain_settings::get,
        domain_settings::update,
        invites::list,
        invites::create,
        invites::delete,
        logs::tail,
        app_settings::get_settings,
        app_settings::update_settings,
        setup::info,
        setup::complete,
        library::list,
        imports::create,
        library::facets,
        library::groups,
        folders::list,
        folders::create,
        folders::rename,
        folders::unlist,
        folders::move_works,
        series::list,
        series::works,
        series::lookup,
        series::update,
        library::creator_icon,
        library::list_roots,
        library::thumbnail,
        library::list_favorites,
        library::create_favorite,
        library::update_favorite,
        library::delete_favorite,
        library::set_rating,
        work::get_work,
        work::get_work_page,
        work::download_work,
        external_links::list,
        external_links::download,
        external_links::pending,
        external_links::download_many,
        external_links::download_works,
        external_links::file,
        external_links::page,
        work_pages::append,
        work_pages::edit,
        trash::create,
        trash::restore,
        trash::purge,
        trash::list,
        trash::thumbnail,
        trash::list_blocked_urls,
        trash::unblock_url,
        attachments::list,
        attachments::file,
        attachments::page,
        work::get_viewer_settings,
        work::put_viewer_settings,
        opds::root,
        opds::library,
        opds::search_description,
        tasks::list,
        tasks::create,
        tasks::bulk_create,
        tasks::update,
        tasks::delete,
        tasks::run,
        tasks::start,
        tasks::retry_item,
        tasks::cancel,
        tasks::run_once,
        tasks::fetch_title,
        tasks::progress,
        tasks::dashboard,
        task_events::events,
        excluded_urls::list,
        excluded_urls::create,
        excluded_urls::delete,
        sites::list,
        version::get_version,
    ),
    components(schemas(
        LoginRequest,
        MeResponse,
        ImpersonatorInfo,
        SsoInfoDto,
        StartSsoRequest,
        StartSsoResponse,
        AccountSsoDto,
        SsoSettingsDto,
        UpdateSsoSettingsRequest,
        ChangePasswordRequest,
        SetThemeRequest,
        ApiToken,
        CreateApiTokenRequest,
        CreateApiTokenResponse,
        User,
        CreateUserRequest,
        ResetPasswordRequest,
        SetAdminRequest,
        SetPermissionsRequest,
        Permission,
        RescanRequest,
        LibraryRescanProgress,
        Invite,
        CreateInviteRequest,
        SetupInfoResponse,
        CompleteSetupRequest,
        ImportWorkForm,
        AppendFilesForm,
        AppendedFilesDto,
        EditPagesRequest,
        EditedPagesDto,
        TrashWorksRequest,
        RestoreTrashRequest,
        PurgeTrashRequest,
        TrashResultsDto,
        TrashResultDto,
        TrashItem,
        BlockedUrl,
        ImportWorkRequest,
        ImportedWorkDto,
        WorkEntryDto,
        LibraryListResponse,
        LibraryFacetsDto,
        NameCountDto,
        SourceGroupDto,
        LibraryGroupDto,
        LibraryFolderDto,
        LibraryGroupsResponse,
        LibraryGroupingDto,
        CreateFolderRequest,
        RenameFolderRequest,
        FolderDto,
        ExistingFolderDto,
        MoveWorksRequest,
        MoveResultsDto,
        MoveResultDto,
        SeriesDto,
        LookupSeriesRequest,
        WorkSeriesDto,
        SetSeriesRequest,
        SetSeriesWork,
        SetSeriesResultsDto,
        SetSeriesResultDto,
        SearchFavorite,
        CreateFavoriteRequest,
        UpdateFavoriteRequest,
        SetRatingRequest,
        WorkDto,
        WorkPageDto,
        ViewerSettings,
        PutViewerSettingsRequest,
        TaskDto,
        ScrapeTask,
        FailedTaskItem,
        UnavailableTaskItem,
        TaskPatch,
        CreateTaskRequest,
        TaskOptions,
        BulkTaskItem,
        BulkCreateTasksRequest,
        BulkCreateResult,
        BulkCreateTasksResponse,
        RunOnceRequest,
        RetryItemRequest,
        FetchTitleResponse,
        TaskProgress,
        RunningTaskDto,
        TaskDashboardDto,
        ProxyUsageDto,
        LibraryLoadDto,
        crate::downloader_registry::LibraryLoad,
        crate::downloader_registry::LibraryLoadState,
        DownloadEvent,
        VersionDto,
        AppSettingsDto,
        ProxyDto,
        UpdateAppSettingsRequest,
        UpdateProxyRequest,
        WebshareDto,
        UpdateWebshareRequest,
        DebridDto,
        UpdateDebridRequest,
        ExternalLinksDto,
        ExternalLinkDto,
        ExternalMediaDto,
        AttachmentsDto,
        AttachmentDto,
        DownloadExternalLinkRequest,
        PendingExternalLinksDto,
        PendingExternalLinkDto,
        DownloadExternalLinksRequest,
        DownloadExternalLinksResponse,
        DownloadWorksExternalLinksRequest,
        DownloadWorksExternalLinksResponse,
        DownloadStatus,
        ExcludedUrl,
        ExcludeUrlRequest,
        ToolsDto,
        ToolStatusDto,
        YtDlpSettingsDto,
        UpdateYtDlpSettingsRequest,
        PutCookiesRequest,
        ToolJob,
        PluginsDto,
        PluginDto,
        PluginLoadErrorDto,
        InstallPluginRequest,
        InstalledPluginDto,
        PluginReleaseDto,
        UpdateGithubTokenRequest,
        UpdateLibraryGroupingRequest,
        crate::plugin_settings::LibraryGroupingSetting,
        FolderTemplateVariableDto,
        UpdatePluginSettingsRequest,
        UpdateDefaultFolderTemplateRequest,
        DomainSettingsDto,
        DomainRuleDto,
    )),
    modifiers(&SecurityAddon),
    tags(
        (name = "auth", description = "ログイン/ログアウト/現在のユーザー情報"),
        (name = "account", description = "自分自身のパスワード変更・APIトークン管理"),
        (name = "admin-users", description = "管理者向けユーザー管理(要管理者権限)"),
        (name = "invites", description = "管理者向け招待URL発行(要管理者権限)"),
        (name = "logs", description = "管理者向けログ閲覧(要管理者権限)"),
        (name = "admin-settings", description = "管理者向けサーバー設定(ダウンロードのリクエスト間隔・ドメイン別の通信設定、要管理者権限)"),
        (name = "admin-library", description = "管理者向けライブラリ一覧のDB更新(要管理者権限)"),
        (name = "admin-tools", description = "管理者向け外部ツール(yt-dlp・ffmpeg)の自動導入(要管理者権限)"),
        (name = "admin-plugins", description = "管理者向けプラグインの導入・削除と、保存先フォルダのテンプレート(既定値とプラグインごとの設定)、要管理者権限"),
        (name = "setup", description = "招待/初回起動URLからのアカウント作成(認証不要)"),
        (name = "library", description = "作品一覧・サムネイル・お気に入り・評価"),
        (name = "work", description = "個別作品の閲覧・ページの編集・ビューア設定"),
        (name = "trash", description = "削除した作品・ページのゴミ箱と、再収集のブロック"),
        (name = "opds", description = "OPDS 1.2カタログ配信(KOReader/Chunky/Panels等の既存OPDSクライアント向け)"),
        (name = "tasks", description = "URLの保存/自動実行(タスク)と手動実行"),
        (name = "excluded-urls", description = "404等で恒久的に失敗するURLの除外設定"),
        (name = "version", description = "ビルドバージョン情報"),
    ),
)]
pub struct ApiDoc;

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi
            .components
            .as_mut()
            .expect("components registered via #[openapi(components(...))]");
        components.add_security_scheme(
            "bearer_token",
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("API token")
                    .build(),
            ),
        );
        components.add_security_scheme(
            "session_cookie",
            SecurityScheme::ApiKey(ApiKey::Cookie(ApiKeyValue::new(crate::auth::SESSION_COOKIE))),
        );
        components.add_security_scheme(
            "basic_auth",
            SecurityScheme::Http(HttpBuilder::new().scheme(HttpAuthScheme::Basic).build()),
        );
    }
}
