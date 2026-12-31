//! 保存済みの作品のページを、削除・並び替え・挿入する。
//!
//! 外したページは消さずに呼び出し側の指すフォルダへ移し、失敗したら作品を元のままにする。
//! 残すページの順番が変わらなければ名前も変えず、変わったときだけ全ページに連番を付け直す。

use std::collections::{HashMap, HashSet};
use std::fmt;
use std::path::Path;
use std::sync::{Mutex, MutexGuard, PoisonError};

use crate::append::{WORK_NOT_FOUND, new_page_names, work_exists};
use crate::cbz::{self, PageSource};
use crate::library;

#[derive(Debug)]
pub enum EditError {
    /// 受け付けられない並び・ファイル。
    Invalid(String),
    /// 作品や、挿入するファイルが無い。
    NotFound(String),
    /// 画面が読み込んだ後に、作品のページが変わっていた。
    Conflict(String),
    Write(String),
}

impl fmt::Display for EditError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::NotFound(msg) | Self::Conflict(msg) => f.write_str(msg),
            Self::Write(msg) => write!(f, "作品のページを変更できませんでした: {msg}"),
        }
    }
}

impl std::error::Error for EditError {}

/// 編集した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EditedPages {
    /// 編集する前のページ名(表示順)。
    pub previous: Vec<String>,
    /// 編集した後のページ名(表示順)。
    pub names: Vec<String>,
    /// サムネイルの元になる先頭の画像が変わったか。
    pub thumbnail_changed: bool,
}

/// 作品を書き換える間に取る、プロセスに1つのロック。同じ作品の書き換えが重なると、後から
/// 差し替えた方で先の変更が消えるため。
///
/// [`edit_pages`]・[`insert_page`]・[`append_files`](crate::append::append_files)・
/// [`trash`](crate::trash)の移動と、新しい作品の書き出し
/// ([`write_work`](crate::cbz::write_work)等)は中で取るので、取ったまま呼ぶと止まる。
pub(crate) fn lock_works() -> MutexGuard<'static, ()> {
    static WORKS: Mutex<()> = Mutex::new(());
    WORKS.lock().unwrap_or_else(PoisonError::into_inner)
}

/// `work`のページを`order`(残すページの新しい並び)にする。`version`と`expected`は画面が
/// 読み込んだときの版([`library::work_version`])と並びで、今と違えば
/// [`EditError::Conflict`]にする。並び替えると連番を付け直すので、並びだけでは、間に別の
/// 編集があっても分からないことがある。追加([`crate::append`])は更新日時を変えないので、
/// 版だけでも足りない。
///
/// 外したページは`removed_dir`(無ければ作る)に[`removed_page_name`]の名前で置く。
/// `staging_dir`は書き出し途中のファイルを置く作業フォルダ。
///
/// 失敗したら、外したページも作品に戻す。戻すことにも失敗すると`removed_dir`に残るため、
/// 呼び出し側は、失敗したときも`removed_dir`を中身ごと消さないこと。
pub fn edit_pages(
    work: &Path,
    version: &str,
    expected: &[String],
    order: &[String],
    removed_dir: &Path,
    staging_dir: &Path,
) -> Result<EditedPages, EditError> {
    let _lock = lock_works();
    let previous = current_pages(work)?;
    if order.is_empty() {
        return Err(EditError::Invalid(
            "すべてのページは削除できません。作品ごと削除してください".to_string(),
        ));
    }
    let positions: HashMap<&str, usize> = expected.iter().enumerate().map(|(i, n)| (n.as_str(), i)).collect();
    let mut kept = HashSet::with_capacity(order.len());
    for name in order {
        if !positions.contains_key(name.as_str()) {
            return Err(EditError::Invalid(format!("作品に無いページです: {name}")));
        }
        if !kept.insert(name.as_str()) {
            return Err(EditError::Invalid(format!("同じページが重複しています: {name}")));
        }
    }
    let current_version = library::work_version(work).map_err(|e| write_error(e.into()))?;
    if current_version != version || previous != expected {
        return Err(EditError::Conflict(
            "作品のページが変更されています。読み込み直してください".to_string(),
        ));
    }
    if order == previous {
        return Ok(EditedPages {
            names: previous.clone(),
            previous,
            thumbnail_changed: false,
        });
    }

    let reordered = !order.is_sorted_by_key(|name| positions[name.as_str()]);
    let names = if reordered {
        numbered_names(order)
    } else {
        order.to_vec()
    };
    let removed: Vec<_> = previous
        .iter()
        .enumerate()
        .filter(|(_, name)| !kept.contains(name.as_str()))
        .map(|(i, name)| (name.clone(), removed_dir.join(removed_page_name(i, name))))
        .collect();
    let sources = order.iter().cloned().map(PageSource::Existing);
    let pages: Vec<_> = names.iter().cloned().zip(sources).collect();

    if !removed.is_empty() {
        std::fs::create_dir_all(removed_dir).map_err(|e| write_error(e.into()))?;
    }
    if work.is_dir() {
        cbz::rewrite_dir_pages(work, &pages, Some(removed_dir)).map_err(write_error)?;
    } else {
        cbz::extract_cbz_pages(work, &removed).map_err(write_error)?;
        if let Err(e) = cbz::rewrite_cbz_pages(work, &pages, staging_dir) {
            // 元のcbzは変わっていないので、書き出した分は要らない。
            for (_, path) in &removed {
                let _ = std::fs::remove_file(path);
            }
            return Err(write_error(e));
        }
    }

    let cover = |names: &[String]| cover_position(names).map(|i| names[i].clone());
    let thumbnail_changed = cover(&previous) != cover(order);
    update_index(work, thumbnail_changed);
    Ok(EditedPages {
        previous,
        names,
        thumbnail_changed,
    })
}

/// `file`を、`work`の`position`番目(0始まり。末尾を超えたら末尾)のページにする。`file`は
/// 消さない。末尾に足すときは、既にあるページの名前を変えない。
pub fn insert_page(work: &Path, file: &Path, position: usize, staging_dir: &Path) -> Result<EditedPages, EditError> {
    let _lock = lock_works();
    let previous = current_pages(work)?;
    let file_name = file.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    if !library::is_page_name(file_name) {
        return Err(EditError::Invalid(format!("ページにできないファイルです: {file_name}")));
    }
    if !file.is_file() {
        return Err(EditError::NotFound(format!(
            "ページのファイルがありません: {file_name}"
        )));
    }

    let position = position.min(previous.len());
    let mut order = previous.clone();
    order.insert(position, file_name.to_string());
    let names = if position == previous.len() {
        let added = new_page_names(previous.last().map(String::as_str), &[file_name]);
        previous.iter().cloned().chain(added).collect()
    } else {
        numbered_names(&order)
    };
    let mut sources: Vec<_> = previous.iter().cloned().map(PageSource::Existing).collect();
    sources.insert(position, PageSource::File(file.to_path_buf()));
    let pages: Vec<_> = names.iter().cloned().zip(sources).collect();

    if work.is_dir() {
        cbz::rewrite_dir_pages(work, &pages, None)
    } else {
        cbz::rewrite_cbz_pages(work, &pages, staging_dir)
    }
    .map_err(write_error)?;

    let thumbnail_changed = cover_position(&order) == Some(position);
    update_index(work, thumbnail_changed);
    Ok(EditedPages {
        previous,
        names,
        thumbnail_changed,
    })
}

/// 外したページの、元の位置(0始まり)が分かる名前。
pub fn removed_page_name(position: usize, name: &str) -> String {
    format!("{position:05}.{}", page_extension(name))
}

/// ページ名の拡張子(ページと認めた名前には必ずある)。
pub(crate) fn page_extension(name: &str) -> &str {
    name.rsplit_once('.').map_or("jpg", |(_, ext)| ext)
}

/// 今のページ名を、表示順に返す。
fn current_pages(work: &Path) -> Result<Vec<String>, EditError> {
    if !work_exists(work) {
        return Err(EditError::NotFound(WORK_NOT_FOUND.to_string()));
    }
    Ok(library::page_listing(work).map_err(write_error)?.names)
}

/// `pages`の順に付け直した連番の名前(`000.jpg`から。1000ページ以上なら桁を増やす)。
fn numbered_names(pages: &[String]) -> Vec<String> {
    let width = pages.len().to_string().len().max(3);
    pages
        .iter()
        .enumerate()
        .map(|(i, name)| format!("{i:0width$}.{}", page_extension(name)))
        .collect()
}

/// サムネイルの元になるページの位置。最初の画像で、画像が無ければ最初の動画。
fn cover_position(names: &[String]) -> Option<usize> {
    let image = names.iter().position(|name| library::is_page_image_entry(name));
    image.or((!names.is_empty()).then_some(0))
}

/// 索引に反映する。索引は次の「更新」でも直るため、失敗しても編集自体は成功とする。
fn update_index(work: &Path, thumbnail_changed: bool) {
    let indexed = if thumbnail_changed {
        library::index_written_work(work)
    } else {
        library::index_work(work)
    };
    if let Err(e) = indexed {
        eprintln!("警告: ライブラリ索引の更新に失敗しました: {e:#}");
    }
}

fn write_error(e: anyhow::Error) -> EditError {
    EditError::Write(format!("{e:#}"))
}
#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use crate::append::test_support::{Fixture, pages, zip_text};
    use crate::model::WorkKind;

    /// cbzとフォルダ。どちらの形式でも同じ結果になることを確かめる。
    const KINDS: [WorkKind; 2] = [WorkKind::Manga, WorkKind::Illustration];

    fn strings(names: &[&str]) -> Vec<String> {
        names.iter().map(|n| n.to_string()).collect()
    }

    fn listed(expected: &[(&str, &str)]) -> Vec<(String, Vec<u8>)> {
        expected
            .iter()
            .map(|(name, bytes)| (name.to_string(), bytes.as_bytes().to_vec()))
            .collect()
    }

    /// `000.png`=`p0`、`001.jpg`=`p1`、`002.png`=`p2`の作品。
    fn three_pages(f: &Fixture, kind: WorkKind) -> PathBuf {
        let work = f.work(kind, &[("a.png", b"p0"), ("b.jpg", b"p1"), ("c.png", b"p2")]);
        assert_eq!(work.is_dir(), kind != WorkKind::Manga);
        work
    }

    fn current(work: &Path) -> Vec<String> {
        pages(work).into_iter().map(|(name, _)| name).collect()
    }

    fn removed_dir(f: &Fixture) -> PathBuf {
        f.dir.path().join("removed")
    }

    fn removed(f: &Fixture) -> Vec<(String, Vec<u8>)> {
        let Ok(entries) = std::fs::read_dir(removed_dir(f)) else {
            return Vec::new();
        };
        let mut files: Vec<_> = entries
            .map(|e| e.unwrap())
            .map(|e| (e.file_name().into_string().unwrap(), std::fs::read(e.path()).unwrap()))
            .collect();
        files.sort();
        files
    }

    fn version(work: &Path) -> String {
        library::work_version(work).unwrap()
    }

    /// 画面が`version`・`expected`を読み込んでいたときの編集。
    fn edit_from(
        f: &Fixture,
        work: &Path,
        version: &str,
        expected: &[String],
        order: &[&str],
    ) -> Result<EditedPages, EditError> {
        edit_pages(work, version, expected, &strings(order), &removed_dir(f), &f.staging())
    }

    fn edit(f: &Fixture, work: &Path, order: &[&str]) -> Result<EditedPages, EditError> {
        edit_from(f, work, &version(work), &current(work), order)
    }

    fn page_file(f: &Fixture, name: &str, bytes: &[u8]) -> PathBuf {
        let path = f.dir.path().join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn assert_no_leftovers(f: &Fixture) {
        assert_eq!(
            std::fs::read_dir(f.staging()).unwrap().count(),
            0,
            "作業ファイルを残さない"
        );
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

    #[test]
    fn removing_keeps_the_names_of_the_rest() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let result = edit(&f, &work, &["000.png", "002.png"]).unwrap();
            assert_eq!(
                result,
                EditedPages {
                    previous: strings(&["000.png", "001.jpg", "002.png"]),
                    names: strings(&["000.png", "002.png"]),
                    thumbnail_changed: false,
                }
            );
            assert_eq!(pages(&work), listed(&[("000.png", "p0"), ("002.png", "p2")]));
            assert_eq!(removed(&f), listed(&[("00001.jpg", "p1")]));
            assert_no_leftovers(&f);
        }
    }

    #[test]
    fn reordering_renumbers_every_page() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let result = edit(&f, &work, &["002.png", "000.png", "001.jpg"]).unwrap();
            assert_eq!(result.names, strings(&["000.png", "001.png", "002.jpg"]));
            assert_eq!(
                pages(&work),
                listed(&[("000.png", "p2"), ("001.png", "p0"), ("002.jpg", "p1")])
            );
            assert_eq!(removed(&f), []);
            assert_no_leftovers(&f);
        }
    }

    #[test]
    fn reordering_and_removing_at_once() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            edit(&f, &work, &["002.png", "000.png"]).unwrap();
            assert_eq!(pages(&work), listed(&[("000.png", "p2"), ("001.png", "p0")]));
            assert_eq!(removed(&f), listed(&[("00001.jpg", "p1")]));
        }
    }

    #[test]
    fn an_unchanged_order_does_not_touch_the_work() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let before = modified(&work);
            let result = edit(&f, &work, &["000.png", "001.jpg", "002.png"]).unwrap();
            assert_eq!(result.names, result.previous);
            assert!(!result.thumbnail_changed);
            assert_eq!(modified(&work), before);
        }
    }

    #[test]
    fn chapter_folders_are_flattened_only_when_reordered() {
        let entries: [(&str, &[u8]); 4] = [
            ("ch1/1.jpg", b"a"),
            ("ch2/1.jpg", b"b"),
            ("ch2/2.jpg", b"c"),
            ("credits.txt", b"text"),
        ];
        let f = Fixture::new();
        let work = f.zip(&entries);
        edit(&f, &work, &["ch2/1.jpg", "ch2/2.jpg"]).unwrap();
        assert_eq!(pages(&work), listed(&[("ch2/1.jpg", "b"), ("ch2/2.jpg", "c")]));
        assert_eq!(removed(&f), listed(&[("00000.jpg", "a")]));

        edit(&f, &work, &["ch2/2.jpg", "ch2/1.jpg"]).unwrap();
        assert_eq!(pages(&work), listed(&[("000.jpg", "c"), ("001.jpg", "b")]));
        assert_eq!(
            zip_text(&work, "credits.txt").as_deref(),
            Some("text"),
            "ページ以外は残す"
        );
    }

    #[test]
    fn a_thousand_pages_use_four_digits() {
        for kind in KINDS {
            let f = Fixture::new();
            let bytes: Vec<String> = (0..1001).map(|i| format!("p{i}")).collect();
            let entries: Vec<_> = bytes.iter().map(|b| ("x.png", b.as_bytes())).collect();
            let work = f.work(kind, &entries);
            let expected = library::page_listing(&work).unwrap().names;
            let order: Vec<_> = expected.iter().rev().cloned().collect();
            let result = edit_pages(
                &work,
                &version(&work),
                &expected,
                &order,
                &removed_dir(&f),
                &f.staging(),
            )
            .unwrap();
            assert_eq!(result.names[0], "0000.png");
            assert_eq!(library::page_listing(&work).unwrap().names, result.names);
            for i in [0, 1, 500, 1000] {
                assert_eq!(library::read_page(&work, i).unwrap().bytes, bytes[1000 - i].as_bytes());
            }
        }
    }

    #[test]
    fn a_stale_list_is_a_conflict() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let stale = current(&work);
            edit(&f, &work, &["000.png", "002.png"]).unwrap();
            let before = (pages(&work), modified(&work), removed(&f));
            let error = edit_from(&f, &work, &version(&work), &stale, &["000.png"]).unwrap_err();
            assert!(matches!(error, EditError::Conflict(_)), "{error}");
            assert_eq!((pages(&work), modified(&work), removed(&f)), before);
        }
    }

    /// 同じ拡張子のページを並び替えると、中身が変わっても名前の並びは変わらない。
    #[test]
    fn a_stale_version_is_a_conflict_even_if_the_names_are_the_same() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0"), ("b.png", b"p1")]);
            let (stale, names) = (version(&work), current(&work));
            edit(&f, &work, &["001.png", "000.png"]).unwrap();
            assert_eq!(current(&work), names);
            let state = || (pages(&work), version(&work), std::fs::read(&work).ok(), removed(&f));
            let before = state();
            for order in [&["001.png"][..], &["001.png", "000.png"], &["000.png", "001.png"]] {
                let error = edit_from(&f, &work, &stale, &names, order).unwrap_err();
                assert!(matches!(error, EditError::Conflict(_)), "{error}");
                assert_eq!(state(), before);
            }
            assert_eq!(before.0, listed(&[("000.png", "p1"), ("001.png", "p0")]));
        }
    }

    #[test]
    fn only_one_of_two_simultaneous_edits_succeeds() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0"), ("b.png", b"p1")]);
            let (loaded, names) = (version(&work), current(&work));
            let results: Vec<_> = std::thread::scope(|scope| {
                let edits =
                    [(); 2].map(|()| scope.spawn(|| edit_from(&f, &work, &loaded, &names, &["001.png", "000.png"])));
                edits.into_iter().map(|edit| edit.join().unwrap()).collect()
            });
            assert_eq!(results.iter().filter(|r| r.is_ok()).count(), 1, "{results:?}");
            let conflicted = results.iter().any(|r| matches!(r, Err(EditError::Conflict(_))));
            assert!(conflicted, "{results:?}");
            assert_eq!(pages(&work), listed(&[("000.png", "p1"), ("001.png", "p0")]));
        }
    }

    /// 同じ大きさのページの並び替えや、続けざまの編集・ページの復元でも、版は変わる。
    #[test]
    fn every_edit_changes_the_version() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0"), ("b.png", b"p1")]);
            let mut versions = vec![version(&work)];
            for _ in 0..3 {
                edit(&f, &work, &["001.png", "000.png"]).unwrap();
                versions.push(version(&work));
            }
            // 外したページを戻すと、中身は元と同じになる。
            edit(&f, &work, &["000.png"]).unwrap();
            versions.push(version(&work));
            let file = removed_dir(&f).join("00001.png");
            insert_page(&work, &file, 1, &f.staging()).unwrap();
            versions.push(version(&work));
            let distinct: HashSet<_> = versions.iter().collect();
            assert_eq!(distinct.len(), versions.len(), "{versions:?}");
        }
    }

    #[test]
    fn invalid_orders_are_rejected() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let before = pages(&work);
            for order in [&[][..], &["000.png", "無い.png"], &["000.png", "000.png"]] {
                let error = edit(&f, &work, order).unwrap_err();
                assert!(matches!(error, EditError::Invalid(_)), "{error}");
            }
            assert_eq!(pages(&work), before);
        }
    }

    #[test]
    fn a_missing_work_is_not_found() {
        let f = Fixture::new();
        let file = page_file(&f, "new.png", b"new");
        let folder = f.dir.path().join("ただのフォルダ");
        std::fs::create_dir(&folder).unwrap();
        let names = strings(&["000.png"]);
        for path in [f.dir.path().join("無い.cbz"), folder] {
            let error = edit_pages(&path, "", &names, &names, &removed_dir(&f), &f.staging()).unwrap_err();
            assert!(matches!(error, EditError::NotFound(_)), "{error}");
            let error = insert_page(&path, &file, 0, &f.staging()).unwrap_err();
            assert!(matches!(error, EditError::NotFound(_)), "{error}");
        }
    }

    #[test]
    fn insert_puts_the_page_at_the_position() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let file = page_file(&f, "00001.webp", b"new");
            let result = insert_page(&work, &file, 1, &f.staging()).unwrap();
            assert_eq!(result.previous, strings(&["000.png", "001.jpg", "002.png"]));
            assert_eq!(result.names, current(&work));
            assert!(!result.thumbnail_changed);
            assert_eq!(
                pages(&work),
                listed(&[
                    ("000.png", "p0"),
                    ("001.webp", "new"),
                    ("002.jpg", "p1"),
                    ("003.png", "p2")
                ])
            );
            assert_eq!(std::fs::read(&file).unwrap(), b"new", "元のファイルは消さない");
            assert_no_leftovers(&f);
        }
    }

    #[test]
    fn inserting_at_the_end_keeps_the_existing_names() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let file = page_file(&f, "00009.webp", b"new");
            edit(&f, &work, &["000.png", "002.png"]).unwrap();
            let result = insert_page(&work, &file, 99, &f.staging()).unwrap();
            assert_eq!(result.names, strings(&["000.png", "002.png", "003.webp"]));
            assert_eq!(
                pages(&work),
                listed(&[("000.png", "p0"), ("002.png", "p2"), ("003.webp", "new")])
            );
        }
    }

    #[test]
    fn inserting_a_file_that_is_not_a_page_is_invalid() {
        let f = Fixture::new();
        let work = three_pages(&f, WorkKind::Manga);
        let file = page_file(&f, "a.txt", b"x");
        let error = insert_page(&work, &file, 0, &f.staging()).unwrap_err();
        assert!(matches!(error, EditError::Invalid(_)), "{error}");
    }

    #[test]
    fn comic_info_keeps_everything_but_page_data() {
        let info = "<?xml version=\"1.0\"?><ComicInfo><Series>シリーズ</Series><PageCount>3</PageCount>\
                    <Pages><Page Image=\"0\" Type=\"FrontCover\"/><Page Image=\"1\"></Page></Pages></ComicInfo>";
        let check = |xml: &str| {
            assert!(xml.contains("<Series>シリーズ</Series>"), "{xml}");
            assert!(xml.contains("<PageCount>2</PageCount>"), "{xml}");
            assert_eq!(xml.matches("<PageCount>").count(), 1, "{xml}");
            assert!(!xml.contains("<Page "), "{xml}");
            assert!(!xml.contains("Pages>"), "{xml}");
        };
        let f = Fixture::new();
        let images: [(&str, &[u8]); 3] = [("1.png", b"a"), ("2.png", b"b"), ("3.png", b"c")];
        let mut entries = images.to_vec();
        entries.push(("ComicInfo.xml", info.as_bytes()));
        let work = f.zip(&entries);
        edit(&f, &work, &["1.png", "3.png"]).unwrap();
        check(&zip_text(&work, "ComicInfo.xml").unwrap());

        let f = Fixture::new();
        let folder = three_pages(&f, WorkKind::Illustration);
        std::fs::write(folder.join("ComicInfo.xml"), info).unwrap();
        edit(&f, &folder, &["001.jpg", "002.png"]).unwrap();
        check(&std::fs::read_to_string(folder.join("ComicInfo.xml")).unwrap());

        let f = Fixture::new();
        let work = f.zip(&images);
        edit(&f, &work, &["3.png", "1.png"]).unwrap();
        assert_eq!(zip_text(&work, "ComicInfo.xml"), None);
    }

    #[test]
    fn the_modified_time_moves_two_seconds() {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let mut targets = vec![work.clone()];
            if work.is_dir() {
                targets.insert(0, work.join("ComicInfo.xml"));
            }
            for path in &targets {
                set_modified(path, old);
            }
            edit(&f, &work, &["002.png", "000.png"]).unwrap();
            for path in &targets {
                assert_eq!(modified(path), old + Duration::from_secs(2), "{}", path.display());
            }
            insert_page(&work, &page_file(&f, "a.png", b"new"), 0, &f.staging()).unwrap();
            for path in &targets {
                assert_eq!(modified(path), old + Duration::from_secs(4), "{}", path.display());
            }
        }
    }

    #[test]
    fn the_thumbnail_is_rebuilt_only_when_the_first_image_changes() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let cache = library::thumbnail_cache_path(&work).unwrap();
            std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
            std::fs::write(&cache, b"marker").unwrap();

            // 先頭の画像が同じなら、名前を付け直しても作り直さない。
            let result = edit(&f, &work, &["000.png", "002.png", "001.jpg"]).unwrap();
            assert!(!result.thumbnail_changed);
            assert_eq!(std::fs::read(&cache).unwrap(), b"marker");

            // 先頭の名前は`000.png`のままでも、中身は別の画像。
            let result = edit(&f, &work, &["001.png", "000.png", "002.jpg"]).unwrap();
            assert!(result.thumbnail_changed);
            assert!(!cache.exists());

            std::fs::write(&cache, b"marker").unwrap();
            let result = insert_page(&work, &page_file(&f, "a.png", b"new"), 0, &f.staging()).unwrap();
            assert!(result.thumbnail_changed);
            assert!(!cache.exists());
        }
    }

    /// 動画だけの作品のサムネイルは、最初の動画から作られる。
    #[test]
    fn the_thumbnail_of_a_video_work_follows_the_first_video() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Video, &[("a.mp4", b"v0"), ("b.mp4", b"v1"), ("c.mp4", b"v2")]);
        assert!(!edit(&f, &work, &["000.mp4", "002.mp4"]).unwrap().thumbnail_changed);
        assert!(edit(&f, &work, &["002.mp4"]).unwrap().thumbnail_changed);
    }

    #[test]
    fn a_failed_folder_edit_restores_the_original() {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let f = Fixture::new();
        let work = three_pages(&f, WorkKind::Illustration);
        std::fs::create_dir(work.join("001.png")).unwrap();
        set_modified(&work, old);
        let before = pages(&work);
        let error = edit(&f, &work, &["002.png", "000.png"]).unwrap_err();
        assert!(matches!(error, EditError::Write(_)), "{error}");
        assert_eq!(pages(&work), before);
        assert_eq!(removed(&f), []);
        assert_eq!(modified(&work), old);

        // 挿入の失敗でも、置いた分を残さない。
        let file = page_file(&f, "a.jpg", b"new");
        let error = insert_page(&work, &file, 0, &f.staging()).unwrap_err();
        assert!(matches!(error, EditError::Write(_)), "{error}");
        assert_eq!(pages(&work), before);
        assert_eq!(std::fs::read(&file).unwrap(), b"new");
    }

    #[test]
    fn a_failed_cbz_edit_leaves_the_work_as_it_was() {
        let f = Fixture::new();
        let work = three_pages(&f, WorkKind::Manga);
        let before = std::fs::read(&work).unwrap();
        let error = edit_pages(
            &work,
            &version(&work),
            &current(&work),
            &strings(&["002.png", "000.png"]),
            &removed_dir(&f),
            &f.dir.path().join("無い作業フォルダ"),
        )
        .unwrap_err();
        assert!(matches!(error, EditError::Write(_)), "{error}");
        assert_eq!(std::fs::read(&work).unwrap(), before);
        assert_eq!(removed(&f), []);
    }

    /// 壊れていて取り出せないページは、どれかが分かるようにする(取り出せないまま外すと
    /// 失われるので、編集は行わない)。
    #[test]
    fn a_page_that_cannot_be_extracted_is_named() {
        let f = Fixture::new();
        let work = f.zip(&[("1.png", b"first"), ("2.png", b"second"), ("3.png", b"third")]);
        let mut bytes = std::fs::read(&work).unwrap();
        // 中央ディレクトリの2件目の、中身のCRCを変える。
        let entries: Vec<_> = (0..bytes.len() - 4)
            .filter(|&i| bytes[i..].starts_with(b"PK\x01\x02"))
            .collect();
        bytes[entries[1] + 16] ^= 1;
        std::fs::write(&work, &bytes).unwrap();
        let names = strings(&["1.png", "2.png", "3.png"]);
        let error = edit_pages(
            &work,
            &version(&work),
            &names,
            &names[2..],
            &removed_dir(&f),
            &f.staging(),
        )
        .unwrap_err();
        assert!(matches!(error, EditError::Write(_)), "{error}");
        assert!(
            error.to_string().contains("2.png") && !error.to_string().contains("1.png"),
            "{error}"
        );
        assert_eq!(std::fs::read(&work).unwrap(), bytes);
        assert_eq!(removed(&f), []);
    }

    /// 圧縮されたまま写すと暗号化の印が落ち、ページが壊れるため。
    #[test]
    fn an_encrypted_cbz_is_not_rewritten() {
        let f = Fixture::new();
        let work = f.zip(&[("1.png", b"a"), ("2.png", b"b")]);
        let mut bytes = std::fs::read(&work).unwrap();
        // 中央ディレクトリの各エントリの、暗号化を示すビットを立てる。
        for i in 0..bytes.len() - 8 {
            if bytes[i..].starts_with(b"PK\x01\x02") {
                bytes[i + 8] |= 1;
            }
        }
        std::fs::write(&work, &bytes).unwrap();
        let names = strings(&["1.png", "2.png"]);
        let order = strings(&["2.png", "1.png"]);
        let error = edit_pages(&work, &version(&work), &names, &order, &removed_dir(&f), &f.staging()).unwrap_err();
        assert!(error.to_string().contains("暗号化"), "{error}");
        assert_eq!(std::fs::read(&work).unwrap(), bytes);
        assert_no_leftovers(&f);
    }

    /// ゴミ箱の項目を指し間違えても、先にあるファイルを失わない。
    #[test]
    fn files_already_in_the_removed_folder_are_never_overwritten() {
        for kind in KINDS {
            let f = Fixture::new();
            let work = three_pages(&f, kind);
            let before = pages(&work);
            std::fs::create_dir(removed_dir(&f)).unwrap();
            std::fs::write(removed_dir(&f).join("00001.jpg"), b"other").unwrap();
            let error = edit(&f, &work, &["002.png"]).unwrap_err();
            assert!(matches!(error, EditError::Write(_)), "{error}");
            assert_eq!(pages(&work), before);
            assert_eq!(removed(&f), listed(&[("00001.jpg", "other")]));
        }
    }

    /// 異常終了で一時名のまま残ったページもページとして見え、もう一度並び替えられる。
    #[test]
    fn pages_left_with_temporary_names_can_be_reordered() {
        let f = Fixture::new();
        let work = three_pages(&f, WorkKind::Illustration);
        let pid = std::process::id();
        for (from, number) in [("000.png", 1), ("002.png", 0)] {
            std::fs::rename(work.join(from), work.join(format!("edit-{pid}-{number:05}.png"))).unwrap();
        }
        let names = current(&work);
        assert_eq!(names.len(), 3);
        let bytes: Vec<_> = pages(&work).into_iter().map(|(_, b)| b).rev().collect();
        let order: Vec<_> = names.iter().rev().map(String::as_str).collect();
        edit(&f, &work, &order).unwrap();
        assert_eq!(pages(&work).into_iter().map(|(_, b)| b).collect::<Vec<_>>(), bytes);
        assert!(current(&work)[0].starts_with("000."));
    }

    #[test]
    fn removed_page_names_keep_the_position_and_extension() {
        assert_eq!(removed_page_name(12, "ch1/a.b.JPG"), "00012.JPG");
    }
}
