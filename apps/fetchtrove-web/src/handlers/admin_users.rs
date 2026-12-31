//! 管理者向けユーザー管理API: 一覧・作成・削除・パスワードリセット・
//! 管理者権限の切替・代理ログイン。一覧・削除・パスワードリセットは
//! `admin_users`権限([`crate::auth::AdminUsersAccess`])でガードする。
//! ただし他ユーザーへの`is_admin`付与([`set_admin`])と、`isAdmin: true`
//! を指定してのユーザー作成/招待URL発行、代理ログイン([`impersonate`])は、
//! 権限昇格を防ぐため常に[`AdminUser`](フル管理者)限定にする
//! (`admin_users`権限だけを持つ非フル管理者が、自分用の管理者アカウントを
//! 新規作成して権限昇格したり、他ユーザーへの代理ログインを悪用したり
//! する抜け道を塞ぐため)。
//! 自己登録は無いため、アカウントの作成/削除はここが唯一の窓口になる。

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum_extra::extract::CookieJar;
use serde::Deserialize;
use utoipa::ToSchema;

use crate::auth::{AdminUser, AdminUsersAccess, SESSION_COOKIE, issue_cookie, issue_impersonator_cookie};
use crate::handlers::auth::{ImpersonatorInfo, MeResponse, to_me_response};
use crate::permissions::{self, Permission};
use crate::session;
use crate::state::AppState;
use crate::users::{self, User};

async fn with_permissions(state: &AppState, mut user: User) -> Result<User, StatusCode> {
    let effective = permissions::effective_for_user(&state.db, &user.id, user.is_admin)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    user.permissions = effective.into_iter().map(|p| p.as_str().to_string()).collect();
    Ok(user)
}

#[utoipa::path(
    get,
    path = "/api/admin/users",
    tag = "admin-users",
    responses((status = 200, description = "全ユーザー一覧", body = [User])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    AdminUsersAccess(_admin): AdminUsersAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<User>>, StatusCode> {
    let users = users::list(&state.db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    let mut with_perms = Vec::with_capacity(users.len());
    for user in users {
        with_perms.push(with_permissions(&state, user).await?);
    }
    Ok(Json(with_perms))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateUserRequest {
    pub username: String,
    pub password: String,
    #[serde(default)]
    pub is_admin: bool,
}

/// `admin_users`権限があれば呼べるが、`isAdmin: true`を指定できるのは
/// フル管理者(`is_admin=true`)だけにする。これが無いと、`admin_users`
/// 権限だけを持つ非フル管理者が自分用の管理者アカウントを新規作成して
/// 権限昇格できてしまう。
#[utoipa::path(
    post,
    path = "/api/admin/users",
    tag = "admin-users",
    request_body = CreateUserRequest,
    responses(
        (status = 200, description = "作成しました", body = User),
        (status = 400, description = "ユーザー名が重複しています等"),
        (status = 403, description = "管理者権限の付与はフル管理者のみ可能です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    AdminUsersAccess(admin): AdminUsersAccess,
    State(state): State<AppState>,
    Json(req): Json<CreateUserRequest>,
) -> Result<Json<User>, (StatusCode, String)> {
    if req.is_admin && !admin.is_admin {
        return Err((
            StatusCode::FORBIDDEN,
            "管理者権限を付与したユーザーの作成はフル管理者のみ行えます".to_string(),
        ));
    }
    let user = users::create(&state.db, &req.username, &req.password, req.is_admin)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let user = with_permissions(&state, user)
        .await
        .map_err(|e| (e, "権限の取得に失敗しました".to_string()))?;
    Ok(Json(user))
}

/// 対象ユーザーを削除する(最後の管理者は`users::delete`が拒否する)。
/// お気に入り/評価/タスク/ビューア設定/セッションは`ON DELETE CASCADE`で
/// 自動的に一緒に削除されるため、ここで個別に後始末する必要はない。
#[utoipa::path(
    delete,
    path = "/api/admin/users/{id}",
    tag = "admin-users",
    params(("id" = String, Path, description = "ユーザーID")),
    responses(
        (status = 204, description = "削除しました(紐づくデータもCASCADE削除される)"),
        (status = 400, description = "最後の管理者は削除できません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete(
    AdminUsersAccess(_admin): AdminUsersAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    users::delete(&state.db, &id)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ResetPasswordRequest {
    pub new_password: String,
}

/// 管理者が他ユーザーのパスワードを強制的に再設定する。パスワードを
/// 知っているかもしれない旧セッションを締め出すため、対象ユーザーの
/// 全セッションを無効化する。
#[utoipa::path(
    put,
    path = "/api/admin/users/{id}/password",
    tag = "admin-users",
    params(("id" = String, Path, description = "ユーザーID")),
    request_body = ResetPasswordRequest,
    responses(
        (status = 204, description = "再設定しました。対象ユーザーの全セッションを無効化する"),
        (status = 400, description = "パスワードが不正です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn reset_password(
    AdminUsersAccess(_admin): AdminUsersAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<ResetPasswordRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    users::set_password(&state.db, &id, &req.new_password, true)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = session::invalidate_all_for_user(&state.db, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetAdminRequest {
    pub is_admin: bool,
}

/// 管理者権限を付与/剥奪する(最後の管理者の降格は`users::set_admin`が拒否
/// する)。権限が次のリクエストからではなく即座に反映されるよう、対象
/// ユーザーの全セッションを無効化する(再ログインで新しい権限のセッションを
/// 発行させる)。
#[utoipa::path(
    put,
    path = "/api/admin/users/{id}/admin",
    tag = "admin-users",
    params(("id" = String, Path, description = "ユーザーID")),
    request_body = SetAdminRequest,
    responses(
        (status = 204, description = "変更しました。対象ユーザーの全セッションを無効化する"),
        (status = 400, description = "最後の管理者は降格できません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn set_admin(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SetAdminRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    users::set_admin(&state.db, &id, req.is_admin)
        .await
        .map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    let _ = session::invalidate_all_for_user(&state.db, &id).await;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetPermissionsRequest {
    /// `Permission::as_str()`のキー文字列一覧(例: `"tasks"`)。既存の
    /// 権限をすべて置き換える(まとめて上書き)。
    pub permissions: Vec<String>,
}

/// 対象ユーザーの機能ごとの権限一覧をまとめて置換する。権限昇格を防ぐため
/// `admin_users`権限だけでは呼べず、常にフル管理者([`AdminUser`])限定に
/// する(`set_admin`と同じ理由)。権限は毎リクエストDBから引き直す設計
/// (`auth.rs`)のため、セッション無効化は不要(次のリクエストから即時反映)。
#[utoipa::path(
    put,
    path = "/api/admin/users/{id}/permissions",
    tag = "admin-users",
    params(("id" = String, Path, description = "ユーザーID")),
    request_body = SetPermissionsRequest,
    responses(
        (status = 204, description = "変更しました(次のリクエストから即時反映)"),
        (status = 400, description = "不明な権限キーが含まれています"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn set_permissions(
    _admin: AdminUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<SetPermissionsRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let parsed: Result<Vec<Permission>, String> = req
        .permissions
        .iter()
        .map(|s| Permission::parse(s).ok_or_else(|| format!("不明な権限です: {s}")))
        .collect();
    let parsed = parsed.map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    permissions::replace_for_user(&state.db, &id, &parsed)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(StatusCode::NO_CONTENT)
}

/// 対象ユーザーとして代理ログインする(なりすまし)。トラブルシューティング
/// のため、そのユーザーに実際どう見えているかを管理者が確認できるように
/// する。権限昇格・監査回避のリスクを避けるため、常にフル管理者
/// ([`AdminUser`])限定かつ、対象は非管理者(一般ユーザー)に限る
/// (`set_admin`/`set_permissions`と同じ理由に加え、他の管理者になりすます
/// と「誰が実際に操作したか」の追跡が難しくなるため)。自分自身への
/// なりすましも意味が無いので不可とする。
///
/// ブラウザのセッションCookie(`csid`)運用でのみ意味を持つ機能のため、
/// Bearer/Basic認証での呼び出しは拒否する(退避先の`impersonator_csid`に
/// 戻すべき`csid`が無いため)。
#[utoipa::path(
    post,
    path = "/api/admin/users/{id}/impersonate",
    tag = "admin-users",
    params(("id" = String, Path, description = "代理ログインする対象ユーザーID")),
    responses(
        (status = 200, description = "代理ログインを開始しました", body = MeResponse),
        (status = 400, description = "自分自身へのなりすまし、またはブラウザセッション以外からの呼び出し"),
        (status = 403, description = "対象が管理者のため拒否"),
        (status = 404, description = "対象ユーザーが見つかりません"),
    ),
    security(("session_cookie" = [])),
)]
pub async fn impersonate(
    AdminUser(admin): AdminUser,
    State(state): State<AppState>,
    Path(id): Path<String>,
    jar: CookieJar,
) -> Result<(CookieJar, Json<MeResponse>), (StatusCode, String)> {
    if id == admin.id {
        return Err((StatusCode::BAD_REQUEST, "自分自身にはなりすませません".to_string()));
    }
    let target = users::find_by_id(&state.db, &id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or((StatusCode::NOT_FOUND, "ユーザーが見つかりません".to_string()))?;
    if target.is_admin {
        return Err((
            StatusCode::FORBIDDEN,
            "管理者アカウントへの代理ログインはできません".to_string(),
        ));
    }
    let Some(admin_token) = jar.get(SESSION_COOKIE).map(|c| c.value().to_string()) else {
        return Err((
            StatusCode::BAD_REQUEST,
            "代理ログインはブラウザのセッションでのみ利用できます".to_string(),
        ));
    };

    let new_token = session::create(&state.db, &target.id)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;

    crate::logging::log(&format!(
        "impersonate-start: admin={}({}) target={}({})",
        admin.username, admin.id, target.username, target.id
    ));

    let jar = issue_cookie(jar, new_token);
    let jar = issue_impersonator_cookie(jar, admin_token);
    let mut response = to_me_response(&state.db, target)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    response.impersonated_by = Some(ImpersonatorInfo {
        id: admin.id,
        username: admin.username,
    });
    Ok((jar, Json(response)))
}
