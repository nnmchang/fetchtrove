//! 動画ページを`Range`リクエスト(部分取得)付きで配信する。
//!
//! ブラウザの`<video>`は、再生開始時やシーク時に`Range: bytes=...`で必要な
//! 部分だけを要求し、`206 Partial Content`が返らないとシークできない
//! (Safariは再生自体を拒否することがある)。数百MB〜数GBの動画を毎回全体
//! 読み込むわけにもいかないため、[`library::open_page`]が返す位置
//! ([`PageLocation`])から、要求された範囲だけをファイルから読んで返す。
//!
//! 対応するのは単一の範囲だけ(`bytes=0-99,200-299`のような複数範囲は
//! ブラウザの動画再生では使われないため、全体を`200`で返す)。

use axum::body::Body;
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use fetchtrove::library::PageLocation;
use tokio::io::{AsyncReadExt, AsyncSeekExt};

use crate::mime::{IMAGE_CACHE_CONTROL, NO_STORE};

/// `Range`ヘッダーの解釈結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ByteRange {
    /// 全体を返す(`Range`無し・解釈できない・複数範囲)。
    Full,
    /// `start..=end`(両端を含む)を返す。
    Partial { start: u64, end: u64 },
    /// 範囲が中身の外にある(`416 Range Not Satisfiable`)。
    Unsatisfiable,
}

/// `Range`ヘッダーの値を、長さ`len`の中身に対して解釈する(RFC 9110 14.1.2)。
pub fn parse_range(value: Option<&str>, len: u64) -> ByteRange {
    let Some(spec) = value.and_then(|v| v.trim().strip_prefix("bytes=")) else {
        return ByteRange::Full;
    };
    if spec.contains(',') {
        return ByteRange::Full;
    }
    let Some((first, last)) = spec.trim().split_once('-') else {
        return ByteRange::Full;
    };
    let (first, last) = (first.trim(), last.trim());
    let parse = |s: &str| s.parse::<u64>().ok();

    if first.is_empty() {
        // `bytes=-N`: 末尾のNバイト。
        return match parse(last) {
            Some(0) => ByteRange::Unsatisfiable,
            Some(_) if len == 0 => ByteRange::Unsatisfiable,
            Some(n) => ByteRange::Partial {
                start: len.saturating_sub(n),
                end: len - 1,
            },
            None => ByteRange::Full,
        };
    }
    let Some(start) = parse(first) else {
        return ByteRange::Full;
    };
    if start >= len {
        return ByteRange::Unsatisfiable;
    }
    let end = if last.is_empty() {
        len - 1
    } else {
        match parse(last) {
            Some(end) if end >= start => end.min(len - 1),
            // 終端が始端より前の指定は構文として無効なので、`Range`を無視する。
            _ => return ByteRange::Full,
        }
    };
    ByteRange::Partial { start, end }
}

/// 動画ページのETag。中身を読まずに作れるよう、実ファイルの更新時刻と
/// 中身の位置・長さから作る(作品を書き直せば更新時刻が変わる)。
fn etag_for_location(location: &PageLocation, mtime_nanos: u128) -> String {
    format!("\"v-{mtime_nanos:x}-{:x}-{:x}\"", location.offset, location.len)
}

/// 拡張子からのContent-Type。作品内の動画ページのほか、外部リンクから保存した
/// 画像・動画・テキスト(`handlers::external_links::page`)もここから返す。
/// テキストは文字コードが分からないため`charset`を付けない(画面側で判別する)。
pub(crate) fn media_mime(file_name: &str) -> &'static str {
    if fetchtrove::library::is_saved_text_entry(file_name) {
        return "text/plain";
    }
    match file_name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("webm") => "video/webm",
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("png") => "image/png",
        Some("gif") => "image/gif",
        Some("webp") => "image/webp",
        Some("bmp") => "image/bmp",
        Some("avif") => "image/avif",
        _ => "video/mp4",
    }
}

/// `location`の中身を、`headers`の`Range`/`If-None-Match`/`If-Range`に
/// 従って返す。
pub async fn serve_location(location: PageLocation, headers: &HeaderMap) -> Response {
    serve_location_with(location, headers, || IMAGE_CACHE_CONTROL).await
}

/// [`serve_location`]の、`Cache-Control`を指定する版。`cache_control`は、ファイルを開いた後に
/// ブロッキング用のスレッドで呼ぶ([`crate::mime::page_cache_control`]参照)。
pub async fn serve_location_with(
    location: PageLocation,
    headers: &HeaderMap,
    cache_control: impl FnOnce() -> &'static str + Send + 'static,
) -> Response {
    let mut file = match tokio::fs::File::open(&location.file).await {
        Ok(file) => file,
        Err(e) => return (StatusCode::NOT_FOUND, e.to_string()).into_response(),
    };
    let cache_control = tokio::task::spawn_blocking(cache_control).await.unwrap_or(NO_STORE);
    let mtime_nanos = file
        .metadata()
        .await
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let etag = etag_for_location(&location, mtime_nanos);
    if crate::mime::if_none_match_matches(headers, &etag) {
        let mut response = (StatusCode::NOT_MODIFIED, [(header::ETAG, etag)]).into_response();
        if cache_control == NO_STORE {
            response
                .headers_mut()
                .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
        }
        return response;
    }

    // `If-Range`が今のETagと一致しない(=ブラウザが持っている断片が古い)
    // 場合は、部分ではなく全体を返す。
    let if_range_matches = headers
        .get(header::IF_RANGE)
        .and_then(|v| v.to_str().ok())
        .is_none_or(|v| v.trim() == etag);
    let range_header = headers.get(header::RANGE).and_then(|v| v.to_str().ok());
    let range = if if_range_matches {
        parse_range(range_header, location.len)
    } else {
        ByteRange::Full
    };

    let (status, start, count) = match range {
        ByteRange::Full => (StatusCode::OK, 0, location.len),
        ByteRange::Partial { start, end } => (StatusCode::PARTIAL_CONTENT, start, end - start + 1),
        ByteRange::Unsatisfiable => {
            return (
                StatusCode::RANGE_NOT_SATISFIABLE,
                [(header::CONTENT_RANGE, format!("bytes */{}", location.len))],
            )
                .into_response();
        }
    };

    if let Err(e) = file.seek(std::io::SeekFrom::Start(location.offset + start)).await {
        return (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response();
    }
    let body = Body::from_stream(tokio_util::io::ReaderStream::new(file.take(count)));

    let mut response = Response::new(body);
    *response.status_mut() = status;
    let response_headers = response.headers_mut();
    let mut set = |name, value: String| {
        if let Ok(value) = HeaderValue::from_str(&value) {
            response_headers.insert(name, value);
        }
    };
    set(header::CONTENT_TYPE, media_mime(&location.file_name).to_string());
    set(header::CONTENT_LENGTH, count.to_string());
    set(header::ACCEPT_RANGES, "bytes".to_string());
    set(header::ETAG, etag);
    set(header::CACHE_CONTROL, cache_control.to_string());
    if status == StatusCode::PARTIAL_CONTENT {
        set(
            header::CONTENT_RANGE,
            format!("bytes {start}-{}/{}", start + count - 1, location.len),
        );
    }
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_range_handles_the_usual_forms() {
        assert_eq!(parse_range(None, 100), ByteRange::Full);
        assert_eq!(
            parse_range(Some("bytes=0-"), 100),
            ByteRange::Partial { start: 0, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=10-19"), 100),
            ByteRange::Partial { start: 10, end: 19 }
        );
        assert_eq!(
            parse_range(Some("bytes=90-500"), 100),
            ByteRange::Partial { start: 90, end: 99 },
            "終端が長さを超えたら末尾までに丸める"
        );
        assert_eq!(
            parse_range(Some("bytes=-30"), 100),
            ByteRange::Partial { start: 70, end: 99 }
        );
        assert_eq!(
            parse_range(Some("bytes=-500"), 100),
            ByteRange::Partial { start: 0, end: 99 }
        );
    }

    #[test]
    fn parse_range_rejects_or_ignores_bad_ranges() {
        assert_eq!(parse_range(Some("bytes=100-"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=-0"), 100), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=0-"), 0), ByteRange::Unsatisfiable);
        assert_eq!(parse_range(Some("bytes=20-10"), 100), ByteRange::Full);
        assert_eq!(
            parse_range(Some("bytes=0-9,20-29"), 100),
            ByteRange::Full,
            "複数範囲は全体を返す"
        );
        assert_eq!(parse_range(Some("items=0-9"), 100), ByteRange::Full);
        assert_eq!(parse_range(Some("bytes=abc"), 100), ByteRange::Full);
    }

    async fn body_of(response: Response) -> Vec<u8> {
        axum::body::to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap()
            .to_vec()
    }

    /// 中身が`file`内の途中(cbzの無圧縮エントリを想定)にある場合も、要求された
    /// 範囲だけが正しく切り出されること。
    #[tokio::test]
    async fn serve_location_returns_the_requested_slice_of_the_embedded_content() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-web-test-range-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("work.cbz");
        std::fs::write(&file, b"HEADER0123456789TRAILER").unwrap();
        let location = PageLocation {
            file_name: "001.mp4".into(),
            file,
            offset: 6,
            len: 10,
        };

        let full = serve_location(location.clone(), &HeaderMap::new()).await;
        assert_eq!(full.status(), StatusCode::OK);
        assert_eq!(full.headers()[header::ACCEPT_RANGES], "bytes");
        assert_eq!(full.headers()[header::CONTENT_TYPE], "video/mp4");
        let etag = full.headers()[header::ETAG].clone();
        assert_eq!(body_of(full).await, b"0123456789");

        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=2-5"));
        let partial = serve_location(location.clone(), &headers).await;
        assert_eq!(partial.status(), StatusCode::PARTIAL_CONTENT);
        assert_eq!(partial.headers()[header::CONTENT_RANGE], "bytes 2-5/10");
        assert_eq!(partial.headers()[header::CONTENT_LENGTH], "4");
        assert_eq!(body_of(partial).await, b"2345");

        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=10-"));
        let unsatisfiable = serve_location(location.clone(), &headers).await;
        assert_eq!(unsatisfiable.status(), StatusCode::RANGE_NOT_SATISFIABLE);
        assert_eq!(unsatisfiable.headers()[header::CONTENT_RANGE], "bytes */10");

        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, etag.clone());
        assert_eq!(
            serve_location(location.clone(), &headers).await.status(),
            StatusCode::NOT_MODIFIED
        );

        // `If-Range`が古いETagなら、部分ではなく全体を返す。
        let mut headers = HeaderMap::new();
        headers.insert(header::RANGE, HeaderValue::from_static("bytes=2-5"));
        headers.insert(header::IF_RANGE, HeaderValue::from_static("\"stale\""));
        let stale = serve_location(location, &headers).await;
        assert_eq!(stale.status(), StatusCode::OK);
        assert_eq!(body_of(stale).await, b"0123456789");

        std::fs::remove_dir_all(&dir).ok();
    }
}
