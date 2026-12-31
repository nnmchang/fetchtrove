//! ドメイン別の通信設定(リクエスト間隔・同時実行数)のAPI。対象サイトへの負荷を
//! 左右する運用設定なので、[`crate::auth::AdminSettingsAccess`]でガードする。

use std::collections::HashSet;

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use fetchtrove::concurrency::DomainRule;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

use crate::auth::AdminSettingsAccess;
use crate::state::AppState;

/// 登録できるルール数の上限。
const MAX_RULES: usize = 200;

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DomainRuleDto {
    /// ドメインパターン。`example.com`はサブドメインを含み、`*.example.com`は
    /// サブドメインのみ、`*`は全ホスト。複数マッチした場合は最も具体的なものを使う。
    pub pattern: String,
    /// そのホストへのリクエストの最小間隔(ミリ秒)。`null`なら全体の設定に従う。
    pub min_interval_ms: Option<u64>,
    /// そのホストへの同時リクエスト数の上限(1以上)。`null`なら指定しない。
    pub concurrency: Option<u32>,
}

#[derive(Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct DomainSettingsDto {
    pub rules: Vec<DomainRuleDto>,
}

fn to_dto(rule: DomainRule) -> DomainRuleDto {
    DomainRuleDto {
        pattern: rule.pattern,
        min_interval_ms: rule.min_interval_ms,
        concurrency: rule.concurrency.and_then(|n| u32::try_from(n).ok()),
    }
}

/// ルールを検証し、パターンを正規化する。同じパターンの重複はエラー。
fn build_rules(rules: Vec<DomainRuleDto>) -> Result<Vec<DomainRule>, String> {
    if rules.len() > MAX_RULES {
        return Err(format!("ルールは{MAX_RULES}件までにしてください"));
    }
    let mut seen = HashSet::new();
    rules
        .into_iter()
        .map(|dto| {
            let rule = DomainRule {
                pattern: dto.pattern,
                min_interval_ms: dto.min_interval_ms,
                concurrency: dto.concurrency.map(|n| n as usize),
            }
            .normalized()?;
            if !seen.insert(rule.pattern.clone()) {
                return Err(format!("'{}' が重複しています", rule.pattern));
            }
            Ok(rule)
        })
        .collect()
}

/// ドメイン別の通信設定を返す。
#[utoipa::path(
    get,
    path = "/api/admin/domain-settings",
    tag = "admin-settings",
    responses((status = 200, description = "ドメイン別の通信設定", body = DomainSettingsDto)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
) -> Result<Json<DomainSettingsDto>, (StatusCode, String)> {
    let rules = crate::domain_settings::all(&state.db)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(DomainSettingsDto {
        rules: rules.into_iter().map(to_dto).collect(),
    }))
}

/// ドメイン別の通信設定を丸ごと入れ替える。次のリクエストから反映される(再起動不要)。
#[utoipa::path(
    put,
    path = "/api/admin/domain-settings",
    tag = "admin-settings",
    request_body = DomainSettingsDto,
    responses(
        (status = 204, description = "保存しました"),
        (status = 400, description = "ルールが正しくありません(何も変更しない)"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update(
    _admin: AdminSettingsAccess,
    State(state): State<AppState>,
    Json(req): Json<DomainSettingsDto>,
) -> Result<StatusCode, (StatusCode, String)> {
    let rules = build_rules(req.rules).map_err(|e| (StatusCode::BAD_REQUEST, e))?;
    crate::domain_settings::replace_all(&state.db, &rules)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    state
        .plugin_manager
        .set_domain_rules(&rules)
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e))?;
    crate::logging::log(&format!("ドメイン別の通信設定を変更しました({}件)", rules.len()));
    Ok(StatusCode::NO_CONTENT)
}
