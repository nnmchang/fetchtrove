//! 作品の添付ファイルのzipの中の、圧縮された大きなファイル(動画等)を展開して
//! 置いておくキャッシュ(`handlers::attachments::page`)。
//!
//! 動画はブラウザがシークのたびに`Range`で一部分だけを要求するが、圧縮された
//! エントリは途中から読めない。要求のたびに先頭から展開し直さないよう、初回に
//! データフォルダ直下の[`CACHE_DIR_NAME`]へ展開しておき、以降はそのファイルを
//! 配信する。合計が[`CACHE_LIMIT_BYTES`]を超えたら、使われていないものから消す。

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

/// キャッシュのフォルダ名(データフォルダ直下)。
const CACHE_DIR_NAME: &str = "zip-cache";
/// キャッシュの合計の上限(バイト)。
const CACHE_LIMIT_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// 展開を1つずつにする(同じ動画への`Range`要求が並んで届いても、二重に展開しない)。
static EXTRACTING: Mutex<()> = Mutex::new(());

/// zip(`zip`)の中の`name`を展開したファイルのパス。まだ無ければ展開する。zipが
/// 書き換えられたら(更新日時・大きさが変われば)別のファイルとして展開し直す。
pub fn extracted(data_dir: &Path, zip: &Path, name: &str) -> anyhow::Result<PathBuf> {
    let dir = data_dir.join(CACHE_DIR_NAME);
    let path = dir.join(cache_file_name(zip, name)?);
    let _guard = EXTRACTING.lock().unwrap_or_else(|e| e.into_inner());
    if path.is_file() {
        // 使った順に消せるよう、使うたびに更新日時を進める。
        if let Ok(file) = std::fs::File::options().write(true).open(&path) {
            let _ = file.set_modified(SystemTime::now());
        }
        return Ok(path);
    }
    std::fs::create_dir_all(&dir)?;
    let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
    fetchtrove::library::copy_zip_media(zip, name, &mut tmp)?;
    tmp.persist(&path).map_err(|e| e.error)?;
    prune(&dir, &path);
    Ok(path)
}

/// キャッシュのファイル名。zipのパス・更新日時・大きさとエントリ名から作り、
/// 拡張子はエントリのもの(配信時のContent-Typeの判定に使う)にする。
fn cache_file_name(zip: &Path, name: &str) -> anyhow::Result<String> {
    use std::hash::{Hash, Hasher};
    let meta = std::fs::metadata(zip)?;
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    zip.hash(&mut hasher);
    meta.len().hash(&mut hasher);
    meta.modified()?.hash(&mut hasher);
    name.hash(&mut hasher);
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("bin");
    Ok(format!("{:016x}.{}", hasher.finish(), ext.to_ascii_lowercase()))
}

/// 合計が上限を超えていれば、更新日時の古いものから消す(`keep`は消さない)。
fn prune(dir: &Path, keep: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let meta = e.metadata().ok()?;
            meta.is_file().then_some(())?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, len, _)| len).sum();
    files.sort();
    for (_, len, path) in files {
        if total <= CACHE_LIMIT_BYTES {
            break;
        }
        if path != keep && std::fs::remove_file(&path).is_ok() {
            total -= len;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn extracts_once_and_reuses_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let zip_path = dir.path().join("a.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&zip_path).unwrap());
        zip.start_file("v/movie.mp4", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip.write_all(b"video body").unwrap();
        zip.finish().unwrap();

        let data_dir = dir.path().join("data");
        let first = extracted(&data_dir, &zip_path, "v/movie.mp4").unwrap();
        assert_eq!(std::fs::read(&first).unwrap(), b"video body");
        assert_eq!(first.extension().unwrap(), "mp4");
        assert_eq!(extracted(&data_dir, &zip_path, "v/movie.mp4").unwrap(), first);
        assert!(extracted(&data_dir, &zip_path, "missing.mp4").is_err());
    }
}
