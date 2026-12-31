//! 作品の添付ファイル(`<作品名>.files/`に置いた、ページ以外のファイル。
//! [`fetchtrove::cbz::files_dir_for`])の一覧と配信。
//!
//! 取得元の投稿に付いていたzip・rar・mp3等は作品のページには入れず、作品の隣に
//! そのまま置いている。それを作品の詳細画面・ビューアから保存できるようにし、
//! zipなら中の画像・動画・テキストを展開せずにその場で見られるようにする。
//! 外部リンクから保存したもの(同じフォルダに置く)は「外部コンテンツ」
//! (`handlers::external_links`)の側で表示するので、ここには含めない。

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use axum::Json;
use axum::extract::{Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library::{self, PageLocation, ZipMediaEntry};

use crate::auth::AuthUser;
use crate::external_downloads::{self, DownloadStatus};
use crate::handlers::external_links::ExternalMediaDto;
use crate::state::AppState;

/// 圧縮されたzip内のファイルを、展開してキャッシュ([`crate::zip_cache`])に置かずに
/// その場でメモリへ読んで返す大きさの上限(バイト)。画像・テキストはたいていこれに
/// 収まり、動画のように大きなものだけをキャッシュする。
const IN_MEMORY_LIMIT: u64 = 32 * 1024 * 1024;

#[derive(Deserialize, IntoParams)]
pub struct AttachmentsQuery {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentsDto {
    pub files: Vec<AttachmentDto>,
}

/// 添付ファイル1つ。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct AttachmentDto {
    pub name: String,
    pub size: u64,
    /// ファイル本体を保存するURL(`GET /api/work/attachment-file`)。
    pub file_url: String,
    /// 画面で表示できる画像・動画・テキスト(`GET /api/work/attachment-page`)。zipなら
    /// その中身、ファイル自体が画像・動画・テキストならそれ自体。それ以外は空。
    pub media: Vec<ExternalMediaDto>,
}

/// 作品(`path`)の添付ファイルのフォルダ。
fn files_dir(state: &AppState, path: &str) -> Result<PathBuf, (StatusCode, String)> {
    let work = state
        .library_roots
        .resolve(path)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    Ok(fetchtrove::cbz::files_dir_for(&work))
}

/// 添付ファイルのフォルダ`dir`の直下の`name`。別のフォルダを指す名前は拒否する。
fn attachment_path(dir: &Path, name: &str) -> Option<PathBuf> {
    let mut components = Path::new(name).components();
    match (components.next(), components.next()) {
        (Some(std::path::Component::Normal(_)), None) if !name.contains(['/', '\\']) => {}
        _ => return None,
    }
    let path = dir.join(name);
    // フォルダ内のシンボリックリンクで外へ出ていないことも確かめる。
    let real = path.canonicalize().ok()?;
    (real.starts_with(dir.canonicalize().ok()?) && real.is_file()).then_some(real)
}

fn is_media(name: &str) -> bool {
    library::is_page_image_entry(name) || library::is_page_video_entry(name) || library::is_saved_text_entry(name)
}

/// 音声の添付ファイルのContent-Type。画面でそのまま再生できるよう、保存用の
/// `application/octet-stream`の代わりに返す。音声でなければ`None`。
fn audio_mime(name: &str) -> Option<&'static str> {
    let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
    Some(match ext.as_str() {
        "mp3" => "audio/mpeg",
        "m4a" | "aac" => "audio/mp4",
        "wav" => "audio/wav",
        "ogg" | "oga" => "audio/ogg",
        "opus" => "audio/ogg; codecs=opus",
        "flac" => "audio/flac",
        _ => return None,
    })
}

fn is_zip(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

#[utoipa::path(
    get,
    path = "/api/work/attachments",
    tag = "work",
    params(AttachmentsQuery),
    responses(
        (status = 200, description = "作品の添付ファイル", body = AttachmentsDto),
        (status = 403, description = "許可されていないパスです"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<AttachmentsQuery>,
) -> Result<Json<AttachmentsDto>, (StatusCode, String)> {
    let dir = files_dir(&state, &q.path)?;
    let work = state
        .library_roots
        .resolve(&q.path)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;

    // 外部リンクから保存したもの(同じフォルダに置く)は除く。
    let links = tokio::task::spawn_blocking(move || library::external_links(&work).unwrap_or_default())
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    let external: HashSet<PathBuf> = external_downloads::get_many(&state.db, &links)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .into_values()
        .filter(|r| r.status == DownloadStatus::Done)
        .filter_map(|r| r.file_path)
        .collect();

    let encoded_path = urlencoding::encode(&q.path).into_owned();
    let files = tokio::task::spawn_blocking(move || list_files(&dir, &external, &encoded_path))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(Json(AttachmentsDto { files }))
}

/// `dir`直下のファイル(`external`を除く)を名前順に並べる。中身を読めないzipも、
/// ファイルとしては一覧に出す。
fn list_files(dir: &Path, external: &HashSet<PathBuf>, encoded_path: &str) -> Vec<AttachmentDto> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut files: Vec<(String, u64)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let meta = e.metadata().ok()?;
            let name = e.file_name().into_string().ok()?;
            // 書き出し途中の一時ファイル(`.`始まり)とフォルダ(外部リンクから保存したもの)は除く。
            (meta.is_file() && !name.starts_with('.') && !external.contains(&e.path())).then_some((name, meta.len()))
        })
        .collect();
    files.sort();
    files
        .into_iter()
        .map(|(name, size)| {
            let encoded_name = urlencoding::encode(&name).into_owned();
            let page_url = |entry: &str| {
                format!(
                    "/api/work/attachment-page?path={encoded_path}&file={encoded_name}&entry={}",
                    urlencoding::encode(entry)
                )
            };
            let media = if is_zip(&name) {
                library::zip_media(&dir.join(&name))
                    .unwrap_or_default()
                    .into_iter()
                    .map(|m| ExternalMediaDto {
                        url: page_url(&m.relative),
                        name: m.relative,
                        is_wide: m.is_wide,
                        is_video: m.is_video,
                        is_text: m.is_text,
                    })
                    .collect()
            } else if is_media(&name) {
                vec![ExternalMediaDto {
                    url: page_url(""),
                    name: name.clone(),
                    is_wide: false,
                    is_video: library::is_page_video_entry(&name),
                    is_text: library::is_saved_text_entry(&name),
                }]
            } else {
                Vec::new()
            };
            AttachmentDto {
                file_url: format!("/api/work/attachment-file?path={encoded_path}&file={encoded_name}"),
                name,
                size,
                media,
            }
        })
        .collect()
}

#[derive(Deserialize, IntoParams)]
pub struct AttachmentFileQuery {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
    /// 添付ファイルの名前。
    pub file: String,
}

#[utoipa::path(
    get,
    path = "/api/work/attachment-file",
    tag = "work",
    params(AttachmentFileQuery),
    responses(
        (status = 200, description = "添付ファイルの本体"),
        (status = 206, description = "`Range`で要求された部分"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn file(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<AttachmentFileQuery>,
    headers: HeaderMap,
) -> Response {
    let dir = match files_dir(&state, &q.path) {
        Ok(dir) => dir,
        Err(e) => return e.into_response(),
    };
    let Some(path) = attachment_path(&dir, &q.file) else {
        return (StatusCode::NOT_FOUND, "ファイルが見つかりません").into_response();
    };
    let len = match std::fs::metadata(&path) {
        Ok(meta) => meta.len(),
        Err(e) => return (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    };
    let location = PageLocation {
        file_name: q.file.clone(),
        file: path,
        offset: 0,
        len,
    };
    let mut response = crate::range::serve_location(location, &headers).await;
    // 制御文字混入時のヘッダーインジェクション対策(`work::download_work`と同じ)。
    let file_name: String = q.file.chars().filter(|c| !c.is_control()).collect();
    let disposition = format!(
        "attachment; filename=\"{}\"; filename*=UTF-8''{}",
        file_name.replace('"', "'").replace(|c: char| !c.is_ascii(), "_"),
        urlencoding::encode(&file_name)
    );
    let response_headers = response.headers_mut();
    response_headers.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static(audio_mime(&q.file).unwrap_or("application/octet-stream")),
    );
    if let Ok(value) = HeaderValue::from_str(&disposition) {
        response_headers.insert(header::CONTENT_DISPOSITION, value);
    }
    response
}

#[derive(Deserialize, IntoParams)]
pub struct AttachmentPageQuery {
    /// 作品のパス(`/api/work`の`path`と同じ)。
    pub path: String,
    /// 添付ファイルの名前。
    pub file: String,
    /// zipの中のファイルのパス。添付ファイル自体が画像・動画・テキストなら空。
    #[serde(default)]
    pub entry: String,
}

/// 添付ファイル(またはzipの中)の画像・動画・テキストを返す(`Range`に対応)。
#[utoipa::path(
    get,
    path = "/api/work/attachment-page",
    tag = "work",
    params(AttachmentPageQuery),
    responses(
        (status = 200, description = "画像・動画・テキストの本体"),
        (status = 206, description = "`Range`で要求された部分"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn page(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<AttachmentPageQuery>,
    headers: HeaderMap,
) -> Response {
    let dir = match files_dir(&state, &q.path) {
        Ok(dir) => dir,
        Err(e) => return e.into_response(),
    };
    let not_found = || (StatusCode::NOT_FOUND, "ファイルが見つかりません").into_response();
    let Some(path) = attachment_path(&dir, &q.file) else {
        return not_found();
    };
    let name = if q.entry.is_empty() {
        q.file.clone()
    } else {
        q.entry.clone()
    };
    let is_text = library::is_saved_text_entry(&name);

    let data_dir = state.data_dir.clone();
    let entry = q.entry.clone();
    let file_name = name.clone();
    let located = tokio::task::spawn_blocking(move || -> anyhow::Result<Located> {
        if entry.is_empty() {
            anyhow::ensure!(is_media(&file_name), "表示できるファイルではありません");
            let len = std::fs::metadata(&path)?.len();
            return Ok(Located::File(PageLocation {
                file_name,
                file: path,
                offset: 0,
                len,
            }));
        }
        match library::open_zip_media(&path, &entry)? {
            ZipMediaEntry::Stored(location) => Ok(Located::File(location)),
            ZipMediaEntry::Compressed { size } if size <= IN_MEMORY_LIMIT => {
                let mut bytes = Vec::with_capacity(size as usize);
                library::copy_zip_media(&path, &entry, &mut bytes)?;
                Ok(Located::Memory(bytes))
            }
            ZipMediaEntry::Compressed { .. } => {
                let file = crate::zip_cache::extracted(&data_dir, &path, &entry)?;
                let len = std::fs::metadata(&file)?.len();
                Ok(Located::File(PageLocation {
                    file_name,
                    file,
                    offset: 0,
                    len,
                }))
            }
        }
    })
    .await;

    let mut response = match located {
        Ok(Ok(Located::File(location))) => crate::range::serve_location(location, &headers).await,
        Ok(Ok(Located::Memory(bytes))) => serve_bytes(&name, bytes, &headers),
        Ok(Err(_)) => return not_found(),
        Err(e) => return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    };
    if is_text {
        // HTML等をブラウザに解釈させず、あくまでテキストとして扱わせる。
        response
            .headers_mut()
            .insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
    }
    response
}

/// 配信する中身の置き場所。
enum Located {
    File(PageLocation),
    Memory(Vec<u8>),
}

/// メモリに読んだ中身を返す(`Range`は無視して全体を返す。テキストの先頭だけの
/// 要求も、画面側は全体を受け取って切り詰める)。
fn serve_bytes(name: &str, bytes: Vec<u8>, headers: &HeaderMap) -> Response {
    let etag = crate::mime::etag_for(&bytes);
    let cache = (header::CACHE_CONTROL, crate::mime::IMAGE_CACHE_CONTROL.to_string());
    if crate::mime::if_none_match_matches(headers, &etag) {
        return (StatusCode::NOT_MODIFIED, [(header::ETAG, etag), cache]).into_response();
    }
    (
        [
            (header::CONTENT_TYPE, crate::range::media_mime(name).to_string()),
            (header::ETAG, etag),
            cache,
        ],
        bytes,
    )
        .into_response()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn audio_mime_covers_common_audio_files_only() {
        assert_eq!(audio_mime("NNN_part_2.m4a"), Some("audio/mp4"));
        assert_eq!(audio_mime("voice.MP3"), Some("audio/mpeg"));
        assert_eq!(audio_mime("pack.zip"), None);
        assert_eq!(audio_mime("noext"), None);
    }

    #[test]
    fn attachment_path_stays_directly_inside_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("作品.files");
        std::fs::create_dir_all(files.join("sub")).unwrap();
        std::fs::write(files.join("a.zip"), b"z").unwrap();
        std::fs::write(files.join("sub/b.png"), b"b").unwrap();
        std::fs::write(dir.path().join("secret.png"), b"s").unwrap();

        assert_eq!(
            attachment_path(&files, "a.zip"),
            Some(files.join("a.zip").canonicalize().unwrap())
        );
        for bad in ["../secret.png", "sub/b.png", "sub", "", "/etc/passwd", "missing.zip"] {
            assert_eq!(attachment_path(&files, bad), None, "{bad}");
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(dir.path().join("secret.png"), files.join("link.png")).unwrap();
            assert_eq!(attachment_path(&files, "link.png"), None, "リンクで外へ出られない");
        }
    }

    #[test]
    fn list_files_shows_zip_contents_and_leaves_out_external_downloads() {
        use std::io::Write;
        let dir = tempfile::tempdir().unwrap();
        let mut zip = zip::ZipWriter::new(std::fs::File::create(dir.path().join("set.zip")).unwrap());
        zip.start_file("set/movie.mp4", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"v").unwrap();
        zip.finish().unwrap();
        std::fs::write(dir.path().join("music.mp3"), b"m").unwrap();
        std::fs::write(dir.path().join("from-mega.rar"), b"r").unwrap();
        std::fs::write(dir.path().join(".partial.tmp"), b"t").unwrap();
        std::fs::create_dir(dir.path().join("mega-folder")).unwrap();
        let external = HashSet::from([dir.path().join("from-mega.rar")]);

        let files = list_files(dir.path(), &external, "p");
        let names: Vec<&str> = files.iter().map(|f| f.name.as_str()).collect();
        assert_eq!(names, ["music.mp3", "set.zip"]);
        assert!(files[0].media.is_empty());
        assert_eq!(files[1].media.len(), 1);
        assert!(files[1].media[0].is_video);
        assert_eq!(
            files[1].media[0].url,
            "/api/work/attachment-page?path=p&file=set.zip&entry=set%2Fmovie.mp4"
        );
        assert_eq!(files[1].file_url, "/api/work/attachment-file?path=p&file=set.zip");
    }
}
