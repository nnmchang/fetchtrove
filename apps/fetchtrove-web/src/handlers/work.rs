//! ビューア画面向けAPI: メタデータ(タイトル/ページ一覧)と1ページ配信。

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library;

use crate::auth::{AuthUser, PersonalLibraryAccess};
use crate::handlers::library::{self as library_handlers, LibraryFolderDto, WorkKindDto};
use crate::mime::{
    etag_for, etag_for_file, guess_media_mime, if_none_match_matches, not_modified_with, page_cache_control,
};
use crate::settings::{self, ViewerSettings};
use crate::state::AppState;

#[derive(Deserialize, IntoParams)]
pub struct WorkQuery {
    pub path: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkDto {
    /// 作品の版。ページを編集すると変わる。`PUT /api/work/pages`で使う。
    pub version: String,
    pub title: String,
    pub author: Option<String>,
    /// 概要文(`ComicInfo.xml`の`<Summary>`)。無ければ`None`。
    pub description: Option<String>,
    /// 取得元での掲載日時(タイムゾーン付きの日時、または日付だけ)。無ければ`None`。
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    /// 作品種別。`illustration`ならビューアはページ送りではなくギャラリー表示にする。
    pub kind: WorkKindDto,
    /// 一覧でこの作品が属する作者・クリエイターのフォルダ。取得元をフォルダに
    /// まとめない・作者やクリエイターが分からなければ`None`。
    pub library_folder: Option<LibraryFolderDto>,
    /// シリーズ名(`GET /api/library/series/works`の`name`)。無ければ`None`。
    pub series: Option<String>,
    /// シリーズの中での巻。無ければ`None`。
    pub series_number: Option<String>,
    pub pages: Vec<WorkPageDto>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkPageDto {
    pub index: usize,
    /// ページのファイル名(cbzなら中でのパス)。`PUT /api/work/pages`で使う。
    pub name: String,
    /// ページを取得するURL。作品が変わると変わる版(`v`)が付く。
    pub url: String,
    /// 横幅が高さより大きいページなら`true`。見開き自動判定
    /// (`ViewerPage.tsx`)がページ本体を先読みせずに使う。
    pub is_wide: bool,
    /// 動画ページなら`true`。`ViewerPage.tsx`が
    /// `<img>`ではなく`<video>`で描画するかどうかの判定に使う。
    pub is_video: bool,
}

#[utoipa::path(
    get,
    path = "/api/work",
    tag = "work",
    params(WorkQuery),
    responses(
        (status = 200, description = "タイトル・ページ一覧", body = WorkDto),
        (status = 403, description = "許可されていないパスです"),
        (status = 400, description = "読み取りに失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_work(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<WorkQuery>,
) -> Result<Json<WorkDto>, (StatusCode, String)> {
    let path = state
        .library_roots
        .resolve(&q.path)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let (version, info) = tokio::task::spawn_blocking(move || {
        // 版は先に読む。後だと、読む間に編集されたとき古い並びに新しい版が付き、その並びで
        // 編集できてしまう。
        let version = library::work_version(&path)?;
        anyhow::Ok((version, library::comic_info(&path)?))
    })
    .await
    .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
    .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

    let encoded_path = urlencoding::encode(&q.path).into_owned();
    let pages = info
        .pages
        .into_iter()
        .enumerate()
        .map(|(index, p)| WorkPageDto {
            index,
            name: p.name,
            url: format!("/api/work/page?path={encoded_path}&index={index}&v={version}"),
            is_wide: p.is_wide,
            is_video: p.is_video,
        })
        .collect();

    let library_folder = match info.source_url.as_deref() {
        Some(source_url) => library_handlers::library_folder_of(&state, source_url, info.author.as_deref()).await?,
        None => None,
    };

    let (series, series_number) = info.series.map_or((None, None), |s| (Some(s.name), s.number));
    Ok(Json(WorkDto {
        version,
        title: info.title,
        author: info.author,
        description: info.description,
        published_at: info.published_at,
        tags: info.tags,
        kind: info.kind.into(),
        library_folder,
        series,
        series_number,
        pages,
    }))
}

#[derive(Deserialize, IntoParams)]
pub struct DownloadWorkQuery {
    pub path: String,
    /// 作品フォルダをまとめる形式。省略時はzip。動画を含まない作品フォルダは、
    /// 漫画の閲覧アプリで開けるcbzでも受け取れる。
    #[serde(default)]
    #[param(inline)]
    pub format: Option<ArchiveFormat>,
}

#[derive(Deserialize, ToSchema, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum ArchiveFormat {
    Zip,
    Cbz,
}

#[utoipa::path(
    get,
    path = "/work/download",
    tag = "work",
    params(DownloadWorkQuery),
    responses(
        (status = 200, description = "作品のファイル。cbz(application/vnd.comicbook+zip)か、作品フォルダをまとめたzip(application/zip)"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = []), ("basic_auth" = [])),
)]
pub async fn download_work(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<DownloadWorkQuery>,
) -> Response {
    let path = match state.library_roots.resolve(&q.path) {
        Ok(path) => path,
        Err(e) => return (StatusCode::FORBIDDEN, e).into_response(),
    };
    // 制御文字混入時のヘッダーインジェクション対策(通常はライブラリ走査時に
    // 既に妥当なファイル名のはずだが、`Content-Disposition`に生で載せる
    // ため念のため除去する)。
    let mut file_name: String = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("work")
        .chars()
        .filter(|c| !c.is_control())
        .collect();

    // cbzはそのまま、作品フォルダはその場でzip(指定があればcbz)にまとめて返す。
    // どちらも数GBになりうるため、メモリには載せずファイルから少しずつ送る。
    let is_dir = path.is_dir();
    let wants_cbz = q.format == Some(ArchiveFormat::Cbz);
    let opened = tokio::task::spawn_blocking(move || -> std::io::Result<(std::fs::File, u64, bool)> {
        if is_dir {
            let as_cbz = wants_cbz && !library::folder_has_video(&path)?;
            // 名前の無い一時ファイル(閉じると消える)にzipを書き出してから送る。
            let archive = tempfile::tempfile()?;
            let len = fetchtrove::cbz::archive_work_dir(&path, &archive).map_err(std::io::Error::other)?;
            let mut archive = archive;
            std::io::Seek::rewind(&mut archive)?;
            Ok((archive, len, as_cbz))
        } else {
            let file = std::fs::File::open(&path)?;
            let len = file.metadata()?.len();
            Ok((file, len, true))
        }
    })
    .await;
    let (file, len, is_cbz) = match opened {
        Ok(Ok(opened)) => opened,
        Ok(Err(e)) => return (StatusCode::NOT_FOUND, e.to_string()).into_response(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if is_dir {
        file_name.push_str(if is_cbz { ".cbz" } else { ".zip" });
    }
    let content_type = if is_cbz {
        "application/vnd.comicbook+zip"
    } else {
        "application/zip"
    };
    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(tokio::fs::File::from_std(file)));

    let disposition = format!("attachment; filename=\"{}\"", file_name.replace('"', "'"));
    (
        [
            (header::CONTENT_TYPE, content_type.to_string()),
            (header::CONTENT_DISPOSITION, disposition),
            (header::CONTENT_LENGTH, len.to_string()),
        ],
        body,
    )
        .into_response()
}

#[derive(Deserialize, IntoParams)]
pub struct WorkPageQuery {
    pub path: String,
    pub index: usize,
    /// 作品の版(`GET /api/work`の`version`)。今の版と違えば、応答をキャッシュさせない。
    pub v: Option<String>,
}

#[utoipa::path(
    get,
    path = "/api/work/page",
    tag = "work",
    params(WorkPageQuery),
    responses(
        (status = 200, description = "ページ画像バイナリ(image/*)"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_work_page(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<WorkPageQuery>,
    headers: HeaderMap,
) -> Response {
    let path = match state.library_roots.resolve(&q.path) {
        Ok(path) => path,
        Err(e) => return (StatusCode::FORBIDDEN, e).into_response(),
    };
    // cbzのページは、cbz自体の更新時刻・サイズとページ番号からETagを作り、
    // ブラウザの再検証(`If-None-Match`)に一致すればcbzを開かずに304を返す。
    // 作品フォルダは(ページの書き換えでフォルダの更新時刻が変わらないため)
    // 従来どおり読み込んだ中身から作る。
    let index = q.index;
    let request_headers = headers.clone();
    let cache_control = {
        let (path, requested) = (path.clone(), q.v);
        move || page_cache_control(&path, requested.as_deref())
    };
    let cache_control_after_read = cache_control.clone();
    let result = tokio::task::spawn_blocking(move || {
        let file_etag = etag_for_file(&path, &format!("p{index:x}"));
        if let Some(etag) = file_etag.as_deref()
            && if_none_match_matches(&request_headers, etag)
        {
            return Ok(Page::NotModified(etag.to_string(), cache_control_after_read()));
        }
        library::open_page(&path, index).map(|content| match content {
            library::PageContent::Located(location) => Page::Located(location),
            library::PageContent::Loaded(page) => Page::Loaded(file_etag, page, cache_control_after_read()),
        })
    })
    .await;

    match result {
        Ok(Ok(Page::NotModified(etag, cache_control))) => not_modified_with(etag, cache_control),
        // 動画ページは全体を読み込まず、`Range`で要求された部分だけを返す。
        Ok(Ok(Page::Located(location))) => crate::range::serve_location_with(location, &headers, cache_control).await,
        Ok(Ok(Page::Loaded(file_etag, page, cache_control))) => {
            let etag = file_etag.unwrap_or_else(|| etag_for(&page.bytes));
            if if_none_match_matches(&headers, &etag) {
                return not_modified_with(etag, cache_control);
            }
            let mime = guess_media_mime(&page.bytes);
            (
                [
                    (header::CONTENT_TYPE, mime.to_string()),
                    (header::CACHE_CONTROL, cache_control.to_string()),
                    (header::ETAG, etag),
                ],
                page.bytes,
            )
                .into_response()
        }
        Ok(Err(e)) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// [`get_work_page`]がブロッキング処理の中で決めた結果。
enum Page {
    /// 再検証に一致した(中身は読んでいない)。ETagと`Cache-Control`。
    NotModified(String, &'static str),
    /// 動画ページの位置。
    Located(library::PageLocation),
    /// ファイルから作れた場合のETagと、読み込んだページ、`Cache-Control`。
    Loaded(Option<String>, library::WorkPage, &'static str),
}

/// 作品ごとのビューア表示設定(見開き/読み順など)を取得する。
/// 保存済みでなければ既定値を返す(初回オープン時はこれがそのまま
/// 使われる)。
#[utoipa::path(
    get,
    path = "/api/work/viewer-settings",
    tag = "work",
    params(WorkQuery),
    responses((status = 200, description = "保存済みでなければ既定値を返す", body = ViewerSettings)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn get_viewer_settings(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Query(q): Query<WorkQuery>,
) -> Result<Json<ViewerSettings>, StatusCode> {
    let settings = settings::get(&state.db, &user.id, &q.path)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(settings.unwrap_or_default()))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PutViewerSettingsRequest {
    pub path: String,
    #[serde(flatten)]
    pub settings: ViewerSettings,
}

#[utoipa::path(
    put,
    path = "/api/work/viewer-settings",
    tag = "work",
    request_body = PutViewerSettingsRequest,
    responses((status = 204, description = "保存しました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn put_viewer_settings(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Json(req): Json<PutViewerSettingsRequest>,
) -> Result<StatusCode, StatusCode> {
    settings::set(&state.db, &user.id, &req.path, req.settings)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}
