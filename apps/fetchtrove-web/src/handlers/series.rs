//! シリーズの一覧と設定のAPI。処理は[`fetchtrove::series`]と[`fetchtrove::library`]。

use std::collections::HashSet;

use axum::Json;
use axum::extract::{Query, State};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library;
use fetchtrove::series::{Series, set_series};
use fetchtrove::staging::StagingDir;

use crate::auth::{AuthUser, TasksAccess};
use crate::handlers::imports::{ApiError, bad_request, internal_error};
use crate::handlers::library::{UserMarks, WorkEntryDto, thumbnail_url_for};
use crate::handlers::trash::run_to_end;
use crate::state::AppState;
use crate::trash::resolve_work;

#[derive(Deserialize, IntoParams)]
pub struct SeriesQuery {
    pub dir: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SeriesDto {
    pub name: String,
    /// 作品の数。
    pub count: usize,
    /// 最初の巻のサムネイル。
    pub thumbnail_url: Option<String>,
}

#[derive(Deserialize, IntoParams)]
pub struct SeriesWorksQuery {
    pub dir: String,
    /// シリーズ名(`GET /api/library/series`の`name`)。
    pub name: String,
}

#[derive(Deserialize, ToSchema)]
pub struct LookupSeriesRequest {
    /// 作品のパス。
    pub paths: Vec<String>,
}

#[derive(Serialize, ToSchema)]
pub struct WorkSeriesDto {
    /// リクエストで指定したパス。
    pub path: String,
    pub title: String,
    pub series: Option<String>,
    pub number: Option<String>,
    /// 読めなかった理由。読めたら`null`。
    pub error: Option<String>,
}

#[derive(Deserialize, ToSchema)]
pub struct SetSeriesRequest {
    /// シリーズ名。空なら、作品のシリーズと巻を消す。
    pub series: String,
    pub works: Vec<SetSeriesWork>,
}

#[derive(Deserialize, ToSchema)]
pub struct SetSeriesWork {
    /// 作品のパス。
    pub path: String,
    /// 巻。`3.5`や`上`でもよい。省略か空なら、巻は無し。
    #[serde(default)]
    pub number: Option<String>,
}

#[derive(Serialize, ToSchema)]
pub struct SetSeriesResultsDto {
    pub results: Vec<SetSeriesResultDto>,
}

#[derive(Serialize, ToSchema)]
pub struct SetSeriesResultDto {
    /// リクエストで指定したパス。
    pub key: String,
    /// 失敗した理由。成功なら`null`。
    pub error: Option<String>,
}

/// 指定したフォルダの下のシリーズ。
#[utoipa::path(
    get,
    path = "/api/library/series",
    tag = "library",
    params(SeriesQuery),
    responses(
        (status = 200, description = "シリーズの一覧(名前の順)", body = [SeriesDto]),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<SeriesQuery>,
) -> Result<Json<Vec<SeriesDto>>, ApiError> {
    let dir = state.library_roots.resolve(&q.dir).map_err(forbidden)?;
    let series = tokio::task::spawn_blocking(move || library::list_series_indexed(&dir))
        .await
        .map_err(internal_error)?
        .map_err(|e| bad_request(format!("{e:#}")))?;
    let series = series.into_iter().map(|s| SeriesDto {
        thumbnail_url: (s.cover_page_count > 0)
            .then(|| thumbnail_url_for(&s.cover.display().to_string(), s.cover_added_at, s.cover_page_count)),
        name: s.name,
        count: s.count,
    });
    Ok(Json(series.collect()))
}

/// シリーズの作品。
#[utoipa::path(
    get,
    path = "/api/library/series/works",
    tag = "library",
    params(SeriesWorksQuery),
    responses(
        (status = 200, description = "巻の順の作品(巻の無い作品は最後)。無いシリーズなら空", body = [WorkEntryDto]),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn works(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<SeriesWorksQuery>,
) -> Result<Json<Vec<WorkEntryDto>>, ApiError> {
    let dir = state.library_roots.resolve(&q.dir).map_err(forbidden)?;
    let marks = UserMarks::load(&state, &user.id, &dir).await?;
    let works = tokio::task::spawn_blocking(move || library::series_works_indexed(&dir, &q.name))
        .await
        .map_err(internal_error)?
        .map_err(|e| bad_request(format!("{e:#}")))?;
    let works = works.into_iter().map(|work| marks.entry_dto(&state, work));
    Ok(Json(works.collect()))
}

/// 作品に今設定されているシリーズを、作品のファイルから読む。
#[utoipa::path(
    post,
    path = "/api/library/series/lookup",
    tag = "library",
    request_body = LookupSeriesRequest,
    responses(
        (status = 200, description = "1件ごとのシリーズ(リクエストの順)", body = [WorkSeriesDto]),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn lookup(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<LookupSeriesRequest>,
) -> Result<Json<Vec<WorkSeriesDto>>, ApiError> {
    let read = move || {
        let works = req.paths.into_iter().map(|path| {
            let read = resolve_work(&state, &path)
                .map_err(|e| e.to_string())
                .and_then(|(work, _)| library::title_and_series(&work).map_err(|e| format!("{e:#}")));
            let (title, series, error) = match read {
                Ok((title, series)) => (title, series, None),
                Err(e) => (String::new(), None, Some(e)),
            };
            let (series, number) = series.map_or((None, None), |s| (Some(s.name), s.number));
            WorkSeriesDto {
                path,
                title,
                series,
                number,
                error,
            }
        });
        works.collect()
    };
    Ok(Json(tokio::task::spawn_blocking(read).await.map_err(internal_error)?))
}

/// 作品のシリーズと巻を設定する。
#[utoipa::path(
    put,
    path = "/api/library/series",
    tag = "library",
    request_body = SetSeriesRequest,
    responses(
        (status = 200, description = "1件ごとの結果(`key`はパス)。一部が失敗しても200を返す", body = SetSeriesResultsDto),
        (status = 400, description = "同じ作品が重複しています"),
        (status = 403, description = "権限がありません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update(
    _user: TasksAccess,
    State(state): State<AppState>,
    Json(req): Json<SetSeriesRequest>,
) -> Result<Json<SetSeriesResultsDto>, ApiError> {
    let mut seen = HashSet::new();
    if !req.works.iter().all(|work| seen.insert(work.path.as_str())) {
        return Err(bad_request("同じ作品が重複しています"));
    }
    run_to_end(async move {
        let mut results = Vec::with_capacity(req.works.len());
        for SetSeriesWork { path, number } in req.works {
            let series = Series::new(&req.series, number.as_deref());
            let error = set_one(&state, &path, series).await.err();
            results.push(SetSeriesResultDto { key: path, error });
        }
        Ok(Json(SetSeriesResultsDto { results }))
    })
    .await
}

async fn set_one(state: &AppState, path: &str, series: Option<Series>) -> Result<(), String> {
    let (work, root) = resolve_work(state, path).map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || {
        let staging = StagingDir::create_in(&root)?;
        set_series(&work, series.as_ref(), staging.path())
    })
    .await
    .map_err(|e| format!("処理が異常終了しました: {e}"))?
    .map_err(|e| format!("{e:#}"))
}

fn forbidden(message: String) -> ApiError {
    (axum::http::StatusCode::FORBIDDEN, message)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use serde_json::{Value, json};
    use tower::ServiceExt;

    use super::*;
    use fetchtrove::model::{PageImage, ScrapedWork, WorkMetadata};

    struct Fixture {
        state: AppState,
        dir: tempfile::TempDir,
        token: String,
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

        fn work(&self, title: &str) -> String {
            let path = self.dir.path().join(format!("{title}.cbz"));
            let work = ScrapedWork {
                metadata: WorkMetadata::new(title, ""),
                pages: vec![PageImage::in_memory(0, "1.png", b"page".to_vec())],
            };
            fetchtrove::cbz::write_work(&path, work).unwrap();
            path.display().to_string()
        }

        async fn request(&self, method: &str, uri: &str, body: Value) -> (StatusCode, Value) {
            let request = Request::builder()
                .method(method)
                .uri(uri)
                .header("cookie", format!("{}={}", crate::auth::SESSION_COOKIE, self.token))
                .header("content-type", "application/json")
                .body(Body::from(body.to_string()))
                .unwrap();
            let app = crate::router::build_api_router(self.state.clone());
            let response = app.oneshot(request).await.unwrap();
            let status = response.status();
            let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
            (status, serde_json::from_slice(&bytes).unwrap_or_default())
        }

        async fn get(&self, uri: &str) -> Value {
            let (status, body) = self.request("GET", uri, Value::Null).await;
            assert_eq!(status, StatusCode::OK, "{uri}: {body}");
            body
        }

        async fn list(&self) -> Value {
            let dir = urlencoding::encode(&self.dir()).into_owned();
            self.get(&format!("/library/series?dir={dir}")).await
        }

        async fn works(&self, name: &str) -> Value {
            let (dir, name) = (self.dir(), urlencoding::encode(name).into_owned());
            let dir = urlencoding::encode(&dir);
            self.get(&format!("/library/series/works?dir={dir}&name={name}")).await
        }

        async fn set(&self, series: &str, works: Value) -> Value {
            let body = json!({"series": series, "works": works});
            let (status, body) = self.request("PUT", "/library/series", body).await;
            assert_eq!(status, StatusCode::OK, "{body}");
            body["results"].clone()
        }
    }

    #[tokio::test]
    async fn a_series_can_be_set_listed_and_cleared() {
        let f = Fixture::new(true).await;
        let (a, b) = (f.work("a"), f.work("b"));
        f.work("c");
        assert_eq!(f.list().await, json!([]));

        let results = f
            .set(
                " 連載 ",
                json!([{"path": a, "number": "10"}, {"path": b, "number": "2"}]),
            )
            .await;
        assert_eq!(results, json!([{"key": a, "error": null}, {"key": b, "error": null}]));
        let list = f.list().await;
        assert_eq!((&list[0]["name"], &list[0]["count"]), (&json!("連載"), &json!(2)));
        let thumbnail = list[0]["thumbnailUrl"].as_str().unwrap();
        assert!(thumbnail.contains(&*urlencoding::encode(&b)), "{thumbnail}");

        let works = f.works("連載").await;
        let shown = |i: usize| (works[i]["path"].clone(), works[i]["seriesNumber"].clone());
        assert_eq!(shown(0), (json!(b), json!("2")));
        assert_eq!(shown(1), (json!(a), json!("10")));
        assert_eq!(works[0]["series"], "連載");
        let work = f.get(&format!("/work?path={}", urlencoding::encode(&b))).await;
        assert_eq!((&work["series"], &work["seriesNumber"]), (&json!("連載"), &json!("2")));

        f.set("", json!([{"path": b}])).await;
        assert_eq!(f.works("連載").await.as_array().unwrap().len(), 1);
        let missing = f.dir.path().join("無い.cbz").display().to_string();
        let (status, found) = f
            .request("POST", "/library/series/lookup", json!({"paths": [b, a, missing]}))
            .await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(
            found[0],
            json!({"path": b, "title": "b", "series": null, "number": null, "error": null})
        );
        assert_eq!(
            (&found[1]["series"], &found[1]["number"]),
            (&json!("連載"), &json!("10"))
        );
        assert!(found[2]["error"].is_string());
    }

    /// 失敗した作品があっても、残りは設定する。
    #[tokio::test]
    async fn failures_are_reported_per_work() {
        let f = Fixture::new(true).await;
        let outside = tempfile::tempdir().unwrap();
        let outside = outside.path().join("x.cbz").display().to_string();
        let missing = f.dir.path().join("無い.cbz").display().to_string();
        let work = f.work("a");
        let paths = [outside, f.dir(), missing, work.clone()];
        let works: Vec<_> = paths.iter().map(|path| json!({"path": path})).collect();
        let results = f.set("連載", json!(works)).await;
        let failed: Vec<_> = (0..4).map(|i| results[i]["error"].is_string()).collect();
        assert_eq!(failed, [true, true, true, false], "{results}");
        assert_eq!(f.works("連載").await[0]["path"], json!(work));

        let twice = json!({"series": "連載", "works": [{"path": work}, {"path": work}]});
        let (status, _) = f.request("PUT", "/library/series", twice).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
    }

    #[tokio::test]
    async fn setting_needs_the_tasks_permission_and_listing_an_allowed_folder() {
        let f = Fixture::new(false).await;
        let user = crate::users::list(&f.state.db).await.unwrap().remove(0);
        crate::permissions::replace_for_user(&f.state.db, &user.id, &[])
            .await
            .unwrap();
        let path = f.work("a");
        let set = json!({"series": "連載", "works": [{"path": path}]});
        let lookup = json!({"paths": [path]});
        let outside = tempfile::tempdir().unwrap();
        let outside = urlencoding::encode(&outside.path().display().to_string()).into_owned();
        for (method, uri, body) in [
            ("PUT", "/library/series".to_string(), set),
            ("POST", "/library/series/lookup".to_string(), lookup),
            ("GET", format!("/library/series?dir={outside}"), Value::Null),
            (
                "GET",
                format!("/library/series/works?dir={outside}&name=a"),
                Value::Null,
            ),
        ] {
            let (status, _) = f.request(method, &uri, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{method} {uri}");
        }
        assert_eq!(f.list().await, json!([]), "一覧はログインしていれば見られる");
    }
}
