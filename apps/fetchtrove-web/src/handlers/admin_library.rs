//! 管理者向け「一覧のDB更新(rescan)」API。ディレクトリ全体を再走査する
//! 負荷の高い操作のため[`crate::auth::AdminLibraryAccess`]でガードする
//! (`admin_library`権限が無ければ403。`is_admin=true`のユーザーは常に許可)。
//! `handlers/library.rs::list`の通常表示パスは`AuthUser`のままで変更なし。
//! 実行はバックグラウンドで行い、進捗は`rescan_progress`をポーリングして
//! 追う([`crate::library_rescan`]参照)。

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use serde::Deserialize;
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library::{self, ScanProgress};

use crate::auth::AdminLibraryAccess;
use crate::db::Db;
use crate::library_rescan::LibraryRescanProgress;
use crate::ratings;
use crate::state::AppState;
use crate::users;

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RescanRequest {
    /// `GET /api/library/roots`が返す許可済みルート、またはその配下の
    /// 任意のディレクトリ。`state.library_roots.resolve`で許可範囲外なら403。
    pub dir: String,
}

/// 「一覧のDB更新」をバックグラウンドで開始する。NDJSONストリームは使わず
/// 即座に202を返し、進捗は`rescan_progress`をポーリングして追う(ブラウザが
/// ページを閉じても走査自体は継続する)。
#[utoipa::path(
    post,
    path = "/api/admin/library/rescan",
    tag = "admin-library",
    request_body = RescanRequest,
    responses(
        (status = 202, description = "走査を開始しました"),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 409, description = "このフォルダは既に更新中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn rescan(
    _admin: AdminLibraryAccess,
    State(state): State<AppState>,
    Json(req): Json<RescanRequest>,
) -> Result<StatusCode, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&req.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let key = dir.to_string_lossy().into_owned();

    if !state.library_rescan.try_start(&key) {
        return Err((StatusCode::CONFLICT, "このフォルダは既に更新中です".to_string()));
    }
    state.library_rescan.start_progress(&key);

    let runtime = state.library_rescan.clone();
    let db = state.db.clone();
    let key_for_task = key.clone();

    tokio::spawn(async move {
        let progress_key = key_for_task.clone();
        let progress_runtime = runtime.clone();
        let dir_for_scan = dir.clone();
        let result = tokio::task::spawn_blocking(move || {
            library::scan_dir_indexed_with_progress(&dir_for_scan, |progress| {
                progress_runtime.update_progress(&progress_key, |p| match progress {
                    ScanProgress::LoadingIndex => {
                        p.status = "索引を読み込み中です".to_string();
                    }
                    ScanProgress::Listing => {
                        p.status = "ファイル一覧を取得中です".to_string();
                    }
                    ScanProgress::Checking { current, total } => {
                        p.current = current;
                        p.total = total;
                        p.status = format!("ファイルの変更を確認中です({current} / {total} 件)");
                    }
                    ScanProgress::Reading { current, total } => {
                        p.current = current;
                        p.total = total;
                        p.status = format!("新規・更新分を読み込み中です({current} / {total} 件)");
                    }
                });
            })
        })
        .await;

        match result {
            Ok(Ok(entries)) => {
                if dir.is_dir() {
                    let valid_paths: HashSet<String> = entries.iter().map(|e| e.path.display().to_string()).collect();
                    prune_orphaned_ratings_for_all_users(&db, &dir, &valid_paths).await;
                }
                let total = entries.len() as u64;
                runtime.update_progress(&key_for_task, |p| {
                    p.current = total;
                    p.total = total;
                    p.status = format!("完了しました({total}件)");
                    p.done = true;
                });
            }
            Ok(Err(e)) => runtime.update_progress(&key_for_task, |p| {
                p.done = true;
                p.error = Some(e.to_string());
                p.status = "失敗しました".to_string();
            }),
            Err(e) => runtime.update_progress(&key_for_task, |p| {
                p.done = true;
                p.error = Some(e.to_string());
                p.status = "失敗しました".to_string();
            }),
        }
        runtime.finish(&key_for_task);
    });

    Ok(StatusCode::ACCEPTED)
}

#[derive(Deserialize, IntoParams)]
pub struct RescanProgressQuery {
    pub dir: String,
}

/// 進捗ポーリング用。一度も開始していないディレクトリは404。
#[utoipa::path(
    get,
    path = "/api/admin/library/rescan/progress",
    tag = "admin-library",
    params(RescanProgressQuery),
    responses(
        (status = 200, description = "進捗スナップショット", body = LibraryRescanProgress),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 404, description = "一度も実行されていません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn rescan_progress(
    _admin: AdminLibraryAccess,
    State(state): State<AppState>,
    Query(q): Query<RescanProgressQuery>,
) -> Result<Json<LibraryRescanProgress>, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&q.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let key = dir.to_string_lossy().into_owned();
    state
        .library_rescan
        .get_progress(&key)
        .map(Json)
        .ok_or((StatusCode::NOT_FOUND, "実行されていません".to_string()))
}

/// 孤立評価の掃除は全ユーザー分まとめて行う。`ratings::prune_missing`は
/// 1ユーザー分しか消さないため(管理者1人の代表実行で全員分を掃除する
/// 必要がある)。1ユーザーの掃除に失敗しても他ユーザーの処理は継続する
/// (ログに残すのみ)。
async fn prune_orphaned_ratings_for_all_users(db: &Db, dir: &std::path::Path, valid_paths: &HashSet<String>) {
    match users::list(db).await {
        Ok(all_users) => {
            for user in all_users {
                if let Err(e) = ratings::prune_missing(db, &user.id, dir, valid_paths).await {
                    crate::logging::log(&format!(
                        "警告: 一覧更新後の評価の掃除に失敗しました({}): {e}",
                        user.username
                    ));
                }
            }
        }
        Err(e) => crate::logging::log(&format!("警告: ユーザー一覧の取得に失敗しました: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn prune_orphaned_ratings_for_all_users_cleans_up_every_users_orphans() {
        let db = crate::db::test_db().await;
        let alice = crate::users::create(&db, "alice", "password123", false).await.unwrap();
        let bob = crate::users::create(&db, "bob", "password123", false).await.unwrap();
        let dir = std::path::PathBuf::from("/library");

        ratings::set(&db, &alice.id, "/library/gone.cbz", 5).await.unwrap();
        ratings::set(&db, &alice.id, "/library/kept.cbz", 3).await.unwrap();
        ratings::set(&db, &bob.id, "/library/gone.cbz", 4).await.unwrap();

        let valid: HashSet<String> = ["/library/kept.cbz".to_string()].into_iter().collect();
        prune_orphaned_ratings_for_all_users(&db, &dir, &valid).await;

        assert_eq!(
            ratings::all(&db, &alice.id).await.unwrap().get("/library/gone.cbz"),
            None,
            "aliceの孤立評価が消えること"
        );
        assert_eq!(
            ratings::all(&db, &alice.id).await.unwrap().get("/library/kept.cbz"),
            Some(&3),
            "aliceの現存ファイルの評価は残ること"
        );
        assert_eq!(
            ratings::all(&db, &bob.id).await.unwrap().get("/library/gone.cbz"),
            None,
            "管理者1人の代表実行でも、bobの孤立評価まで掃除されること(単一ユーザーのlistハンドラとの違い)"
        );
    }
}
