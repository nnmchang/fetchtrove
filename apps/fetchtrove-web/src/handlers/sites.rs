//! サイドバーの取得元メニュー向けに、ロード済みプラグインが対応するサイトの一覧を
//! 返すAPI。作品一覧の索引を引く`GET /api/library/facets`と違い、プラグインの
//! メタデータだけで答えられるため、ライブラリのスキャンを待たずに表示できる。

use axum::Json;
use axum::extract::State;

use crate::auth::AuthUser;
use crate::handlers::library::SourceGroupDto;
use crate::state::AppState;

/// ロード済みプラグインの対応ドメインを、取得元グループ(作品一覧の
/// `sourceHost`絞り込みに使える形)として返す。任意のURLを受け付ける
/// プラグインのワイルドカード(`*`を含むパターン)は特定のサイトを
/// 指さないため除く。表示名でソート済み。
#[utoipa::path(
    get,
    path = "/api/sites",
    tag = "library",
    responses((status = 200, description = "対応サイトの一覧", body = [SourceGroupDto])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(_user: AuthUser, State(state): State<AppState>) -> Json<Vec<SourceGroupDto>> {
    let mut sites: Vec<SourceGroupDto> = state
        .plugin_manager
        .loaded()
        .iter()
        .flat_map(|plugin| plugin.domains().iter().map(move |domain| (plugin, domain)))
        .filter(|(_, domain)| !domain.contains('*'))
        .map(|(plugin, domain)| SourceGroupDto {
            host: domain.clone(),
            label: plugin.display_name().unwrap_or(domain).to_string(),
        })
        .collect();
    sites.sort_by(|a, b| a.label.cmp(&b.label));
    sites.dedup_by(|a, b| a.host == b.host);
    Json(sites)
}
