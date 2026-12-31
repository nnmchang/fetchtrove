//! 管理者が新しいユーザー向けの招待URL(使い捨て)を発行・一覧・失効させる
//! API。一覧・失効は`admin_users`権限([`crate::auth::AdminUsersAccess`])で
//! ガードする。ただし`isAdmin: true`の招待URL発行(=管理者アカウントを
//! 生む)は権限昇格を防ぐため常にフル管理者([`AdminUser`])限定にする
//! (`handlers/admin_users.rs::create`と同じ理由)。URLの組み立て
//! (オリジン部分)はフロント側で`window.location.origin`から行う(サーバー
//! 側はLAN IP/Tailscale等どのホスト名でアクセスされたか知りようがないため)。

use axum::Json;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::AdminUsersAccess;
use crate::invite_tokens::{self, entity::Model as InviteTokenModel};
use crate::state::AppState;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub token: String,
    pub is_admin: bool,
    pub created_at: i64,
    pub expires_at: i64,
}

impl From<InviteTokenModel> for Invite {
    fn from(m: InviteTokenModel) -> Self {
        Self {
            token: m.token,
            is_admin: m.is_admin,
            created_at: m.created_at,
            expires_at: m.expires_at,
        }
    }
}

#[utoipa::path(
    get,
    path = "/api/admin/invites",
    tag = "invites",
    responses((status = 200, description = "有効な招待URL一覧", body = [Invite])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    AdminUsersAccess(_admin): AdminUsersAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<Invite>>, StatusCode> {
    let rows = invite_tokens::list_valid(&state.db)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows.into_iter().map(Into::into).collect()))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateInviteRequest {
    #[serde(default)]
    pub is_admin: bool,
}

/// `admin_users`権限があれば呼べるが、`isAdmin: true`(管理者を招待する)を
/// 指定できるのはフル管理者だけにする。理由は`handlers/admin_users.rs::create`
/// と同じ(権限昇格の抜け道を塞ぐため)。
#[utoipa::path(
    post,
    path = "/api/admin/invites",
    tag = "invites",
    request_body = CreateInviteRequest,
    responses(
        (status = 200, description = "発行しました(24時間・1回限り有効)", body = Invite),
        (status = 403, description = "管理者を招待する発行はフル管理者のみ可能です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    AdminUsersAccess(admin): AdminUsersAccess,
    State(state): State<AppState>,
    Json(req): Json<CreateInviteRequest>,
) -> Result<Json<Invite>, (StatusCode, String)> {
    if req.is_admin && !admin.is_admin {
        return Err((
            StatusCode::FORBIDDEN,
            "管理者を招待する発行はフル管理者のみ行えます".to_string(),
        ));
    }
    let token = invite_tokens::create(&state.db, req.is_admin)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let invite = invite_tokens::find_valid(&state.db, &token)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .ok_or((
            StatusCode::INTERNAL_SERVER_ERROR,
            "発行直後の招待URLが見つかりません".to_string(),
        ))?;
    Ok(Json(invite.into()))
}

#[utoipa::path(
    delete,
    path = "/api/admin/invites/{token}",
    tag = "invites",
    params(("token" = String, Path, description = "招待URLのトークン")),
    responses((status = 204, description = "失効させました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete(
    AdminUsersAccess(_admin): AdminUsersAccess,
    State(state): State<AppState>,
    Path(token): Path<String>,
) -> StatusCode {
    let _ = invite_tokens::delete(&state.db, &token).await;
    StatusCode::NO_CONTENT
}
