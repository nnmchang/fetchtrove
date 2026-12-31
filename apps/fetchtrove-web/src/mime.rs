//! 画像・動画バイト列の先頭(マジックナンバー)からMIMEタイプを推定する。
//! cbz内のページファイル名の拡張子に頼らず、常に同じ方法で判定できる。

use fetchtrove::library::work_version;

/// サムネイル/ページ画像レスポンス共通の `Cache-Control`。作品を書き換えると
/// URLの版([`work_version`]等)が変わるので、1週間キャッシュさせる。仮想
/// スクロールで `<img>` が何度も再マウントされるため、ここをキャッシュ不可に
/// すると毎回フルで再取得/再デコードすることになり重くなる。
/// `private`にしているのは、これらの画像は認証必須のリソースであり、
/// 共有プロキシ/CDN等の中間キャッシュに乗せてよいものではないため
/// (`public`だとブラウザ以外の共有キャッシュにも保存されうる)。
pub const IMAGE_CACHE_CONTROL: &str = "private, max-age=604800";

/// 要求された版が今の作品と違うときの`Cache-Control`。
pub const NO_STORE: &str = "no-store";

/// 作品`path`のページの`Cache-Control`。`requested`(URLの`v`)が今の版と違えば、古い版の
/// URLで新しい中身がキャッシュされないよう、保存させない。読んでいる間に編集されることも
/// あるため、中身を読んだ(ファイルを開いた)後に呼ぶこと。
pub fn page_cache_control(path: &std::path::Path, requested: Option<&str>) -> &'static str {
    match requested {
        Some(requested) if work_version(path).ok().as_deref() != Some(requested) => NO_STORE,
        _ => IMAGE_CACHE_CONTROL,
    }
}

/// バイト列から弱いETagを計算する(内容が変われば値も変わる、というだけの
/// 軽量な整合性チェック用途。暗号強度は不要)。仮想スクロールで同じ画像へ
/// `<img>`が何度も再マウントされる際、`Cache-Control`の`max-age`内なら
/// ブラウザはそもそもリクエストを出さないが、強制リロードやキャッシュ
/// 追い出し後の再検証では毎回フルボディを転送してしまう。ETagがあれば
/// そこを304(ボディ無し)に落とせる。
pub fn etag_for(bytes: &[u8]) -> String {
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    bytes.hash(&mut hasher);
    format!("\"{:x}-{:x}\"", hasher.finish(), bytes.len())
}

/// 中身を読まずに、ファイル`path`の更新時刻とサイズからETagを作る。`tag`は
/// 同じファイルから取り出す別のもの(cbz内のページ番号等)を区別するための接頭辞。
///
/// [`etag_for`]は中身のハッシュなので、`If-None-Match`で304を返す場合でも
/// cbzを開いてページ全体を読む必要があった。こちらはstatだけで済むため、
/// 再検証では中身を読まずに304を返せる。ファイル(作品フォルダは対象外)で
/// なければ`None`(呼び出し側は[`etag_for`]にフォールバックする)。
pub fn etag_for_file(path: &std::path::Path, tag: &str) -> Option<String> {
    let version = path.is_file().then(|| work_version(path).ok())??;
    Some(format!("\"{tag}-{version}\""))
}

/// 画像の再検証に一致したときの`304 Not Modified`。
pub fn not_modified(etag: String) -> axum::response::Response {
    not_modified_with(etag, IMAGE_CACHE_CONTROL)
}

/// [`not_modified`]の、`Cache-Control`を指定する版。
pub fn not_modified_with(etag: String, cache_control: &'static str) -> axum::response::Response {
    use axum::response::IntoResponse;
    (
        axum::http::StatusCode::NOT_MODIFIED,
        [
            (axum::http::header::ETAG, etag),
            (axum::http::header::CACHE_CONTROL, cache_control.to_string()),
        ],
    )
        .into_response()
}

/// `If-None-Match`リクエストヘッダーに`etag`(または`*`)が含まれているか。
/// 含まれていれば呼び出し側は304を返せる。
pub fn if_none_match_matches(headers: &axum::http::HeaderMap, etag: &str) -> bool {
    headers
        .get(axum::http::header::IF_NONE_MATCH)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| v.split(',').any(|part| part.trim() == etag || part.trim() == "*"))
}

/// 画像だけでなく、動画ページ(`library::is_page_video_entry`
/// 参照)のバイト列も判定できるよう、画像判定に加えて動画のマジックナンバーも見る。
pub fn guess_media_mime(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        "image/jpeg"
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1A, b'\n']) {
        "image/png"
    } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        "image/gif"
    } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        "image/webp"
    } else if bytes.starts_with(&[0x1A, 0x45, 0xDF, 0xA3]) {
        // WebM/MatroskaのEBMLヘッダー。
        "video/webm"
    } else if bytes.len() >= 8 && &bytes[4..8] == b"ftyp" {
        // MP4(ISO Base Media File Format)の`ftyp`ボックス。
        "video/mp4"
    } else {
        "application/octet-stream"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::http::{HeaderMap, HeaderValue};

    #[test]
    fn guess_media_mime_recognizes_video_signatures() {
        let mut mp4 = vec![0u8; 4];
        mp4.extend_from_slice(b"ftypisom");
        assert_eq!(guess_media_mime(&mp4), "video/mp4");

        let webm = [0x1A, 0x45, 0xDF, 0xA3, 0x01, 0x02];
        assert_eq!(guess_media_mime(&webm), "video/webm");

        assert_eq!(guess_media_mime(b"not a known format"), "application/octet-stream");
    }

    #[test]
    fn etag_differs_for_different_content_and_matches_for_same_content() {
        let a = etag_for(b"hello");
        let b = etag_for(b"hello");
        let c = etag_for(b"world");
        assert_eq!(a, b, "同じ内容なら同じETag");
        assert_ne!(a, c, "違う内容なら違うETag");
    }

    #[test]
    fn etag_for_file_changes_with_the_file_and_tag_but_not_for_directories() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-etag-for-file-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("work.cbz");
        std::fs::write(&file, b"hello").unwrap();

        let page0 = etag_for_file(&file, "p0").unwrap();
        assert_eq!(etag_for_file(&file, "p0").unwrap(), page0, "変わっていなければ同じETag");
        assert_ne!(
            etag_for_file(&file, "p1").unwrap(),
            page0,
            "同じファイルでもページが違えば別のETag"
        );

        std::fs::write(&file, b"hello, world").unwrap();
        assert_ne!(etag_for_file(&file, "p0").unwrap(), page0, "書き換えればETagも変わる");

        assert!(etag_for_file(&dir, "p0").is_none(), "作品フォルダは対象外");
        assert!(etag_for_file(&dir.join("missing.cbz"), "p0").is_none());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn if_none_match_matches_exact_and_wildcard() {
        let etag = etag_for(b"hello");

        let mut headers = HeaderMap::new();
        headers.insert(axum::http::header::IF_NONE_MATCH, HeaderValue::from_str(&etag).unwrap());
        assert!(if_none_match_matches(&headers, &etag));

        let mut headers = HeaderMap::new();
        headers.insert(axum::http::header::IF_NONE_MATCH, HeaderValue::from_static("*"));
        assert!(if_none_match_matches(&headers, &etag));

        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::IF_NONE_MATCH,
            HeaderValue::from_static("\"other-etag\""),
        );
        assert!(!if_none_match_matches(&headers, &etag));

        let headers = HeaderMap::new();
        assert!(!if_none_match_matches(&headers, &etag), "ヘッダー自体が無ければfalse");
    }
}
