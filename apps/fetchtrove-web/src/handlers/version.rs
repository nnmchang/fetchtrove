//! ビルドバージョン情報。複数端末に配布した際に「どのビルドが動いているか」
//! を切り分けられるようにする(設定画面末尾に表示)。

use axum::Json;
use serde::Serialize;
use utoipa::ToSchema;

use crate::auth::AuthUser;

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct VersionDto {
    /// `Cargo.toml`の`[workspace.package] version`(ビルド時に埋め込み)。
    pub version: String,
    /// ビルド時の`git rev-parse --short HEAD`。`.git`が無い環境からの
    /// ビルド等では`"unknown"`になる(`build.rs`参照)。
    pub git_hash: String,
}

#[utoipa::path(
    get,
    path = "/api/version",
    tag = "version",
    responses((status = 200, description = "ビルドバージョン情報", body = VersionDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_version(_user: AuthUser) -> Json<VersionDto> {
    Json(VersionDto {
        version: env!("CARGO_PKG_VERSION").to_string(),
        git_hash: env!("FETCHTROVE_GIT_HASH").to_string(),
    })
}
