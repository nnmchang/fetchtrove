//! ユーザーがライブラリの直下に作るフォルダのAPI。処理は[`fetchtrove::user_folder`]と
//! [`crate::trash::relocate_work`]・[`crate::trash::rename_folder`]。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library;
use fetchtrove::user_folder::{FolderError, create_folder, list_folders, require_folder, unlist_folder};

use crate::auth::{AuthUser, TasksAccess};
use crate::handlers::imports::{ApiError, internal_error};
use crate::handlers::trash::run_to_end;
use crate::state::AppState;
use crate::trash::{TrashOpError, relocate_work, rename_folder};

#[derive(Deserialize, IntoParams)]
pub struct FoldersQuery {
    /// ライブラリ(`GET /api/library/roots`が返す許可済みルート、またはその配下)。
    pub dir: String,
}

#[derive(Deserialize, IntoParams)]
pub struct FolderQuery {
    pub dir: String,
    /// `GET /api/library/folders`が返す名前。
    pub name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct CreateFolderRequest {
    pub dir: String,
    pub name: String,
    /// 同じ名前のフォルダが既にあれば、中の作品ごとサイドバーに出す。
    #[serde(default)]
    pub adopt: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RenameFolderRequest {
    pub dir: String,
    /// `GET /api/library/folders`が返す、今の名前。
    pub name: String,
    pub new_name: String,
}

#[derive(Serialize, ToSchema)]
pub struct FolderDto {
    /// ディスク上の名前(大文字・小文字がリクエストと違うことがある)。
    pub name: String,
}

#[derive(Serialize, ToSchema)]
pub struct ExistingFolderDto {
    pub name: String,
    /// もうサイドバーに出しているか。`false`なら、`adopt`を付けて作り直せば出せる。
    pub listed: bool,
}

#[derive(Deserialize, ToSchema)]
pub struct MoveWorksRequest {
    pub dir: String,
    /// 移す先のフォルダ。`null`なら、どのフォルダでもない、通常の保存先。
    pub folder: Option<String>,
    /// 作品のパス(`GET /api/work`の`path`)。
    pub paths: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct MoveResultsDto {
    pub results: Vec<MoveResultDto>,
}

#[derive(Serialize, ToSchema)]
pub struct MoveResultDto {
    /// リクエストで指定したパス。
    pub key: String,
    /// 移した後のパス。失敗なら`null`。
    pub path: Option<String>,
    /// 失敗した理由。成功なら`null`。
    pub error: Option<String>,
}

/// サイドバーに出すフォルダの一覧。
#[utoipa::path(
    get,
    path = "/api/library/folders",
    tag = "library",
    params(FoldersQuery),
    responses(
        (status = 200, description = "フォルダの名前(順序は決まっていない)", body = [String]),
        (status = 403, description = "許可されていないフォルダです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<FoldersQuery>,
) -> Result<Json<Vec<String>>, ApiError> {
    let dir = resolve_dir(&state, &q.dir)?;
    let names = tokio::task::spawn_blocking(move || list_folders(&dir)).await;
    Ok(Json(names.map_err(internal_error)?.map_err(internal_error)?))
}

/// フォルダを作る。
#[utoipa::path(
    post,
    path = "/api/library/folders",
    tag = "library",
    request_body = CreateFolderRequest,
    responses(
        (status = 200, description = "作りました", body = FolderDto),
        (status = 400, description = "使えない名前です"),
        (status = 403, description = "許可されていないフォルダです・権限がありません"),
        (status = 409, description = "同じ名前のフォルダが既にあります", body = ExistingFolderDto),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<CreateFolderRequest>,
) -> Result<Response, ApiError> {
    let dir = resolve_dir(&state, &req.dir)?;
    let created = tokio::task::spawn_blocking(move || -> Result<Response, ApiError> {
        let hosts = site_hosts(&state, &dir)?;
        match create_folder(&dir, &req.name, req.adopt, &hosts) {
            Ok(name) => Ok(Json(FolderDto { name }).into_response()),
            Err(FolderError::Exists(name)) => {
                let listed = require_folder(&dir, &name).is_ok();
                Ok((StatusCode::CONFLICT, Json(ExistingFolderDto { name, listed })).into_response())
            }
            Err(e) => Err(folder_error(e)),
        }
    });
    created.await.map_err(internal_error)?
}

/// フォルダの名前を変える。中の作品の評価・読書の進捗・収集履歴は引き継ぐ。
#[utoipa::path(
    patch,
    path = "/api/library/folders",
    tag = "library",
    request_body = RenameFolderRequest,
    responses(
        (status = 200, description = "変えました", body = FolderDto),
        (status = 400, description = "使えない名前です"),
        (status = 403, description = "許可されていないフォルダです・権限がありません"),
        (status = 404, description = "フォルダが見つかりません"),
        (status = 409, description = "同じ名前のフォルダが既にあるか、フォルダを使用中です"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn rename(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<RenameFolderRequest>,
) -> Result<Json<FolderDto>, ApiError> {
    let dir = resolve_dir(&state, &req.dir)?;
    run_to_end(async move {
        let hosts = {
            let (state, dir) = (state.clone(), dir.clone());
            tokio::task::spawn_blocking(move || site_hosts(&state, &dir)).await
        };
        let hosts = hosts.map_err(internal_error)??;
        let name = rename_folder(&state, &dir, &req.name, &req.new_name, hosts).await?;
        Ok(Json(FolderDto { name }))
    })
    .await
}

/// 収集した作品のフォルダになるホスト名。フォルダの名前には使えない。
fn site_hosts(state: &AppState, dir: &Path) -> Result<Vec<String>, ApiError> {
    let plugins = state.plugin_manager.loaded();
    let mut hosts: Vec<String> = plugins.iter().flat_map(|plugin| plugin.domains()).cloned().collect();
    hosts.extend(library::list_facets(dir).map_err(internal_error)?.source_hosts);
    Ok(hosts)
}

/// フォルダをサイドバーから外す。フォルダと中の作品は残る。
#[utoipa::path(
    delete,
    path = "/api/library/folders",
    tag = "library",
    params(FolderQuery),
    responses(
        (status = 204, description = "外しました"),
        (status = 403, description = "許可されていないフォルダです・権限がありません"),
        (status = 404, description = "フォルダが見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn unlist(
    _user: TasksAccess,
    State(state): State<AppState>,
    Query(q): Query<FolderQuery>,
) -> Result<StatusCode, ApiError> {
    let dir = resolve_dir(&state, &q.dir)?;
    let unlisted = tokio::task::spawn_blocking(move || unlist_folder(&dir, &q.name)).await;
    unlisted.map_err(internal_error)?.map_err(folder_error)?;
    Ok(StatusCode::NO_CONTENT)
}

/// 作品をフォルダへ移す。評価・読書の進捗・収集履歴は引き継ぐ。
#[utoipa::path(
    post,
    path = "/api/library/folders/move",
    tag = "library",
    request_body = MoveWorksRequest,
    responses(
        (status = 200, description = "1件ごとの結果。一部が失敗しても200を返す", body = MoveResultsDto),
        (status = 403, description = "許可されていないフォルダです・権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn move_works(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<MoveWorksRequest>,
) -> Result<Json<MoveResultsDto>, ApiError> {
    let dir = resolve_dir(&state, &req.dir)?;
    run_to_end(async move {
        let mut seen = HashSet::new();
        let mut results = Vec::new();
        for key in req.paths {
            if !seen.insert(key.clone()) {
                continue;
            }
            let moved = relocate_work(&state, &user.username, &dir, &key, req.folder.as_deref()).await;
            let (path, error) = match moved {
                Ok(path) => (Some(path), None),
                Err(e) => (None, Some(e.to_string())),
            };
            results.push(MoveResultDto { key, path, error });
        }
        Ok(Json(MoveResultsDto { results }))
    })
    .await
}

fn resolve_dir(state: &AppState, dir: &str) -> Result<PathBuf, ApiError> {
    let resolved = state.library_roots.resolve(dir);
    resolved.map_err(|e| (StatusCode::FORBIDDEN, e))
}

pub(crate) fn folder_error(e: FolderError) -> ApiError {
    TrashOpError::from(e).into()
}

/// 一覧を絞り込むフォルダ`folder`があることを確かめる。
pub(crate) async fn ensure_folder(dir: PathBuf, folder: String) -> Result<(), ApiError> {
    let found = tokio::task::spawn_blocking(move || require_folder(&dir, &folder)).await;
    found.map_err(internal_error)?.map(drop).map_err(folder_error)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use crate::state::AppState;
    use fetchtrove::model::{PageImage, ScrapedWork, WorkMetadata};
    use fetchtrove::user_folder::create_folder;

    struct Fixture {
        state: AppState,
        dir: tempfile::TempDir,
        token: String,
    }

    /// `BatchDownloader`はTokioランタイムを持つので、非同期の文脈では破棄できない。
    impl Drop for Fixture {
        fn drop(&mut self) {
            let registry = std::mem::take(&mut self.state.downloader_registry);
            let _ = std::thread::spawn(move || drop(registry)).join();
        }
    }

    impl Fixture {
        async fn new(is_admin: bool) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut state = crate::router::tests::test_state().await;
            state.library_roots = Arc::new(crate::library_roots::LibraryRoots::new(&[dir.path()]));
            let user = crate::users::create(&state.db, "alice", "password123", is_admin)
                .await
                .unwrap();
            let token = crate::session::create(&state.db, &user.id).await.unwrap();
            Self { state, dir, token }
        }

        fn dir(&self) -> String {
            self.dir.path().display().to_string()
        }

        fn work(&self, title: &str, url: &str, author: &str) -> String {
            let path = self.dir.path().join(format!("{title}.cbz"));
            let work = ScrapedWork {
                metadata: WorkMetadata::new(title, url).author(Some(author.to_string())),
                pages: vec![PageImage::in_memory(0, "1.png", b"page".to_vec())],
            };
            fetchtrove::cbz::write_work(&path, work).unwrap();
            path.display().to_string()
        }

        async fn send(&self, request: Request<Body>) -> (StatusCode, Value) {
            let app = crate::router::build_api_router(self.state.clone());
            let response = app.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            let text = String::from_utf8_lossy(&bytes).into_owned();
            (status, serde_json::from_slice(&bytes).unwrap_or(Value::String(text)))
        }

        fn builder(&self, method: &str, uri: &str) -> axum::http::request::Builder {
            Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("{}={}", crate::auth::SESSION_COOKIE, self.token))
        }

        async fn request(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
            let request = self
                .builder(method, uri)
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            self.send(request).await
        }

        /// `path`に、`dir`と`query`(名前と値)を付けたURL。
        fn uri(&self, path: &str, query: &[(&str, &str)]) -> String {
            let mut uri = format!("{path}?dir={}", urlencoding::encode(&self.dir()));
            for (name, value) in query {
                uri += &format!("&{name}={}", urlencoding::encode(value));
            }
            uri
        }

        async fn get(&self, path: &str, query: &[(&str, &str)]) -> (StatusCode, Value) {
            self.request("GET", &self.uri(path, query), Value::Null).await
        }

        async fn create(&self, name: &str, adopt: bool) -> (StatusCode, Value) {
            let body = json!({"dir": self.dir(), "name": name, "adopt": adopt});
            self.request("POST", "/library/folders", body).await
        }

        async fn rename(&self, name: &str, new_name: &str) -> (StatusCode, Value) {
            let body = json!({"dir": self.dir(), "name": name, "newName": new_name});
            self.request("PATCH", "/library/folders", body).await
        }

        async fn unlist(&self, name: &str) -> StatusCode {
            let uri = self.uri("/library/folders", &[("name", name)]);
            self.request("DELETE", &uri, Value::Null).await.0
        }

        async fn move_works(&self, folder: Option<&str>, paths: &[&str]) -> (StatusCode, Value) {
            let body = json!({"dir": self.dir(), "folder": folder, "paths": paths});
            self.request("POST", "/library/folders/move", body).await
        }

        async fn import(&self, folder: &str, title: &str) -> (StatusCode, Value) {
            let work = json!({"dir": self.dir(), "title": title, "author": "作者A", "folder": folder});
            let body = format!(
                "--b\r\ncontent-disposition: form-data; name=\"work\"\r\n\r\n{work}\r\n\
                 --b\r\ncontent-disposition: form-data; name=\"file\"; filename=\"1.png\"\r\n\r\npage\r\n--b--\r\n"
            );
            let request = self
                .builder("POST", "/library/imports")
                .header("content-type", "multipart/form-data; boundary=b")
                .body(Body::from(body))
                .unwrap();
            self.send(request).await
        }

        fn is_marked(&self, name: &str) -> bool {
            self.dir.path().join(name).join(".fetchtrove-folder").exists()
        }
    }

    fn titles(list: &Value) -> Vec<&str> {
        let items = list["items"].as_array().unwrap();
        items.iter().map(|item| item["title"].as_str().unwrap()).collect()
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn folders_can_be_created_opened_and_unlisted() {
        let f = Fixture::new(true).await;
        f.work("外", "", "作者A");
        assert_eq!(f.get("/library/folders", &[]).await, (StatusCode::OK, json!([])));
        assert_eq!(f.create("自炊", false).await, (StatusCode::OK, json!({"name": "自炊"})));
        assert_eq!(f.get("/library/folders", &[]).await.1, json!(["自炊"]));
        // 空のフォルダも開ける。
        let (status, list) = f.get("/library", &[("folder", "自炊")]).await;
        assert_eq!((status, &list["total"]), (StatusCode::OK, &json!(0)), "{list}");

        let (status, saved) = f.import("自炊", "中").await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        let expected = f.dir.path().join("自炊").join("作者A").join("中.cbz");
        assert_eq!(saved["path"], expected.display().to_string());

        let (_, list) = f.get("/library", &[("folder", "自炊")]).await;
        assert_eq!(titles(&list), ["中"]);
        let (status, groups) = f.get("/library/groups", &[("folder", "自炊")]).await;
        assert_eq!(
            (status, &groups["grouping"]),
            (StatusCode::OK, &json!("author")),
            "{groups}"
        );
        let group = &groups["groups"][0];
        assert_eq!((&group["key"], &group["count"]), (&json!("作者A"), &json!(1)));
        assert_eq!(group["iconUrl"], Value::Null);
        let by_author = async |author: &str| f.get("/library", &[("folder", "自炊"), ("group", author)]).await.1;
        assert_eq!(by_author("作者A").await["total"], 1);
        assert_eq!(by_author("作者B").await["total"], 0);

        let both = [("folder", "自炊"), ("source_host", "example.com")];
        for path in ["/library", "/library/groups"] {
            assert_eq!(f.get(path, &both).await.0, StatusCode::BAD_REQUEST);
        }
        assert_eq!(f.get("/library/groups", &[]).await.0, StatusCode::BAD_REQUEST);

        assert_eq!(f.unlist("自炊").await, StatusCode::NO_CONTENT);
        assert!(expected.is_file());
        for path in ["/library", "/library/groups"] {
            let missing = (StatusCode::NOT_FOUND, json!("フォルダが見つかりません"));
            assert_eq!(f.get(path, &[("folder", "自炊")]).await, missing);
        }
        assert_eq!(f.unlist("自炊").await, StatusCode::NOT_FOUND);
        assert_eq!(f.import("自炊", "もう一つ").await.0, StatusCode::BAD_REQUEST);
        assert_eq!(titles(&f.get("/library", &[]).await.1).len(), 2);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn an_existing_folder_is_reported_before_adopting() {
        let f = Fixture::new(true).await;
        std::fs::create_dir(f.dir.path().join("作者")).unwrap();
        let exists = |listed: bool| (StatusCode::CONFLICT, json!({"name": "作者", "listed": listed}));
        assert_eq!(f.create("作者", false).await, exists(false));
        assert!(!f.is_marked("作者"));
        assert_eq!(f.create("作者", true).await, (StatusCode::OK, json!({"name": "作者"})));
        assert_eq!(f.create("作者", false).await, exists(true));
        assert_eq!(f.create("作者", true).await, exists(true));
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn a_folder_is_renamed() {
        let f = Fixture::new(true).await;
        f.create("F", false).await;
        f.create("G", false).await;
        assert_eq!(f.rename("F", "自炊").await, (StatusCode::OK, json!({"name": "自炊"})));
        assert!(f.is_marked("自炊") && !f.dir.path().join("F").exists());
        assert_eq!(f.rename("F", "H").await.0, StatusCode::NOT_FOUND);
        assert_eq!(f.rename("自炊", "G").await.0, StatusCode::CONFLICT);
        f.work("作品", "https://site.example/1", "作者A");
        f.get("/library", &[]).await;
        assert_eq!(f.rename("自炊", "site.example").await.0, StatusCode::BAD_REQUEST);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn works_are_moved_one_by_one() {
        let f = Fixture::new(true).await;
        f.create("F", false).await;
        let work = f.work("作品", "", "作者A");
        let missing = f.dir.path().join("無い.cbz").display().to_string();
        let (status, body) = f.move_works(Some("F"), &[&missing, &work, &work]).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let results = body["results"].as_array().unwrap();
        assert_eq!(results.len(), 2);
        assert_eq!(
            (&results[0]["key"], &results[0]["path"]),
            (&json!(missing), &Value::Null)
        );
        assert!(results[0]["error"].is_string());
        let moved = f
            .dir
            .path()
            .join("F")
            .join("作者A")
            .join("作品.cbz")
            .display()
            .to_string();
        assert_eq!(results[1], json!({"key": work, "path": moved, "error": null}));

        let (_, body) = f.move_works(None, &[&moved]).await;
        let back = f.dir.path().join("作者A").join("作品.cbz").display().to_string();
        assert_eq!(body["results"][0]["path"], back);
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn only_users_with_tasks_can_change_folders() {
        let f = Fixture::new(false).await;
        let user = crate::users::list(&f.state.db).await.unwrap().remove(0);
        crate::permissions::replace_for_user(&f.state.db, &user.id, &[])
            .await
            .unwrap();
        create_folder(f.dir.path(), "F", false, &[]).unwrap();
        let work = f.work("作品", "", "作者A");
        assert_eq!(f.get("/library/folders", &[]).await, (StatusCode::OK, json!(["F"])));
        assert_eq!(f.get("/library", &[("folder", "F")]).await.0, StatusCode::OK);
        assert_eq!(f.create("G", false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(f.rename("F", "G").await.0, StatusCode::FORBIDDEN);
        assert_eq!(f.unlist("F").await, StatusCode::FORBIDDEN);
        assert_eq!(f.move_works(Some("F"), &[&work]).await.0, StatusCode::FORBIDDEN);
        assert!(f.is_marked("F") && !f.dir.path().join("G").exists());
        assert!(std::path::Path::new(&work).is_file());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn folders_stay_inside_the_library() {
        let mut f = Fixture::new(true).await;
        let root = f.dir.path().join("root");
        std::fs::create_dir(&root).unwrap();
        f.state.library_roots = Arc::new(crate::library_roots::LibraryRoots::new(&[&root]));
        // `dir`は許可ルートの外。
        assert_eq!(f.create("G", false).await.0, StatusCode::FORBIDDEN);
        assert_eq!(f.get("/library/folders", &[]).await.0, StatusCode::FORBIDDEN);
        assert_eq!(f.rename("G", "H").await.0, StatusCode::FORBIDDEN);
        assert_eq!(f.unlist("G").await, StatusCode::FORBIDDEN);
        assert_eq!(f.move_works(Some("G"), &[]).await.0, StatusCode::FORBIDDEN);

        f.state.library_roots = Arc::new(crate::library_roots::LibraryRoots::new(&[f.dir.path()]));
        std::fs::create_dir(root.join("b")).unwrap();
        std::fs::write(root.join("b").join(".fetchtrove-folder"), b"").unwrap();
        f.create("own", false).await;
        let work = f.work("作品", "", "作者A");
        for name in ["..", "root/b", "../外", ""] {
            assert_eq!(f.create(name, true).await.0, StatusCode::BAD_REQUEST, "{name}");
            assert_eq!(f.unlist(name).await, StatusCode::NOT_FOUND, "{name}");
            assert_eq!(f.rename(name, "H").await.0, StatusCode::NOT_FOUND, "{name}");
            assert_eq!(f.rename("own", name).await.0, StatusCode::BAD_REQUEST, "{name}");
            assert_eq!(
                f.get("/library", &[("folder", name)]).await.0,
                StatusCode::NOT_FOUND,
                "{name}"
            );
            assert_eq!(f.import(name, "作品").await.0, StatusCode::BAD_REQUEST, "{name}");
            let (_, moved) = f.move_works(Some(name), &[&work]).await;
            assert!(moved["results"][0]["error"].is_string(), "{name}");
        }
        assert!(std::path::Path::new(&work).is_file());
    }

    #[tokio::test(flavor = "multi_thread")]
    async fn site_folder_names_are_reserved() {
        let f = Fixture::new(true).await;
        f.work("作品", "https://site.example/1", "作者A");
        f.get("/library", &[]).await;
        let (status, message) = f.create("site.example", false).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{message}");
        assert!(!f.dir.path().join("site.example").exists());
    }
}
