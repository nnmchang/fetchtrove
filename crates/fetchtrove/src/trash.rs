//! 作品のゴミ箱への移動と復元。
//!
//! 許可ルート直下の[`TRASH_DIR_NAME`]の下の、項目ごとのフォルダ`<ID>/`に、作品
//! (`work/<元の名前>`)・付随するファイル(`files/`)・一覧用のサムネイル(`thumbnail.jpg`)を
//! 置く。`.`始まりなので、ライブラリの走査には拾われない。
//!
//! どちらの向きも、付随するファイル→作品の順に移す。作品の移動が最後なので、途中で
//! 止まっても、作品がどちらにあるかだけで完了か差し戻しかを決められる([`settle`])。

use std::fmt;
use std::io::{ErrorKind, Read};
use std::path::{Path, PathBuf};

use crate::append::{WORK_NOT_FOUND, work_exists};
use crate::cbz;
use crate::library;
use crate::page_edit::lock_works;

/// 許可ルート直下に作る、ゴミ箱の隠しフォルダ。
pub const TRASH_DIR_NAME: &str = ".fetchtrove-trash";

const WORK_DIR: &str = "work";
const FILES_DIR: &str = "files";
/// 項目のフォルダに置く、作品の一覧用のサムネイル。
pub const THUMBNAIL_FILE_NAME: &str = "thumbnail.jpg";

#[derive(Debug)]
pub enum TrashError {
    /// 作品が、移す元に無い。
    NotFound(String),
    Write(String),
}

impl fmt::Display for TrashError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(msg) => f.write_str(msg),
            Self::Write(msg) => write!(f, "作品を移動できませんでした: {msg}"),
        }
    }
}

impl std::error::Error for TrashError {}

impl From<std::io::Error> for TrashError {
    fn from(e: std::io::Error) -> Self {
        Self::Write(e.to_string())
    }
}

/// `work`を、付随するファイルごと`trash_dir`(項目ごとに別のフォルダ。無ければ作る)へ移す。
/// 返り値は容量(バイト)。索引からは消さないので、続けて[`library::unindex_work`]を呼ぶこと。
///
/// 失敗したら、移した分を元に戻す。
pub fn move_to_trash(work: &Path, trash_dir: &Path) -> Result<u64, TrashError> {
    let _lock = lock_works();
    let name = work.file_name().filter(|_| work_exists(work));
    let name = name.ok_or_else(|| TrashError::NotFound(WORK_NOT_FOUND.to_string()))?;
    let files = cbz::files_dir_for(work);
    let (work_dir, trashed_files) = (trash_dir.join(WORK_DIR), trash_dir.join(FILES_DIR));
    if trashed_work(trash_dir)?.is_some() {
        return Err(TrashError::Write("ゴミ箱の移動先が使われています".to_string()));
    }

    let moved = std::fs::create_dir_all(&work_dir).and_then(|()| {
        let has_files = files.is_dir();
        if has_files {
            move_tree(trash_dir, &files, &trashed_files, FILES_DIR)?;
        }
        move_tree(trash_dir, work, &work_dir.join(name), WORK_DIR).map_err(|e| {
            if has_files {
                put_back(trash_dir, &trashed_files, &files, e)
            } else {
                e
            }
        })
    });
    if let Err(e) = moved {
        remove_empty_dirs(trash_dir);
        return Err(e.into());
    }
    keep_thumbnail(work, trash_dir);
    Ok(tree_size(&work_dir) + tree_size(&trashed_files))
}

/// `work`をゴミ箱の項目`trash_dir`へ移したときの、作品のパス。
pub fn trashed_path(trash_dir: &Path, work: &Path) -> PathBuf {
    trash_dir.join(WORK_DIR).join(work.file_name().unwrap_or_default())
}

/// 記録されたパスが、ゴミ箱の中を指すか(別の環境で記録された、`\`区切りのパスも含む)。
pub(crate) fn is_in_trash(recorded: &str) -> bool {
    recorded.split(['/', '\\']).any(|element| element == TRASH_DIR_NAME)
}

/// `original`か、空いていなければ` (2)`からの番号を付けたパス。同じ名前のcbz・作品フォルダ・
/// `作品名.files`のどれか1つでもあれば、空いていないとみなす。
pub fn free_restore_path(original: &Path) -> PathBuf {
    let name = original.file_name().unwrap_or_default().to_string_lossy();
    let (stem, ext) = match name.len().checked_sub(4).and_then(|at| name.split_at_checked(at)) {
        Some((stem, ext)) if ext.eq_ignore_ascii_case(".cbz") => (stem, ext),
        _ => (&*name, ""),
    };
    let is_free = |stem: &str| {
        [ext, "", ".cbz", ".files", &format!("{ext}.files")]
            .iter()
            .all(|suffix| !cbz::is_occupied(&original.with_file_name(format!("{stem}{suffix}"))))
    };
    if is_free(stem) {
        return original.to_path_buf();
    }
    (2u32..)
        .map(|n| format!("{stem} ({n})"))
        .find(|stem| is_free(stem))
        .map(|stem| original.with_file_name(format!("{stem}{ext}")))
        .expect("番号は尽きない")
}

/// `trash_dir`の作品を、付随するファイルごと`target`([`free_restore_path`]で決めたパス)へ
/// 戻す。索引には足さないので、続けて[`library::index_work`]を呼ぶこと。
///
/// `target`か、同じ名前のもう一方の形式の作品か、付随するファイルの置き場所に何かあれば、上書きせずに失敗する。失敗したら、
/// 移した分をゴミ箱に戻す。
pub fn restore_from_trash(trash_dir: &Path, target: &Path) -> Result<(), TrashError> {
    let _lock = lock_works();
    let stored = trashed_work(trash_dir)?.ok_or_else(|| {
        TrashError::NotFound("ゴミ箱に作品がありません。完全に削除された可能性があります".to_string())
    })?;
    let is_folder = stored.is_dir();
    let files = cbz::files_dir_of(target, is_folder);
    let trashed_files = trash_dir.join(FILES_DIR);
    cbz::ensure_name_free(target, is_folder)?;
    cbz::ensure_vacant(&files)?;

    if let Some(parent) = target.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let has_files = cbz::is_occupied(&trashed_files);
    if has_files {
        move_tree(trash_dir, &trashed_files, &files, FILES_DIR)?;
    }
    if let Err(e) = move_tree(trash_dir, &stored, target, WORK_DIR) {
        return Err(if has_files {
            put_back(trash_dir, &files, &trashed_files, e).into()
        } else {
            e.into()
        });
    }
    put_back_thumbnail(trash_dir, target);
    remove_empty_dirs(trash_dir);
    Ok(())
}

/// 途中で終わった移動を片付ける。`outside`は、ゴミ箱の外側のパス(ゴミ箱への移動なら元の
/// パス、復元なら戻す先)。作品がゴミ箱側にあれば移動を最後まで進めて`true`、`outside`側に
/// あれば残りも`outside`側へ戻して`false`を返す。どちらにも無ければ、何も変えずに
/// [`TrashError::NotFound`]にする。
///
/// 両方にあるのは、別のファイルシステムへコピーした後、元を消す前に止まったとき。中身が
/// 同じなら`outside`側を消し、違えば同じ名前の別の作品とみなして触れない。同じ名前のもう
/// 一方の形式の作品があるときも、付随するファイルはその作品のものかもしれないので触れない。
pub fn settle(trash_dir: &Path, outside: &Path) -> Result<bool, TrashError> {
    let _lock = lock_works();
    let trashed_files = trash_dir.join(FILES_DIR);
    let stored = trashed_work(trash_dir)?;
    if stored.is_none() && !work_exists(outside) {
        return Err(TrashError::NotFound(WORK_NOT_FOUND.to_string()));
    }
    let is_folder = stored.as_deref().unwrap_or(outside).is_dir();
    let files = cbz::files_dir_of(outside, is_folder);
    remove_scratch(trash_dir, outside);

    let Some(stored) = stored else {
        if cbz::is_occupied(&trashed_files) {
            merge_tree(trash_dir, &trashed_files, &files)?;
        }
        put_back_thumbnail(trash_dir, outside);
        remove_empty_dirs(trash_dir);
        return Ok(false);
    };
    if cbz::is_occupied(outside) {
        if !same_tree(&stored, outside)? {
            return Ok(true);
        }
        discard(trash_dir, outside, WORK_DIR)?;
    }
    if files.is_dir() && cbz::ensure_name_free(outside, is_folder).is_ok() {
        merge_tree(trash_dir, &files, &trashed_files)?;
    }
    keep_thumbnail(outside, trash_dir);
    Ok(true)
}

/// `trash_dir`に、作品に付随するファイルがあるか。
pub fn has_trashed_files(trash_dir: &Path) -> bool {
    cbz::is_occupied(&trash_dir.join(FILES_DIR))
}

/// `trash_dir`にある作品のパス。
fn trashed_work(trash_dir: &Path) -> std::io::Result<Option<PathBuf>> {
    let entries = match std::fs::read_dir(trash_dir.join(WORK_DIR)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e),
    };
    let scratch_prefix = format!(".{}.", trash_id(trash_dir));
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        // コピーの途中のものと、OSが作るファイル(`.DS_Store`等)は作品ではない。
        if !entry.file_name().to_string_lossy().starts_with(&scratch_prefix)
            && (!entry.file_type()?.is_file() || path.extension().is_some_and(|e| e.eq_ignore_ascii_case("cbz")))
        {
            return Ok(Some(path));
        }
    }
    Ok(None)
}

/// 失敗`cause`を受けて、先に移した付随するファイルを`moved`から`original`へ戻す。戻せなければ、
/// 今の場所をエラーに含める。
fn put_back(trash_dir: &Path, moved: &Path, original: &Path, cause: std::io::Error) -> std::io::Error {
    match merge_tree(trash_dir, moved, original) {
        Ok(()) => cause,
        Err(e) => std::io::Error::other(format!(
            "{cause}(付随するファイルを元に戻せませんでした: {}: {e})",
            moved.display()
        )),
    }
}

/// 空になったゴミ箱の項目のフォルダを消す(何か残っていれば消さない)。
fn remove_empty_dirs(trash_dir: &Path) {
    let _ = std::fs::remove_dir(trash_dir.join(WORK_DIR));
    let _ = std::fs::remove_dir(trash_dir);
}

/// `work`のサムネイルのキャッシュをゴミ箱へ移す。無くても作品は失われないため、失敗しても
/// 警告に留める。
fn keep_thumbnail(work: &Path, trash_dir: &Path) {
    if let Some(cache) = library::thumbnail_cache_path(work) {
        move_thumbnail(&cache, &trash_dir.join(THUMBNAIL_FILE_NAME));
    }
}

/// ゴミ箱のサムネイルを、`work`のキャッシュへ戻す。
fn put_back_thumbnail(trash_dir: &Path, work: &Path) {
    if let Some(cache) = library::thumbnail_cache_path(work) {
        move_thumbnail(&trash_dir.join(THUMBNAIL_FILE_NAME), &cache);
    }
}

/// サムネイルを移す(作り直せるものなので、`to`に古いものがあれば置き換える)。
fn move_thumbnail(from: &Path, to: &Path) {
    if !from.is_file() {
        return;
    }
    let moved = to.parent().map_or(Ok(()), std::fs::create_dir_all).and_then(|()| {
        std::fs::rename(from, to).or_else(|_| {
            std::fs::copy(from, to)?;
            std::fs::remove_file(from)
        })
    });
    if let Err(e) = moved {
        eprintln!("警告: サムネイルを移動できませんでした({}): {e}", from.display());
    }
}

/// ゴミ箱の項目のID(`trash_dir`のフォルダ名)。
fn trash_id(trash_dir: &Path) -> String {
    trash_dir.file_name().unwrap_or_default().to_string_lossy().into_owned()
}

/// 別のファイルシステムへ移すときに使う、`dir`の中の一時名。止まった後に[`settle`]で
/// 見つけて消せるよう、項目のIDから決まる名前にする。`.`始まりで拡張子も`.cbz`ではないので、
/// ライブラリの走査には拾われない。
fn scratch(trash_dir: &Path, dir: &Path, part: &str, role: &str) -> PathBuf {
    dir.join(format!(".{}.{part}.{role}", trash_id(trash_dir)))
}

/// 止まった移動が残した一時名のものを消す。書きかけのコピーか、コピーを置き終えた後の元なので、
/// 消しても作品は失われない。
fn remove_scratch(trash_dir: &Path, outside: &Path) {
    let work_dir = trash_dir.join(WORK_DIR);
    for dir in outside.parent().into_iter().chain([trash_dir, &work_dir]) {
        for part in [WORK_DIR, FILES_DIR] {
            for role in ["copy", "old"] {
                let _ = remove_tree(&scratch(trash_dir, dir, part, role));
            }
        }
    }
}

/// ファイルかフォルダを移す(上書きはしない)。別のファイルシステムへは、コピーし終えてから
/// 元を消す。
fn move_tree(trash_dir: &Path, from: &Path, to: &Path, part: &str) -> std::io::Result<()> {
    cbz::ensure_vacant(to)?;
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == ErrorKind::CrossesDevices => move_by_copy(trash_dir, from, to, part),
        result => result,
    }
}

/// 行き先の隣の一時名へコピーし、名前を変えてから元を消す。
///
/// 呼び出し側は、コピーが終わるまで[`lock_works`]を取ったままになる。大きな作品では、その間
/// ダウンロードした作品の保存やページの編集も待たされるが、途中で外すと、コピーしている作品が
/// 書き換えられて古い中身を残すことになるため外さない。ゴミ箱は許可ルートの直下にあるので、
/// ここに来るのは、ルートの中に別のドライブを繋いでいるときだけ。
fn move_by_copy(trash_dir: &Path, from: &Path, to: &Path, part: &str) -> std::io::Result<()> {
    let parent = to.parent().unwrap_or(Path::new("."));
    let copy = scratch(trash_dir, parent, part, "copy");
    let placed = copy_tree(from, &copy)
        .and_then(|()| cbz::ensure_vacant(to))
        .and_then(|()| std::fs::rename(&copy, to));
    if let Err(e) = placed {
        let _ = remove_tree(&copy);
        return Err(e);
    }
    sync_dir(parent);
    discard(trash_dir, from, part).inspect_err(|_| {
        let _ = remove_tree(to);
    })
}

/// 別の場所に同じものがある`path`を消す。途中まで消えた作品が見えないよう、先に一時名へ変える。
/// 名前を変えられなければ、何も消さずにエラーにする。
fn discard(trash_dir: &Path, path: &Path, part: &str) -> std::io::Result<()> {
    let old = scratch(trash_dir, path.parent().unwrap_or(Path::new(".")), part, "old");
    cbz::ensure_vacant(&old)?;
    std::fs::rename(path, &old)?;
    if let Err(e) = remove_tree(&old) {
        eprintln!(
            "警告: 移動した後の元のファイルを消せませんでした({}): {e}",
            old.display()
        );
    }
    Ok(())
}

/// ファイルかフォルダを、更新日時ごと新しいパス`to`へコピーする。フォルダを指すリンクは、
/// 循環しうるため辿らずエラーになる。
fn copy_tree(from: &Path, to: &Path) -> std::io::Result<()> {
    let metadata = std::fs::symlink_metadata(from)?;
    if !metadata.is_dir() {
        return cbz::copy_contents(from, to);
    }
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        copy_tree(&entry.path(), &to.join(entry.file_name()))?;
    }
    cbz::set_dir_modified(to, metadata.modified()?)?;
    sync_dir(to);
    Ok(())
}

/// フォルダの中の名前の変更をディスクに書き切る。対応していないファイルシステムもあるため、
/// 失敗は無視する。
pub(crate) fn sync_dir(dir: &Path) {
    if cfg!(unix) {
        let _ = std::fs::File::open(dir).and_then(|dir| dir.sync_all());
    }
}

/// `from`を`to`へ移す。`to`に既にあるものは残し、中身が同じファイルは`from`側を消し、違う
/// ファイルは番号を付けた名前で並べて置く。
fn merge_tree(trash_dir: &Path, from: &Path, to: &Path) -> std::io::Result<()> {
    if !cbz::is_occupied(to) {
        return move_tree(trash_dir, from, to, FILES_DIR);
    }
    if is_real_dir(from)? && is_real_dir(to)? {
        for entry in std::fs::read_dir(from)?.collect::<std::io::Result<Vec<_>>>()? {
            merge_tree(trash_dir, &entry.path(), &to.join(entry.file_name()))?;
        }
        return std::fs::remove_dir(from);
    }
    if same_tree(from, to)? {
        return std::fs::remove_file(from);
    }
    let name = to.file_name().unwrap_or_default().to_string_lossy();
    let free = crate::debrid::unique_path(to.parent().unwrap_or(Path::new(".")), &name);
    move_tree(trash_dir, from, &free, FILES_DIR)
}

/// 中身がすべて同じか。リンクは、同じとはみなさない。
fn same_tree(a: &Path, b: &Path) -> std::io::Result<bool> {
    let (a_meta, b_meta) = (std::fs::symlink_metadata(a)?, std::fs::symlink_metadata(b)?);
    if a_meta.is_dir() && b_meta.is_dir() {
        let mut names = Vec::new();
        for entry in std::fs::read_dir(a)? {
            names.push(entry?.file_name());
        }
        if std::fs::read_dir(b)?.count() != names.len() {
            return Ok(false);
        }
        for name in names {
            let other = b.join(&name);
            if !cbz::is_occupied(&other) || !same_tree(&a.join(&name), &other)? {
                return Ok(false);
            }
        }
        return Ok(true);
    }
    if !a_meta.is_file() || !b_meta.is_file() || a_meta.len() != b_meta.len() {
        return Ok(false);
    }
    let open = |path: &Path| std::fs::File::open(path).map(std::io::BufReader::new);
    let mut b_bytes = open(b)?.bytes();
    for byte in open(a)?.bytes() {
        if b_bytes.next().transpose()? != Some(byte?) {
            return Ok(false);
        }
    }
    Ok(b_bytes.next().is_none())
}

fn is_real_dir(path: &Path) -> std::io::Result<bool> {
    Ok(std::fs::symlink_metadata(path)?.is_dir())
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    if is_real_dir(path)? {
        std::fs::remove_dir_all(path)
    } else {
        std::fs::remove_file(path)
    }
}

/// ファイルかフォルダの合計サイズ(バイト)。表示用なので、読めないものは数えない。
pub fn tree_size(path: &Path) -> u64 {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.is_dir() => std::fs::read_dir(path)
            .into_iter()
            .flatten()
            .flatten()
            .map(|entry| tree_size(&entry.path()))
            .sum(),
        Ok(metadata) => metadata.len(),
        Err(_) => 0,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, SystemTime};

    use crate::append::test_support::{Fixture, pages};
    use crate::library::{IndexQuery, query_dir_indexed, scan_dir_indexed};
    use crate::model::WorkKind;

    /// cbzとフォルダ。
    const KINDS: [WorkKind; 2] = [WorkKind::Manga, WorkKind::Illustration];

    fn trash_dir(f: &Fixture) -> PathBuf {
        f.dir.path().join(TRASH_DIR_NAME).join("id1")
    }

    /// 1ページと、添付ファイル`a.zip`・`sub/b.txt`のある作品。
    fn work_with_files(f: &Fixture, kind: WorkKind) -> PathBuf {
        let work = f.work(kind, &[("a.png", b"p0")]);
        let files = cbz::files_dir_for(&work);
        std::fs::create_dir_all(files.join("sub")).unwrap();
        std::fs::write(files.join("a.zip"), b"zip").unwrap();
        std::fs::write(files.join("sub/b.txt"), b"text").unwrap();
        work
    }

    fn write_cache(work: &Path, bytes: &[u8]) -> PathBuf {
        let cache = library::thumbnail_cache_path(work).unwrap();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, bytes).unwrap();
        cache
    }

    fn set_modified(path: &Path, time: SystemTime) {
        if path.is_dir() {
            cbz::set_dir_modified(path, time).unwrap();
        } else {
            // Windowsでは、読み取り用に開くと日時を変えられない。
            let file = std::fs::File::options().write(true).open(path).unwrap();
            file.set_modified(time).unwrap();
        }
    }

    fn modified(path: &Path) -> SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    /// `dir`の下のすべてのパス(相対)と、ファイルなら中身。
    fn tree(dir: &Path) -> Vec<(String, Option<Vec<u8>>)> {
        fn walk(root: &Path, dir: &Path, found: &mut Vec<(String, Option<Vec<u8>>)>) {
            for entry in std::fs::read_dir(dir).into_iter().flatten() {
                let path = entry.unwrap().path();
                let name = path.strip_prefix(root).unwrap().to_str().unwrap().replace('\\', "/");
                found.push((name, path.is_file().then(|| std::fs::read(&path).unwrap())));
                if path.is_dir() {
                    walk(root, &path, found);
                }
            }
        }
        let mut found = Vec::new();
        walk(dir, dir, &mut found);
        found.sort();
        found
    }

    #[test]
    fn a_work_and_its_files_move_together_and_come_back() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
            set_modified(&work, old);
            let before = tree(f.dir.path());
            let trash = trash_dir(&f);

            let bytes = move_to_trash(&work, &trash).unwrap();
            assert!(!work.exists() && !cbz::files_dir_for(&f.dir.path().join("作品.cbz")).exists());
            let stored = trash.join("work").join(work.file_name().unwrap());
            assert_eq!(pages(&stored)[0].1, b"p0");
            assert_eq!(std::fs::read(trash.join("files/a.zip")).unwrap(), b"zip");
            let work_bytes: usize = if stored.is_dir() {
                tree(&stored).into_iter().filter_map(|(_, b)| Some(b?.len())).sum()
            } else {
                std::fs::read(&stored).unwrap().len()
            };
            assert_eq!(bytes, work_bytes as u64 + 7);

            restore_from_trash(&trash, &work).unwrap();
            assert_eq!(modified(&work), old);
            std::fs::remove_dir(trash.parent().unwrap()).expect("ゴミ箱には何も残らない");
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    #[test]
    fn a_trashed_work_disappears_from_the_index_and_search() {
        for kind in KINDS {
            let f = Fixture::new();
            let root = f.dir.path();
            let work = work_with_files(&f, kind);
            let count = || {
                let search = IndexQuery {
                    title: Some("作品".to_string()),
                    ..Default::default()
                };
                (
                    query_dir_indexed(root, &IndexQuery::default()).unwrap().0,
                    query_dir_indexed(root, &search).unwrap().0,
                )
            };
            scan_dir_indexed(root).unwrap();
            assert_eq!(count(), (1, 1));

            move_to_trash(&work, &trash_dir(&f)).unwrap();
            library::unindex_work(&work).unwrap();
            assert_eq!(count(), (0, 0));
            assert!(scan_dir_indexed(root).unwrap().is_empty());
            assert_eq!(count(), (0, 0));

            restore_from_trash(&trash_dir(&f), &work).unwrap();
            library::index_work(&work).unwrap();
            assert_eq!(count(), (1, 1));
        }
    }

    #[test]
    fn the_thumbnail_moves_to_the_trash() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0")]);
            let cache = write_cache(&work, b"thumb");
            let trash = trash_dir(&f);
            move_to_trash(&work, &trash).unwrap();
            assert_eq!(std::fs::read(trash.join("thumbnail.jpg")).unwrap(), b"thumb");
            assert!(!cache.exists());
            restore_from_trash(&trash, &work).unwrap();
            assert_eq!(std::fs::read(&cache).unwrap(), b"thumb");

            std::fs::remove_file(&cache).unwrap();
            move_to_trash(&work, &trash).unwrap();
            assert!(!trash.join("thumbnail.jpg").exists());
            restore_from_trash(&trash, &work).unwrap();
        }
    }

    #[test]
    fn restore_picks_a_free_name() {
        for kind in KINDS {
            for occupied in ["作品.cbz", "作品", "作品.files"] {
                let f = Fixture::new();
                let work = work_with_files(&f, kind);
                let trash = trash_dir(&f);
                move_to_trash(&work, &trash).unwrap();
                assert_eq!(free_restore_path(&work), work, "空いていれば元のパス");

                let blocker = f.dir.path().join(occupied);
                std::fs::write(&blocker, b"other").unwrap();
                let target = free_restore_path(&work);
                let name = if kind == WorkKind::Manga {
                    "作品 (2).cbz"
                } else {
                    "作品 (2)"
                };
                assert_eq!(target, f.dir.path().join(name));
                restore_from_trash(&trash, &target).unwrap();
                assert_eq!(pages(&target)[0].1, b"p0");
                assert_eq!(
                    std::fs::read(f.dir.path().join("作品 (2).files/a.zip")).unwrap(),
                    b"zip"
                );
                assert_eq!(std::fs::read(&blocker).unwrap(), b"other");

                let expected = if kind == WorkKind::Manga {
                    "作品 (3).cbz"
                } else {
                    "作品 (3)"
                };
                assert_eq!(free_restore_path(&work), f.dir.path().join(expected));
            }
        }
    }

    #[test]
    fn restoring_never_overwrites() {
        for kind in KINDS {
            for occupied in ["work", "files"] {
                let f = Fixture::new();
                let work = work_with_files(&f, kind);
                let trash = trash_dir(&f);
                move_to_trash(&work, &trash).unwrap();
                let blocker = if occupied == "work" {
                    work.clone()
                } else {
                    f.dir.path().join("作品.files")
                };
                std::fs::write(&blocker, b"other").unwrap();
                let before = tree(f.dir.path());
                let error = restore_from_trash(&trash, &work).unwrap_err();
                assert!(matches!(error, TrashError::Write(_)), "{error}");
                assert_eq!(tree(f.dir.path()), before);
            }
        }
    }

    /// 戻す名前を決めた後に、同じ名前の別の形式の作品が保存された場合。
    #[test]
    fn restoring_never_lands_next_to_the_other_form_of_the_same_name() {
        for (kind, other) in [(WorkKind::Manga, "作品"), (WorkKind::Illustration, "作品.cbz")] {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let trash = trash_dir(&f);
            move_to_trash(&work, &trash).unwrap();
            std::fs::write(f.dir.path().join(other), b"other").unwrap();
            let before = tree(f.dir.path());
            let error = restore_from_trash(&trash, &work).unwrap_err();
            assert!(matches!(error, TrashError::Write(_)), "{error}");
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    #[test]
    fn a_failed_move_leaves_the_work_as_it_was() {
        for kind in KINDS {
            // 添付ファイルを移す前・移した後のそれぞれで失敗させる。
            for blocker in ["files", "work"] {
                let f = Fixture::new();
                let work = work_with_files(&f, kind);
                write_cache(&work, b"thumb");
                let trash = trash_dir(&f);
                std::fs::create_dir_all(&trash).unwrap();
                std::fs::write(trash.join(blocker), b"blocker").unwrap();
                let before = tree(f.dir.path());
                let error = move_to_trash(&work, &trash).unwrap_err();
                assert!(matches!(error, TrashError::Write(_)), "{error}");
                assert_eq!(tree(f.dir.path()), before);
            }
        }
    }

    #[test]
    fn missing_works_are_not_found() {
        let f = Fixture::new();
        let folder = f.dir.path().join("ただのフォルダ");
        std::fs::create_dir(&folder).unwrap();
        for path in [f.dir.path().join("無い.cbz"), folder] {
            let error = move_to_trash(&path, &trash_dir(&f)).unwrap_err();
            assert!(matches!(error, TrashError::NotFound(_)), "{error}");
        }
        let target = f.dir.path().join("作品.cbz");
        let error = restore_from_trash(&trash_dir(&f), &target).unwrap_err();
        assert!(matches!(error, TrashError::NotFound(_)), "{error}");
        let error = settle(&trash_dir(&f), &target).unwrap_err();
        assert!(matches!(error, TrashError::NotFound(_)), "{error}");
        assert!(!trash_dir(&f).exists());
    }

    #[test]
    fn settle_finishes_or_rolls_back() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let files = cbz::files_dir_for(&work);
            let cache = write_cache(&work, b"thumb");
            let trash = trash_dir(&f);
            let before = tree(f.dir.path());

            // `.files`だけ移った。
            std::fs::create_dir_all(trash.join("work")).unwrap();
            std::fs::rename(&files, trash.join("files")).unwrap();
            assert!(!settle(&trash, &work).unwrap());
            std::fs::remove_dir(trash.parent().unwrap()).expect("ゴミ箱には何も残らない");
            assert_eq!(tree(f.dir.path()), before);

            // 作品だけ移った。
            std::fs::create_dir_all(trash.join("work")).unwrap();
            std::fs::rename(&work, trash.join("work").join(work.file_name().unwrap())).unwrap();
            assert!(settle(&trash, &work).unwrap());
            assert!(!work.exists() && !files.exists() && !cache.exists());
            assert_eq!(std::fs::read(trash.join("files/sub/b.txt")).unwrap(), b"text");
            assert_eq!(std::fs::read(trash.join("thumbnail.jpg")).unwrap(), b"thumb");

            // 何度呼んでも同じ結果で、普通に復元できる。
            assert!(settle(&trash, &work).unwrap());
            restore_from_trash(&trash, &work).unwrap();
            assert!(!settle(&trash, &work).unwrap());
            std::fs::remove_dir(trash.parent().unwrap()).unwrap();
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    /// 別のファイルシステムへの移動が、コピーの途中や、元を消す前に止まった場合。
    #[test]
    fn settle_cleans_up_after_an_interrupted_copy() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let files = cbz::files_dir_for(&work);
            let trash = trash_dir(&f);
            let before = tree(f.dir.path());

            // 添付ファイルのコピーは済み、作品はコピーの途中。
            std::fs::create_dir_all(trash.join("work")).unwrap();
            copy_tree(&files, &trash.join("files")).unwrap();
            std::fs::write(scratch(&trash, &trash.join("work"), "work", "copy"), b"part").unwrap();
            assert!(!settle(&trash, &work).unwrap());
            std::fs::remove_dir(trash.parent().unwrap()).expect("ゴミ箱には何も残らない");
            assert_eq!(tree(f.dir.path()), before);

            // 作品のコピーも済み、元の作品と添付ファイルが残っている。
            std::fs::create_dir_all(trash.join("work")).unwrap();
            copy_tree(&files, &trash.join("files")).unwrap();
            copy_tree(&work, &trash.join("work").join(work.file_name().unwrap())).unwrap();
            assert!(settle(&trash, &work).unwrap());
            assert!(!work.exists() && !files.exists());
            restore_from_trash(&trash, &work).unwrap();
            std::fs::remove_dir(trash.parent().unwrap()).unwrap();
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    #[test]
    fn settle_does_not_touch_another_work_with_the_same_name() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let trash = trash_dir(&f);
            move_to_trash(&work, &trash).unwrap();
            f.work(kind, &[("a.png", b"other")]);
            let files = cbz::files_dir_for(&work);
            std::fs::create_dir(&files).unwrap();
            std::fs::write(files.join("a.zip"), b"other").unwrap();
            let before = tree(f.dir.path());
            assert!(settle(&trash, &work).unwrap());
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    /// `作品.cbz`がゴミ箱にある間に保存されたフォルダ`作品`(とその逆)は、`作品.files`を使う。
    #[test]
    fn settle_does_not_take_the_files_of_the_other_form_of_the_same_name() {
        for [kind, other] in [KINDS, [WorkKind::Illustration, WorkKind::Manga]] {
            let f = Fixture::new();
            let work = work_with_files(&f, kind);
            let trash = trash_dir(&f);
            move_to_trash(&work, &trash).unwrap();
            work_with_files(&f, other);
            let before = tree(f.dir.path());
            assert!(settle(&trash, &work).unwrap());
            assert_eq!(tree(f.dir.path()), before);
        }
    }

    #[test]
    fn merging_keeps_both_when_the_contents_differ() {
        let f = Fixture::new();
        let (from, to) = (f.dir.path().join("from"), f.dir.path().join("to"));
        for dir in [&from, &to] {
            std::fs::create_dir_all(dir.join("sub")).unwrap();
            std::fs::write(dir.join("same.zip"), b"same").unwrap();
        }
        std::fs::write(from.join("sub/a.zip"), b"moved").unwrap();
        std::fs::write(to.join("sub/a.zip"), b"there").unwrap();
        std::fs::write(from.join("new.zip"), b"new").unwrap();
        merge_tree(&trash_dir(&f), &from, &to).unwrap();
        assert!(!from.exists());
        let file = |name: &str, bytes: &[u8]| (name.to_string(), Some(bytes.to_vec()));
        assert_eq!(
            tree(&to),
            [
                file("new.zip", b"new"),
                file("same.zip", b"same"),
                ("sub".to_string(), None),
                file("sub/a (2).zip", b"moved"),
                file("sub/a.zip", b"there"),
            ]
        );
    }

    /// 別のファイルシステムへの移動は、テストの一時フォルダでは起こせないため直接確かめる。
    #[test]
    fn moving_by_copy_keeps_contents_and_times() {
        for kind in KINDS {
            let f = Fixture::new();
            let from = f.work(kind, &[("a.png", b"p0")]);
            let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
            if from.is_dir() {
                std::fs::create_dir(from.join("sub")).unwrap();
                std::fs::write(from.join("sub/x"), b"x").unwrap();
            }
            set_modified(&from, old);
            let content = |path: &Path| (tree(path), std::fs::read(path).ok());
            let before = content(&from);
            let to_dir = f.dir.path().join("to");
            std::fs::create_dir(&to_dir).unwrap();
            let to = to_dir.join("移動先");
            move_by_copy(&trash_dir(&f), &from, &to, "work").unwrap();
            assert_eq!(content(&to), before);
            assert_eq!(modified(&to), old);
            assert!(!from.exists());
            assert_eq!(std::fs::read_dir(&to_dir).unwrap().count(), 1);
            assert_eq!(
                std::fs::read_dir(f.dir.path()).unwrap().count(),
                2,
                "作業フォルダと移動先だけ"
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_copy_that_fails_leaves_the_original() {
        let f = Fixture::new();
        let from = f.work(WorkKind::Illustration, &[("a.png", b"p0")]);
        std::os::unix::fs::symlink("無い", from.join("壊れたリンク")).unwrap();
        let to = f.dir.path().join("to");
        assert!(move_by_copy(&trash_dir(&f), &from, &to, "work").is_err());
        assert_eq!(pages(&from)[0].1, b"p0");
        assert_eq!(
            std::fs::read_dir(f.dir.path()).unwrap().count(),
            2,
            "書きかけを残さない"
        );
    }
}
