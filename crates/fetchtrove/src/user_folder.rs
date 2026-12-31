//! ユーザーがライブラリの直下に作る、名前を付けたフォルダ。
//!
//! 目印のファイル[`FOLDER_MARKER`]を直下に置いたフォルダだけを、サイドバーに出す。目印は
//! フォルダと一緒に動くので、ファイル管理ソフトで改名しても、DBを作り直しても残る。

use std::fmt;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use crate::download::sanitize_filename;
use crate::library::{COMIC_INFO_FILE_NAME, THUMBNAIL_CACHE_DIR};

/// フォルダの直下に置く目印。`.`始まりなので、ライブラリの走査には拾われない。
pub const FOLDER_MARKER: &str = ".fetchtrove-folder";

#[derive(Debug, PartialEq, Eq)]
pub enum FolderError {
    /// フォルダの名前に使えない。
    Invalid(String),
    /// 既にある。中身は、ディスク上の名前。
    Exists(String),
    NotFound(String),
    Write(String),
}

impl fmt::Display for FolderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::NotFound(msg) => f.write_str(msg),
            Self::Exists(name) => write!(f, "「{name}」は既にあります"),
            Self::Write(msg) => write!(f, "フォルダを変更できませんでした: {msg}"),
        }
    }
}

impl std::error::Error for FolderError {}

impl From<std::io::Error> for FolderError {
    fn from(e: std::io::Error) -> Self {
        Self::Write(e.to_string())
    }
}

/// `dir`の直下の、目印のあるフォルダの名前(順序は決まっていない)。`dir`が無ければ空。
pub fn list_folders(dir: &Path) -> std::io::Result<Vec<String>> {
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let mut names = Vec::new();
    for entry in entries {
        let entry = entry?;
        let Ok(name) = entry.file_name().into_string() else {
            continue;
        };
        if entry.file_type()?.is_dir() && !name.starts_with('.') && has_marker(&entry.path()) {
            names.push(name);
        }
    }
    Ok(names)
}

/// `dir`の直下にフォルダ`name`を作り、ディスク上の名前を返す。大文字・小文字などを区別しない
/// ファイルシステムでは、既にあるフォルダの名前が`name`と違うことがある。
///
/// 目印の無いフォルダが既にあれば、`adopt`のときだけ、中身を変えずに目印を置く。
/// `site_hosts`(収集した作品のフォルダになるホスト名)と同じ名前は使えない。
pub fn create_folder(dir: &Path, name: &str, adopt: bool, site_hosts: &[String]) -> Result<String, FolderError> {
    validate_name(name, site_hosts)?;
    // 出力先は最初の作品を保存するときに作られるため、ライブラリがまだ無いことがある。
    std::fs::create_dir_all(dir)?;
    let path = dir.join(name);
    match std::fs::create_dir(&path) {
        Ok(()) => {}
        Err(e) if e.kind() == ErrorKind::AlreadyExists => {
            if !path.is_dir() {
                return Err(FolderError::Invalid("同じ名前のファイルがあります".to_string()));
            }
            if path.join(COMIC_INFO_FILE_NAME).is_file() {
                return Err(FolderError::Invalid("同じ名前の作品があります".to_string()));
            }
            if !adopt || has_marker(&path) {
                return Err(FolderError::Exists(name_on_disk(&path)?));
            }
        }
        Err(e) => return Err(e.into()),
    }
    std::fs::write(path.join(FOLDER_MARKER), b"")?;
    name_on_disk(&path)
}

/// フォルダ`name`の目印だけを消す。フォルダと中の作品は残す。
pub fn unlist_folder(dir: &Path, name: &str) -> Result<(), FolderError> {
    Ok(std::fs::remove_file(require_folder(dir, name)?.join(FOLDER_MARKER))?)
}

/// フォルダ`name`を`new_name`に改名するときの、元のパスと新しいパス。名前が変わらなければ同じ
/// パスを返す。まだ何も変えない。
pub fn plan_rename(
    dir: &Path,
    name: &str,
    new_name: &str,
    site_hosts: &[String],
) -> Result<(PathBuf, PathBuf), FolderError> {
    let from = require_folder(dir, name)?;
    if new_name == name {
        return Ok((from.clone(), from));
    }
    validate_name(new_name, site_hosts)?;
    let to = dir.join(new_name);
    if to.symlink_metadata().is_ok() {
        // 大文字と小文字などを区別しないファイルシステムでは、その違いだけの名前は自分自身を指す。
        let is_same =
            std::fs::canonicalize(&to).is_ok_and(|to| std::fs::canonicalize(&from).is_ok_and(|from| from == to));
        if !is_same {
            return Err(FolderError::Exists(
                name_on_disk(&to).unwrap_or_else(|_| new_name.to_string()),
            ));
        }
    }
    Ok((from, to))
}

/// フォルダを、[`plan_rename`]で決めたパスに改名する。[`Renaming`](crate::folder_use::Renaming)を
/// 持って呼び、紐づく記録を直し終えるまで持ち続ける。
pub fn rename_folder(from: &Path, to: &Path) -> Result<(), FolderError> {
    // 作品の書き換え(ページの編集など)の途中で動かさない。
    let _lock = crate::page_edit::lock_works();
    crate::library::close_indexes_in(from);
    Ok(std::fs::rename(from, to)?)
}

/// フォルダ`name`([`list_folders`]が返す名前)のパス。
pub fn require_folder(dir: &Path, name: &str) -> Result<PathBuf, FolderError> {
    // 索引のキーはディスク上の名前なので、大文字・小文字だけが違う名前も断る。
    if list_folders(dir)?.iter().any(|listed| listed == name) {
        Ok(dir.join(name))
    } else {
        Err(FolderError::NotFound("フォルダが見つかりません".to_string()))
    }
}

/// 作品`work`の入っている、目印のあるフォルダの名前。
pub fn folder_of(dir: &Path, work: &Path) -> Option<String> {
    let mut parts = work.strip_prefix(dir).ok()?.iter();
    let name = parts.next()?;
    parts.next()?;
    has_marker(&dir.join(name)).then(|| name.to_str().map(str::to_string))?
}

/// 作品`work`を移して空になったフォルダを、`dir`の手前まで上へ順に消す。目印などのファイルが
/// 残っているフォルダは消さない。
pub fn remove_empty_parents(work: &Path, dir: &Path) {
    for parent in work.ancestors().skip(1) {
        if parent == dir || !parent.starts_with(dir) {
            return;
        }
        // どちらも、空でなければ失敗する。
        let _ = std::fs::remove_dir(parent.join(THUMBNAIL_CACHE_DIR));
        if std::fs::remove_dir(parent).is_err() {
            return;
        }
    }
}

fn has_marker(folder: &Path) -> bool {
    folder.join(FOLDER_MARKER).is_file()
}

fn name_on_disk(path: &Path) -> Result<String, FolderError> {
    let path = std::fs::canonicalize(path)?;
    let name = path.file_name().and_then(|name| name.to_str());
    name.map(str::to_string)
        .ok_or_else(|| FolderError::Invalid("フォルダの名前を読めません".to_string()))
}

fn validate_name(name: &str, site_hosts: &[String]) -> Result<(), FolderError> {
    let invalid = |msg: &str| Err(FolderError::Invalid(msg.to_string()));
    if name.is_empty() {
        return invalid("フォルダの名前を入力してください");
    }
    if sanitize_filename(name) != name {
        return invalid("フォルダの名前に使えない文字があるか、長すぎます");
    }
    let lower = name.to_lowercase();
    // `作品名.files`は、作品の添付ファイルのフォルダになる。
    if lower.ends_with(".cbz") || lower.ends_with(".files") {
        return invalid("「.cbz」「.files」で終わる名前は使えません");
    }
    let host = |s: &str| s.strip_prefix("www.").unwrap_or(s).to_string();
    if site_hosts.iter().any(|site| host(&site.to_lowercase()) == host(&lower)) {
        return invalid("収集した作品を保存するフォルダと同じ名前は使えません");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(path: PathBuf) -> PathBuf {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, b"x").unwrap();
        path
    }

    fn listed(dir: &Path) -> Vec<String> {
        let mut names = list_folders(dir).unwrap();
        names.sort();
        names
    }

    #[test]
    fn a_folder_is_created_listed_and_unlisted() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        assert_eq!(listed(&dir.join("無い")), [""; 0]);
        assert_eq!(create_folder(dir, "自炊", false, &[]).unwrap(), "自炊");
        assert_eq!(create_folder(dir, "同人誌", false, &[]).unwrap(), "同人誌");
        assert_eq!(listed(dir), ["同人誌", "自炊"]);
        assert_eq!(require_folder(dir, "自炊").unwrap(), dir.join("自炊"));

        let work = write(dir.join("自炊").join("a.cbz"));
        unlist_folder(dir, "自炊").unwrap();
        assert_eq!(listed(dir), ["同人誌"]);
        assert!(work.is_file());
        assert!(matches!(require_folder(dir, "自炊"), Err(FolderError::NotFound(_))));
        assert!(matches!(unlist_folder(dir, "自炊"), Err(FolderError::NotFound(_))));

        assert_eq!(create_folder(dir, "自炊", true, &[]).unwrap(), "自炊");
        assert_eq!(listed(dir), ["同人誌", "自炊"]);
    }

    #[test]
    fn the_first_folder_creates_the_library() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("無い");
        assert!(create_folder(&dir, "a/b", false, &[]).is_err());
        assert!(!dir.exists());
        assert_eq!(create_folder(&dir, "自炊", false, &[]).unwrap(), "自炊");
        assert_eq!(listed(&dir), ["自炊"]);
    }

    #[test]
    fn only_marked_direct_children_are_listed() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        write(dir.join("作者").join("a.cbz"));
        write(dir.join("a").join("b").join(FOLDER_MARKER));
        write(dir.join(".隠し").join(FOLDER_MARKER));
        write(dir.join(FOLDER_MARKER));
        assert_eq!(listed(dir), [""; 0]);
        for name in ["作者", "a/b", "..", ".", "", ".隠し"] {
            assert!(
                matches!(require_folder(dir, name), Err(FolderError::NotFound(_))),
                "{name}"
            );
        }
    }

    #[test]
    fn an_existing_folder_needs_adopt() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        let work = write(dir.join("作者").join("a.cbz"));
        let exists = Err(FolderError::Exists("作者".to_string()));
        assert_eq!(create_folder(dir, "作者", false, &[]), exists);
        assert_eq!(listed(dir), [""; 0]);
        assert_eq!(create_folder(dir, "作者", true, &[]).unwrap(), "作者");
        assert_eq!(std::fs::read(work).unwrap(), b"x");
        assert_eq!(create_folder(dir, "作者", false, &[]), exists);
        assert_eq!(create_folder(dir, "作者", true, &[]), exists);
        // 同じ名前のファイルは、フォルダとして扱わない。
        write(dir.join("ファイル"));
        assert!(matches!(
            create_folder(dir, "ファイル", true, &[]),
            Err(FolderError::Invalid(_))
        ));
    }

    #[test]
    fn unusable_names_are_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ライブラリ");
        std::fs::create_dir(&dir).unwrap();
        let hosts = ["example.com".to_string(), "www.other.example".to_string()];
        for name in [
            "",
            " a",
            "a/b",
            "a\\b",
            "..",
            ".a",
            "CON",
            "a.",
            "x.cbz",
            "X.CBZ",
            "作品.files",
            "example.com",
            "EXAMPLE.com",
            "www.example.com",
            "other.example",
        ] {
            assert!(
                matches!(create_folder(&dir, name, true, &hosts), Err(FolderError::Invalid(_))),
                "{name}"
            );
        }
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        assert_eq!(std::fs::read_dir(tmp.path()).unwrap().count(), 1);

        write(dir.join("作品").join("ComicInfo.xml"));
        assert!(matches!(
            create_folder(&dir, "作品", true, &hosts),
            Err(FolderError::Invalid(_))
        ));
        assert!(!dir.join("作品").join(FOLDER_MARKER).exists());
    }

    #[test]
    fn the_name_on_disk_is_used() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        create_folder(dir, "abc", false, &[]).unwrap();
        if dir.join("ABC").exists() {
            assert_eq!(
                create_folder(dir, "ABC", false, &[]),
                Err(FolderError::Exists("abc".to_string()))
            );
            assert_eq!(listed(dir), ["abc"]);
            unlist_folder(dir, "abc").unwrap();
            assert_eq!(create_folder(dir, "ABC", true, &[]).unwrap(), "abc");
        } else {
            assert_eq!(create_folder(dir, "ABC", false, &[]).unwrap(), "ABC");
        }
    }

    #[test]
    fn folder_of_looks_only_at_the_first_level() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path();
        create_folder(dir, "F", false, &[]).unwrap();
        write(dir.join("G").join("H").join(FOLDER_MARKER));
        let of = |path: PathBuf| folder_of(dir, &path);
        assert_eq!(of(dir.join("F").join("作者").join("a.cbz")).as_deref(), Some("F"));
        assert_eq!(of(dir.join("F").join("a.cbz")).as_deref(), Some("F"));
        assert_eq!(of(dir.join("G").join("H").join("a.cbz")), None);
        assert_eq!(of(dir.join("a.cbz")), None);
        assert_eq!(of(dir.join("F")), None);
        assert_eq!(folder_of(&dir.join("G"), &dir.join("F").join("a.cbz")), None);
    }

    #[test]
    fn empty_parents_are_removed_up_to_a_marked_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("ライブラリ");
        std::fs::create_dir(&dir).unwrap();
        create_folder(&dir, "F", false, &[]).unwrap();
        let author = dir.join("F").join("作者");
        std::fs::create_dir_all(author.join(".comic-scraper-thumbnails")).unwrap();
        remove_empty_parents(&author.join("a.cbz"), &dir);
        assert!(!author.exists());
        assert!(dir.join("F").is_dir());
        remove_empty_parents(&dir.join("F").join("a.cbz"), &dir);
        assert_eq!(listed(&dir), ["F"]);

        let other = write(dir.join("site").join("作者").join("b.cbz"));
        remove_empty_parents(&other.with_file_name("a.cbz"), &dir);
        assert!(other.is_file());
        std::fs::remove_file(&other).unwrap();
        remove_empty_parents(&other, &dir);
        assert!(!dir.join("site").exists());

        unlist_folder(&dir, "F").unwrap();
        remove_empty_parents(&dir.join("F").join("a.cbz"), &dir);
        assert!(dir.is_dir(), "ライブラリ自体は消さない");
        remove_empty_parents(&dir.join("a.cbz"), &dir);
        assert!(dir.is_dir());
    }
}
