//! 一覧のクリエイターのフォルダに出すアイコン画像の取得とキャッシュ。
//!
//! アイコンのURLは、取得元を担当するプラグインの宣言(`creator_page`・`creator_icon`)と
//! クリエイターのキーから組み立てる(`fetchtrove::library::creator_icon_url`)。
//! 画面から任意のURLを受け取って取りに行くことはしない。
//!
//! 取得した画像は作品のサムネイルと同じく縮小したJPEGにして、ライブラリのフォルダ直下の
//! [`CACHE_DIR`](`.`始まりなのでライブラリの走査では無視される)に置く。アイコンが無かった
//! (204・404・画像として読めない)ことも印のファイルで覚え、[`RETRY_MISSING_AFTER`]の間は
//! 取りに行かない(一覧を開くたびに取得元へ問い合わせないため)。通信の失敗は覚えない
//! (次に表示したときに改めて取りに行く)。

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use fetchtrove::http::Fetcher;
use fetchtrove::model::ScraperError;

/// アイコンのキャッシュを置くフォルダ(ライブラリのフォルダ直下)。
pub const CACHE_DIR: &str = ".comic-scraper-creator-icons";

/// アイコンが無かったクリエイターを、改めて取りに行くまでの間隔。
const RETRY_MISSING_AFTER: Duration = Duration::from_secs(24 * 60 * 60);

/// キャッシュのファイル名の最大バイト数(拡張子を除く)。
const MAX_NAME_BYTES: usize = 180;

/// `icon_url`のアイコンのキャッシュ(JPEG)と、アイコンが無かった印のファイルの場所。
fn cache_paths(dir: &Path, icon_url: &str) -> (PathBuf, PathBuf) {
    let without_scheme = icon_url.split_once("://").map_or(icon_url, |(_, rest)| rest);
    let mut name: String = without_scheme
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '.' || c == '-' {
                c
            } else {
                '_'
            }
        })
        .collect();
    name.truncate(MAX_NAME_BYTES);
    let cache = dir.join(CACHE_DIR);
    (cache.join(format!("{name}.jpg")), cache.join(format!("{name}.none")))
}

enum Cached {
    Hit(Vec<u8>),
    /// 最近取りに行って、アイコンが無かった。
    KnownMissing,
    Unknown,
}

fn cached(dir: &Path, icon_url: &str, now: SystemTime) -> Cached {
    let (image, missing) = cache_paths(dir, icon_url);
    if let Ok(bytes) = std::fs::read(&image) {
        return Cached::Hit(bytes);
    }
    let recently_missing = std::fs::metadata(&missing)
        .and_then(|m| m.modified())
        .is_ok_and(|at| now.duration_since(at).unwrap_or_default() < RETRY_MISSING_AFTER);
    if recently_missing {
        Cached::KnownMissing
    } else {
        Cached::Unknown
    }
}

/// `bytes`を`path`へ書き切ってから置き換える(書きかけのファイルを読ませないため)。
fn write_atomically(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path.parent().unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    let tmp = tempfile::NamedTempFile::new_in(parent)?;
    std::fs::write(tmp.path(), bytes)?;
    tmp.persist(path).map_err(|e| e.error)?;
    Ok(())
}

/// 取得した本文を、キャッシュに置くJPEGにする(画像として読めなければ`None`)。
fn to_cached_image(body: &[u8]) -> Option<Vec<u8>> {
    if body.is_empty() {
        return None;
    }
    fetchtrove::library::resize_thumbnail(body)
}

/// `dir`のキャッシュにあればそれを、無ければ`fetcher`で取得して縮小・保存したものを返す。
/// アイコンが無い(最近無かった)・取得できなかったら`None`。通信を伴うため、非同期の
/// 文脈からは`spawn_blocking`で呼ぶこと。
pub fn load_or_fetch(fetcher: &Fetcher, dir: &Path, icon_url: &str) -> Option<Vec<u8>> {
    load_or_fetch_with(dir, icon_url, SystemTime::now(), |url| {
        fetcher.get_bytes(url, &|| false)
    })
}

fn load_or_fetch_with(
    dir: &Path,
    icon_url: &str,
    now: SystemTime,
    fetch: impl FnOnce(&str) -> Result<Vec<u8>, ScraperError>,
) -> Option<Vec<u8>> {
    match cached(dir, icon_url, now) {
        Cached::Hit(bytes) => return Some(bytes),
        Cached::KnownMissing => return None,
        Cached::Unknown => {}
    }
    let (image_path, missing_path) = cache_paths(dir, icon_url);
    let image = match fetch(icon_url) {
        Ok(body) => to_cached_image(&body),
        Err(ScraperError::NotFound(_)) => None,
        Err(e) => {
            // 一時的な失敗かもしれないので、無かったとは覚えない。
            crate::logging::log(&format!(
                "警告: クリエイターのアイコンを取得できませんでした({icon_url}): {e}"
            ));
            return None;
        }
    };
    let saved = match &image {
        Some(bytes) => write_atomically(&image_path, bytes).map(|()| {
            let _ = std::fs::remove_file(&missing_path);
        }),
        None => write_atomically(&missing_path, b""),
    };
    if let Err(e) = saved {
        crate::logging::log(&format!(
            "警告: クリエイターのアイコンのキャッシュを保存できませんでした({}): {e}",
            dir.display()
        ));
    }
    image
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    /// 1x1ピクセルのPNG。
    const TINY_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 0, 0, 181, 28,
        12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1, 39, 24, 227, 102, 0, 0, 0, 0,
        73, 69, 78, 68, 174, 66, 96, 130,
    ];
    const URL: &str = "https://creators.example/icons/alpha/424212";

    #[test]
    fn a_fetched_icon_is_cached_as_jpeg_and_not_fetched_again() {
        let dir = tempfile::tempdir().unwrap();
        let calls = Cell::new(0);
        let fetch = |_: &str| {
            calls.set(calls.get() + 1);
            Ok(TINY_PNG.to_vec())
        };
        let now = SystemTime::now();
        let first = load_or_fetch_with(dir.path(), URL, now, fetch).unwrap();
        assert!(first.starts_with(&[0xFF, 0xD8]), "JPEGにして保存する");
        let second = load_or_fetch_with(dir.path(), URL, now, |_| unreachable!("キャッシュから返す"));
        assert_eq!(second, Some(first));
        assert_eq!(calls.get(), 1);
        assert!(
            dir.path()
                .join(CACHE_DIR)
                .join("creators.example_icons_alpha_424212.jpg")
                .is_file()
        );
    }

    #[test]
    fn a_missing_icon_is_remembered_for_a_while() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        // 204(本文なし)・404・画像でない本文は、どれも「無い」。
        for (i, result) in [
            Ok(Vec::new()),
            Err(ScraperError::NotFound("404".into())),
            Ok(b"<html>".to_vec()),
        ]
        .into_iter()
        .enumerate()
        {
            let url = format!("{URL}{i}");
            assert_eq!(load_or_fetch_with(dir.path(), &url, now, |_| result), None);
            assert_eq!(
                load_or_fetch_with(dir.path(), &url, now, |_| unreachable!("しばらく取りに行かない")),
                None
            );
            let later = now + RETRY_MISSING_AFTER + Duration::from_secs(1);
            let found = load_or_fetch_with(dir.path(), &url, later, |_| Ok(TINY_PNG.to_vec()));
            assert!(found.is_some(), "時間が経てば取り直す");
        }
    }

    #[test]
    fn a_network_failure_is_not_remembered() {
        let dir = tempfile::tempdir().unwrap();
        let now = SystemTime::now();
        let failed = load_or_fetch_with(dir.path(), URL, now, |_| Err(ScraperError::Network("timeout".into())));
        assert_eq!(failed, None);
        let retried = load_or_fetch_with(dir.path(), URL, now, |_| Ok(TINY_PNG.to_vec()));
        assert!(retried.is_some(), "次に表示したときに取り直す");
    }
}
