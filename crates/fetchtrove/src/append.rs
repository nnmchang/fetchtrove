//! 保存済みの作品に、手元のファイルをページ・添付ファイルとして足す。
//!
//! 受け付けるファイルは作品の種類で決まる。コミック(cbzの[`WorkKind::Manga`])は画像だけで、
//! それ以外(画像・動画のギャラリー)は画像・動画をページに、残りを添付ファイルにする。
//! 既にあるページの名前と中身は変えず、失敗したら作品を元のままにする。

use std::collections::VecDeque;
use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::cbz;
use crate::import::ImportFile;
use crate::library::{self, COMIC_INFO_FILE_NAME, PageListing};
use crate::model::{PageData, PageImage, WorkKind};
use crate::page_edit::lock_works;

/// 覚えておく、終わった保存の数。
const MAX_REMEMBERED_REQUESTS: usize = 200;

/// 足した結果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppendedFiles {
    /// 足した後の総ページ数。
    pub page_count: usize,
    pub added_pages: usize,
    pub added_attachments: usize,
    /// 画像の無かった作品に画像を足し、サムネイルが変わったか。
    pub thumbnail_changed: bool,
}

#[derive(Debug)]
pub enum AppendError {
    /// この作品には足せないファイル。
    Invalid(String),
    /// 作品が無い(消された・移された)。
    NotFound(String),
    Write(String),
}

impl fmt::Display for AppendError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::NotFound(msg) => f.write_str(msg),
            Self::Write(msg) => write!(f, "作品に追加できませんでした: {msg}"),
        }
    }
}

impl std::error::Error for AppendError {}

/// `files`(この順に並ぶ)を`work`の末尾に足す。`.`始まりのファイル(`.DS_Store`等)は無視する。
///
/// `request_id`は保存1回ごとのID。応答が届かずに同じ保存をやり直しても、同じIDなら重ねて
/// 足さず、前回の結果を返す(プロセスを再起動すると忘れる)。
///
/// `staging_dir`は書き出し途中のファイルを置く作業フォルダ。更新日時は元に戻す
/// (ライブラリの「最近追加」は作品の更新日時を見るため)。
pub fn append_files(
    work: &Path,
    files: Vec<ImportFile>,
    staging_dir: &Path,
    request_id: Option<&str>,
) -> Result<AppendedFiles, AppendError> {
    /// 最近終わった保存のIDと結果。同じIDの保存が同時に届いても重ねて足さないよう、保存が
    /// 終わるまでロックしておく。[`lock_works`]より先に取る。
    static FINISHED: Mutex<VecDeque<(String, PathBuf, AppendedFiles)>> = Mutex::new(VecDeque::new());
    let mut finished = FINISHED.lock().unwrap_or_else(PoisonError::into_inner);
    let same_request =
        |(id, path, _): &&(String, PathBuf, AppendedFiles)| Some(id.as_str()) == request_id && path == work;
    if let Some((_, _, result)) = finished.iter().find(same_request) {
        return Ok(result.clone());
    }

    let result = {
        let _lock = lock_works();
        append_locked(work, files, staging_dir)?
    };
    if let Some(id) = request_id {
        if finished.len() >= MAX_REMEMBERED_REQUESTS {
            finished.pop_front();
        }
        finished.push_back((id.to_string(), work.to_path_buf(), result.clone()));
    }
    Ok(result)
}

/// [`append_files`]の本体。[`lock_works`]を取って呼ぶ。
fn append_locked(work: &Path, files: Vec<ImportFile>, staging_dir: &Path) -> Result<AppendedFiles, AppendError> {
    let is_folder = work.is_dir();
    if !work_exists(work) {
        return Err(AppendError::NotFound(WORK_NOT_FOUND.to_string()));
    }
    let PageListing { names, kind } = library::page_listing(work).map_err(write_error)?;
    let (pages, attachments) = classify(files, kind, is_folder)?;

    let had_image = names.iter().any(|name| library::is_page_image_entry(name));
    let result = AppendedFiles {
        page_count: names.len() + pages.len(),
        added_pages: pages.len(),
        added_attachments: attachments.len(),
        thumbnail_changed: !had_image && pages.iter().any(|f| library::is_page_image_entry(&f.name)),
    };

    let files_dir = cbz::files_dir_for(work);
    let attachments = attachments
        .into_iter()
        .map(|file| PageImage {
            index: 0,
            file_name: file.name,
            data: PageData::File(file.path),
        })
        .collect();
    let placed = cbz::place_attachments(&files_dir, attachments).map_err(write_error)?;
    if pages.is_empty() {
        return Ok(result);
    }

    let new_names: Vec<_> = pages.iter().map(|page| page.name.as_str()).collect();
    let page_names = new_page_names(names.last().map(String::as_str), &new_names);
    let pages = page_names.into_iter().zip(pages.into_iter().map(|f| f.path)).collect();
    let written = if is_folder {
        cbz::append_to_dir(work, pages, result.page_count)
    } else {
        cbz::append_to_cbz(work, &pages, result.page_count, staging_dir)
    };
    if let Err(e) = written {
        cbz::remove_placed(&files_dir, &placed);
        return Err(write_error(e));
    }

    let indexed = if result.thumbnail_changed {
        library::index_written_work(work)
    } else {
        library::index_work(work)
    };
    // 索引は次の「更新」でも直るため、追加自体は成功とする。
    if let Err(e) = indexed {
        eprintln!("警告: ライブラリ索引の更新に失敗しました: {e:#}");
    }
    Ok(result)
}

pub(crate) const WORK_NOT_FOUND: &str = "作品が見つかりません。移動または削除された可能性があります";

/// `work`が作品(cbzか作品フォルダ)として今もあるか。
pub fn work_exists(work: &Path) -> bool {
    if work.is_dir() {
        work.join(COMIC_INFO_FILE_NAME).is_file()
    } else {
        work.is_file() && work.extension().is_some_and(|e| e.eq_ignore_ascii_case("cbz"))
    }
}

fn write_error(e: anyhow::Error) -> AppendError {
    AppendError::Write(format!("{e:#}"))
}

/// ページにするものと添付ファイルにするものに分ける。足せないものがあればエラー。
fn classify(
    files: Vec<ImportFile>,
    kind: WorkKind,
    is_folder: bool,
) -> Result<(Vec<ImportFile>, Vec<ImportFile>), AppendError> {
    let files: Vec<_> = files.into_iter().filter(|f| !f.name.starts_with('.')).collect();
    if files.is_empty() {
        return Err(AppendError::Invalid("ファイルがありません".to_string()));
    }
    // 漫画でもフォルダなら、動画を含むためにcbzにしなかった作品なので、コミックではない。
    if kind == WorkKind::Manga && !is_folder {
        if let Some(file) = files.iter().find(|f| !library::is_page_image_entry(&f.name)) {
            return Err(AppendError::Invalid(format!(
                "コミックに追加できるのは画像だけです: {}",
                file.name
            )));
        }
        return Ok((files, Vec::new()));
    }
    // 動画はcbzの中では他のプレイヤーで再生できないため、cbzの作品では添付ファイルにする。
    Ok(files
        .into_iter()
        .partition(|f| library::is_page_image_entry(&f.name) || (is_folder && library::is_page_video_entry(&f.name))))
}

/// 自然順で最後のページ`last`より必ず後に並ぶ、`pages`(元のファイル名)の新しい名前。
///
/// `last`が連番(`ch2/010.jpg`)なら続きの番号にする。それ以外は`last`の拡張子を除いた
/// 名前に`_0001`を付ける(`.`は`_`より前に並ぶので、`last`の後になる)。
pub(crate) fn new_page_names(last: Option<&str>, pages: &[&str]) -> Vec<String> {
    let last = last.unwrap_or_default();
    let stem = last.rsplit_once('.').map_or(last, |(stem, _)| stem);
    let (folder, number) = stem.split_at(stem.rfind('/').map_or(0, |i| i + 1));
    let next = if last.is_empty() {
        Some(0)
    } else if number.bytes().all(|b| b.is_ascii_digit()) {
        number.parse::<u64>().ok().and_then(|n| n.checked_add(1))
    } else {
        None
    }
    .filter(|next| next.checked_add(pages.len() as u64).is_some());
    let width = if last.is_empty() { 3 } else { number.len() };
    pages
        .iter()
        .enumerate()
        .map(|(i, page)| {
            let ext = page.rsplit_once('.').map_or("jpg", |(_, ext)| ext);
            match next {
                Some(next) => format!("{folder}{:0width$}.{ext}", next + i as u64),
                None => format!("{stem}_{:04}.{ext}", i + 1),
            }
        })
        .collect()
}

/// 保存済みの作品を書き換えるテストで共用する部品。
#[cfg(test)]
pub(crate) mod test_support {
    use super::*;
    use std::io::Write;

    use crate::model::{ScrapedWork, WorkMetadata};

    pub(crate) struct Fixture {
        pub(crate) dir: tempfile::TempDir,
    }

    impl Fixture {
        pub(crate) fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            std::fs::create_dir(dir.path().join(".staging")).unwrap();
            Self { dir }
        }

        /// `kind`の作品を、種別どおりの形式で保存する。
        pub(crate) fn work(&self, kind: WorkKind, pages: &[(&str, &[u8])]) -> PathBuf {
            let work = ScrapedWork {
                metadata: WorkMetadata::new("作品", "").kind(kind),
                pages: pages
                    .iter()
                    .enumerate()
                    .map(|(i, (name, bytes))| PageImage::in_memory(i as u32, *name, bytes.to_vec()))
                    .collect(),
            };
            let path = self.dir.path().join(cbz::output_name("作品", &work));
            cbz::write_work(&path, work).unwrap();
            path
        }

        /// 他のツールで作ったcbz。
        pub(crate) fn zip(&self, entries: &[(&str, &[u8])]) -> PathBuf {
            let path = self.dir.path().join("他.cbz");
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
            for (name, bytes) in entries {
                zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
                zip.write_all(bytes).unwrap();
            }
            zip.finish().unwrap();
            path
        }

        pub(crate) fn files(&self, files: &[(&str, &[u8])]) -> Vec<ImportFile> {
            files
                .iter()
                .map(|(name, bytes)| {
                    let mut file = tempfile::NamedTempFile::new_in(self.staging()).unwrap();
                    file.write_all(bytes).unwrap();
                    ImportFile {
                        name: name.to_string(),
                        path: file.into_temp_path(),
                    }
                })
                .collect()
        }

        pub(crate) fn staging(&self) -> PathBuf {
            self.dir.path().join(".staging")
        }

        pub(crate) fn append(&self, work: &Path, files: &[(&str, &[u8])]) -> Result<AppendedFiles, AppendError> {
            append_files(work, self.files(files), &self.staging(), None)
        }
    }

    /// ページの名前と中身を、ビューアに出る順に返す。
    pub(crate) fn pages(path: &Path) -> Vec<(String, Vec<u8>)> {
        let count = library::read_entry(path).unwrap().page_count;
        (0..count)
            .map(|i| library::read_page(path, i).unwrap())
            .map(|p| (p.file_name, p.bytes))
            .collect()
    }

    pub(crate) fn zip_text(path: &Path, name: &str) -> Option<String> {
        let mut zip = zip::ZipArchive::new(std::fs::File::open(path).unwrap()).unwrap();
        let entry = zip.by_name(name).ok()?;
        Some(std::io::read_to_string(entry).unwrap())
    }
}

#[cfg(test)]
mod tests {
    use super::test_support::{Fixture, pages, zip_text};
    use super::*;
    use std::time::{Duration, SystemTime};

    fn names(path: &Path) -> Vec<String> {
        pages(path).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn pages_are_added_to_the_end_of_a_cbz() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Manga, &[("a.png", b"p0"), ("b.png", b"p1")]);
        let result = f.append(&work, &[("b.png", b"new1"), ("a.jpg", b"new2")]).unwrap();
        assert_eq!(
            result,
            AppendedFiles {
                page_count: 4,
                added_pages: 2,
                added_attachments: 0,
                thumbnail_changed: false,
            }
        );
        let expected = [
            ("000.png", b"p0".to_vec()),
            ("001.png", b"p1".to_vec()),
            ("002.png", b"new1".to_vec()),
            ("003.jpg", b"new2".to_vec()),
        ];
        assert_eq!(pages(&work), expected.map(|(n, b)| (n.to_string(), b)));
        assert_eq!(
            std::fs::read_dir(f.staging()).unwrap().count(),
            0,
            "作業ファイルを残さない"
        );
    }

    #[test]
    fn new_pages_sort_last_whatever_the_existing_names_are() {
        for existing in [
            &["ch1/1.jpg", "ch2/p9.jpg"][..],
            &["ch1/1.jpg", "ch2/010.jpg"],
            &["cover.jpg", "page10.jpg", "page2.jpg"],
            &["999.jpg"],
            &["18446744073709551615.jpg"],
            &["あとがき.png"],
            &["a_.png", "a_0001.png"],
        ] {
            let f = Fixture::new();
            let entries: Vec<_> = existing.iter().map(|n| (*n, b"old".as_slice())).collect();
            let work = f.zip(&entries);
            f.append(&work, &[("x.png", b"new1"), ("a.png", b"new2")]).unwrap();
            let bytes: Vec<_> = pages(&work).into_iter().map(|(_, b)| b).collect();
            assert_eq!(bytes.len(), existing.len() + 2, "{existing:?}");
            assert_eq!(bytes[existing.len()..], [b"new1", b"new2"], "{:?}", names(&work));
        }
    }

    #[test]
    fn only_page_count_changes_in_comic_info() {
        let f = Fixture::new();
        let info = "<?xml version=\"1.0\"?><ComicInfo><Series>シリーズ</Series><PageCount>1</PageCount></ComicInfo>";
        let work = f.zip(&[("1.png", b"x"), ("ComicInfo.xml", info.as_bytes())]);
        f.append(&work, &[("2.png", b"y")]).unwrap();
        let xml = zip_text(&work, "ComicInfo.xml").unwrap();
        assert!(xml.contains("<Series>シリーズ</Series>"), "{xml}");
        assert!(xml.contains("<PageCount>2</PageCount>"), "{xml}");
        assert_eq!(xml.matches("<PageCount>").count(), 1, "{xml}");
    }

    #[test]
    fn comic_info_that_is_missing_or_unreadable_is_left_alone() {
        let f = Fixture::new();
        let work = f.zip(&[("1.png", b"x")]);
        f.append(&work, &[("2.png", b"y")]).unwrap();
        assert_eq!(zip_text(&work, "ComicInfo.xml"), None);

        let work = f.zip(&[("1.png", b"x"), ("ComicInfo.xml", b"broken")]);
        f.append(&work, &[("2.png", b"y")]).unwrap();
        assert_eq!(zip_text(&work, "ComicInfo.xml").as_deref(), Some("broken"));
    }

    #[test]
    fn comics_accept_only_images() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Manga, &[("a.png", b"p0")]);
        let before = std::fs::read(&work).unwrap();
        for files in [
            &[("x.zip", b"x".as_slice())][..],
            &[("x.mp4", b"x")],
            &[("x.mp3", b"x")],
            &[("1.png", b"x"), ("x.zip", b"x")],
            &[(".DS_Store", b"x")],
        ] {
            let error = f.append(&work, files).unwrap_err();
            assert!(matches!(error, AppendError::Invalid(_)), "{error}");
        }
        assert_eq!(std::fs::read(&work).unwrap(), before);
        assert!(!cbz::files_dir_for(&work).exists());
    }

    #[test]
    fn galleries_take_images_and_videos_as_pages_and_the_rest_as_attachments() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Illustration, &[("a.png", b"p0")]);
        let result = f
            .append(
                &work,
                &[("2.png", b"i"), ("a.mp4", b"v"), ("b.zip", b"z"), ("c.cbz", b"c")],
            )
            .unwrap();
        assert_eq!(
            (result.page_count, result.added_pages, result.added_attachments),
            (3, 2, 2)
        );
        assert_eq!(names(&work), ["000.png", "001.png", "002.mp4"]);
        let info = std::fs::read_to_string(work.join("ComicInfo.xml")).unwrap();
        assert!(info.contains("<PageCount>3</PageCount>"), "{info}");
        let attachments = cbz::files_dir_for(&work);
        assert_eq!(std::fs::read(attachments.join("b.zip")).unwrap(), b"z");
        assert_eq!(std::fs::read(attachments.join("c.cbz")).unwrap(), b"c");
    }

    /// 動画を含むためフォルダで保存された作品は、種別が漫画でもコミックではない。
    #[test]
    fn a_manga_saved_as_a_folder_is_a_gallery() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Manga, &[("a.mp4", b"v0")]);
        assert!(work.is_dir());
        let result = f.append(&work, &[("b.mp4", b"v1"), ("c.zip", b"z")]).unwrap();
        assert_eq!((result.page_count, result.added_attachments), (2, 1));
    }

    #[test]
    fn a_gallery_saved_as_cbz_takes_videos_as_attachments() {
        let f = Fixture::new();
        let info = "<ComicInfo><Format>Illustration</Format></ComicInfo>";
        let work = f.zip(&[("1.png", b"x"), ("ComicInfo.xml", info.as_bytes())]);
        assert_eq!(library::read_entry(&work).unwrap().kind, WorkKind::Illustration);
        let before = std::fs::read(&work).unwrap();
        let result = f.append(&work, &[("a.mp4", b"v")]).unwrap();
        assert_eq!(
            (result.page_count, result.added_pages, result.added_attachments),
            (1, 0, 1)
        );
        assert_eq!(std::fs::read(&work).unwrap(), before, "作品には触れない");
    }

    #[test]
    fn an_attachment_with_the_same_name_is_numbered() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Illustration, &[("a.png", b"p0")]);
        f.append(&work, &[("b.zip", b"old")]).unwrap();
        f.append(&work, &[("b.zip", b"new")]).unwrap();
        let dir = cbz::files_dir_for(&work);
        assert_eq!(std::fs::read(dir.join("b.zip")).unwrap(), b"old");
        assert_eq!(std::fs::read(dir.join("b (2).zip")).unwrap(), b"new");
    }

    #[test]
    fn the_modified_time_is_kept() {
        let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
        let modified = |path: &Path| std::fs::metadata(path).unwrap().modified().unwrap();
        for kind in [WorkKind::Manga, WorkKind::Illustration] {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0")]);
            let mut targets = vec![work.clone()];
            if work.is_dir() {
                targets.insert(0, work.join("ComicInfo.xml"));
            }
            for path in &targets {
                if path.is_dir() {
                    cbz::set_dir_modified(path, old).unwrap();
                } else {
                    // Windowsでは、読み取り用に開くと日時を変えられない。
                    let file = std::fs::File::options().write(true).open(path).unwrap();
                    file.set_modified(old).unwrap();
                }
            }
            f.append(&work, &[("b.png", b"p1")]).unwrap();
            for path in &targets {
                assert_eq!(modified(path), old, "{}", path.display());
            }
        }
    }

    #[test]
    fn a_failed_append_leaves_the_work_as_it_was() {
        for kind in [WorkKind::Manga, WorkKind::Illustration] {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0")]);
            let before = pages(&work);
            let mut files = f.files(&[("b.png", b"p1"), ("c.png", b"p2")]);
            if kind != WorkKind::Manga {
                files.extend(f.files(&[("d.zip", b"z")]));
            }
            std::fs::remove_file(&files[1].path).unwrap();
            let error = append_files(&work, files, &f.staging(), None).unwrap_err();
            assert!(matches!(error, AppendError::Write(_)), "{error}");
            assert_eq!(pages(&work), before);
            assert!(!cbz::files_dir_for(&work).exists());
            assert_eq!(std::fs::read_dir(f.staging()).unwrap().count(), 0);
        }
    }

    #[test]
    fn the_thumbnail_is_rebuilt_only_when_the_first_image_is_added() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Video, &[("a.mp4", b"v")]);
        let cache = library::thumbnail_cache_path(&work).unwrap();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"marker").unwrap();

        assert!(!f.append(&work, &[("b.mp4", b"v")]).unwrap().thumbnail_changed);
        assert_eq!(std::fs::read(&cache).unwrap(), b"marker");
        assert!(f.append(&work, &[("c.png", b"i")]).unwrap().thumbnail_changed);
        assert!(!cache.exists());
    }

    /// 応答が届かず、画面から同じ保存をやり直した場合。
    #[test]
    fn repeating_the_same_request_does_not_add_the_files_twice() {
        let f = Fixture::new();
        let work = f.work(WorkKind::Manga, &[("a.png", b"p0")]);
        let append = |id: &str| append_files(&work, f.files(&[("b.png", b"p1")]), &f.staging(), Some(id)).unwrap();
        let first = append("repeat-1");
        assert_eq!(append("repeat-1"), first);
        assert_eq!(names(&work).len(), 2);
        assert_eq!(std::fs::read_dir(f.staging()).unwrap().count(), 0);
        assert_eq!(append("repeat-2").page_count, 3, "別の保存なら同じファイルでも足す");
    }

    #[test]
    fn a_missing_work_is_not_found() {
        let f = Fixture::new();
        let folder = f.dir.path().join("ただのフォルダ");
        std::fs::create_dir(&folder).unwrap();
        let text = f.dir.path().join("a.txt");
        std::fs::write(&text, b"x").unwrap();
        for path in [f.dir.path().join("無い.cbz"), folder, text] {
            let error = f.append(&path, &[("1.png", b"x")]).unwrap_err();
            assert!(matches!(error, AppendError::NotFound(_)), "{error}");
        }
    }
}
