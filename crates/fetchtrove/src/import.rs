//! 手元のファイル(画像・動画・cbz)を、プラグインを使わずに作品として保存する。
//!
//! - **画像・動画**: まとめて1つの作品にする。保存形式はダウンロードした作品と同じく
//!   種別で決まる([`crate::cbz::write_work_in`])。動画を含む作品は、指定された種別に
//!   よらずギャラリー([`WorkKind::Illustration`])にする。
//! - **cbz(画像入りのzipも)**: 1ファイルを1つの作品とし、cbzのまま保存する。
//!   `ComicInfo.xml`は、指定された項目だけを書き換えて残す。
//!
//! 保存先のフォルダ・名前の決め方と、ライブラリの索引への追加は、ダウンロードと同じ
//! ([`crate::download`])。

use std::fmt;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use zip::ZipArchive;

use crate::cbz::{self, MACOS_METADATA_PREFIX};
use crate::download::{BatchDownloader, StoreError, store_shared};
use crate::library;
use crate::model::{PageData, PageImage, ScrapedWork, WorkKind, WorkMetadata};
use crate::plugin_manager::PluginManager;

/// 登録時に指定できる作品の情報。空文字は未指定と同じ。
#[derive(Debug, Clone, Default)]
pub struct ImportMetadata {
    /// cbzでは、省略すると`ComicInfo.xml`のタイトル、無ければファイル名。
    pub title: Option<String>,
    pub author: Option<String>,
    pub tags: Vec<String>,
    pub description: Option<String>,
    /// 取得元のURL(http/https)。
    pub source_url: Option<String>,
    /// 画像の種別(省略時は漫画)。動画を含む作品とcbzでは使わない。
    pub kind: WorkKind,
    /// 保存先の、ライブラリ直下のフォルダ([`crate::user_folder`])の名前。
    pub folder: Option<String>,
}

/// 登録するファイル1つ。
#[derive(Debug)]
pub struct ImportFile {
    /// 元のファイル名。
    pub name: String,
    /// 中身を置いた一時ファイル([`BatchDownloader::staging_path`]の下に置けば、
    /// 保存時にコピーせず移動できる)。
    pub path: tempfile::TempPath,
}

#[derive(Debug)]
pub enum ImportError {
    /// ファイル・入力内容が正しくない。
    Invalid(String),
    /// 同じ取得元URLの作品が既にある、またはダウンロード中。
    Duplicate(String),
    Write(String),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Invalid(msg) | Self::Duplicate(msg) => f.write_str(msg),
            Self::Write(msg) => write!(f, "作品を保存できませんでした: {msg}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<StoreError> for ImportError {
    fn from(e: StoreError) -> Self {
        match e {
            StoreError::AlreadySaved(path) => Self::Duplicate(format!(
                "同じ取得元URLの作品が既に保存されています({})",
                path.file_name().unwrap_or_default().to_string_lossy()
            )),
            StoreError::InProgress => Self::Duplicate("同じ取得元URLの作品をダウンロード中です".to_string()),
            StoreError::FolderMissing => Self::Invalid("保存先のフォルダが見つかりません".to_string()),
            StoreError::Write(msg) => Self::Write(msg),
        }
    }
}

/// `files`(この順にページになる)を1つの作品として保存し、保存先を返す。
pub fn import_work(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    metadata: ImportMetadata,
    mut files: Vec<ImportFile>,
) -> Result<PathBuf, ImportError> {
    let metadata = normalize(metadata)?;
    // `.DS_Store`や、macOSがexFAT等に作る`._001.jpg`は作品の中身ではない。
    files.retain(|file| !file.name.starts_with('.'));
    let archives = files.iter().filter(|file| is_archive(&file.name)).count();
    match (archives, files.len()) {
        (_, 0) => Err(ImportError::Invalid("ファイルがありません".to_string())),
        (1, 1) => import_archive(downloader, manager, metadata, &files[0]),
        (0, _) => import_pages(downloader, manager, metadata, files),
        _ => Err(ImportError::Invalid(
            "cbz・zipは、1つの作品につき1ファイルだけを指定してください".to_string(),
        )),
    }
}

/// cbzとして取り込むファイル名か。
fn is_archive(name: &str) -> bool {
    Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cbz") || e.eq_ignore_ascii_case("zip"))
}

fn is_web_url(url: &str) -> bool {
    url::Url::parse(url).is_ok_and(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
}

/// 前後の空白・XMLに書けない制御文字を除き、空の項目を未指定にする。
fn normalize(metadata: ImportMetadata) -> Result<ImportMetadata, ImportError> {
    let line = |s: String| -> Option<String> {
        let s: String = s.chars().filter(|c| !c.is_control()).collect();
        let s = s.trim();
        (!s.is_empty()).then(|| s.to_string())
    };
    let source_url = metadata.source_url.and_then(line);
    if let Some(url) = &source_url
        && !is_web_url(url)
    {
        return Err(ImportError::Invalid(
            "取得元URLは、http://かhttps://で始まるURLにしてください".to_string(),
        ));
    }
    Ok(ImportMetadata {
        title: metadata.title.and_then(line),
        author: metadata.author.and_then(line),
        // `<Tags>`は`,`区切りで保存するため、`,`を含むタグは分けておく。
        tags: metadata
            .tags
            .iter()
            .flat_map(|tag| tag.split(','))
            .filter_map(|tag| line(tag.to_string()))
            .collect(),
        description: metadata
            .description
            .map(|s| {
                s.replace("\r\n", "\n")
                    .chars()
                    .filter(|c| !c.is_control() || matches!(c, '\n' | '\t'))
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty()),
        source_url,
        kind: metadata.kind,
        folder: metadata.folder,
    })
}

/// 画像・動画を1つの作品にする。ページにできないファイル(mp3等)は添付ファイルとして
/// 作品の隣に置く([`cbz::files_dir_for`])。
fn import_pages(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    metadata: ImportMetadata,
    files: Vec<ImportFile>,
) -> Result<PathBuf, ImportError> {
    let title = metadata
        .title
        .ok_or_else(|| ImportError::Invalid("タイトルを入力してください".to_string()))?;
    let item_url = canonical_url(manager, metadata.source_url);
    let mut work = ScrapedWork {
        metadata: WorkMetadata::new(title, &item_url)
            .author(metadata.author)
            .tags(metadata.tags)
            .description(metadata.description)
            .kind(metadata.kind),
        pages: files
            .into_iter()
            .enumerate()
            .map(|(index, file)| PageImage {
                index: index as u32,
                file_name: file.name,
                data: PageData::File(file.path),
            })
            .collect(),
    };
    // 動画を含む作品は、ページ送りではなくギャラリーで表示する。
    if work.has_video() {
        work.metadata.kind = WorkKind::Illustration;
    }
    let attachments = work.take_attachments();
    if work.pages.is_empty() {
        return Err(ImportError::Invalid(
            "画像(jpg・png・gif・webp・bmp・avif)か動画(mp4・webm)のファイルがありません".to_string(),
        ));
    }
    // 添付ファイルは書き出すときに改めて分けられる。
    work.pages.extend(attachments);

    let work_metadata = work.metadata.clone();
    let folder = work.saves_as_folder();
    Ok(store_shared(
        downloader,
        manager,
        &item_url,
        metadata.folder.as_deref(),
        &work_metadata,
        |stem| cbz::output_name_for(stem, folder),
        |path, staging_dir| cbz::write_work_in(path, work, Some(staging_dir)),
    )?)
}

/// cbz(画像入りのzip)を、cbzのまま1つの作品として保存する。
fn import_archive(
    downloader: &Mutex<BatchDownloader>,
    manager: &PluginManager,
    metadata: ImportMetadata,
    file: &ImportFile,
) -> Result<PathBuf, ImportError> {
    check_archive(&file.path, &file.name)?;
    let info =
        library::embedded_metadata(&file.path).map_err(|e| ImportError::Invalid(format!("{}: {e:#}", file.name)))?;
    let title = metadata
        .title
        .or(Some(info.title.trim().to_string()).filter(|title| !title.is_empty()))
        .unwrap_or_else(|| {
            let stem = Path::new(&file.name).file_stem().unwrap_or_default();
            stem.to_string_lossy().into_owned()
        });
    let embedded_url = Some(info.source_url).filter(|url| is_web_url(url));
    let item_url = canonical_url(manager, metadata.source_url.clone().or(embedded_url));

    let mut elements = vec![("Title", title.clone())];
    if let Some(author) = &metadata.author {
        elements.push(("Writer", author.clone()));
    }
    if !metadata.tags.is_empty() {
        elements.push(("Tags", metadata.tags.join(", ")));
    }
    if let Some(description) = metadata.description {
        elements.push(("Summary", description));
    }
    if metadata.source_url.is_some() {
        elements.push(("Web", item_url.clone()));
    }

    let work_metadata = WorkMetadata::new(title, &item_url)
        .author(metadata.author.or(info.author))
        .kind(info.kind);
    Ok(store_shared(
        downloader,
        manager,
        &item_url,
        metadata.folder.as_deref(),
        &work_metadata,
        |stem| cbz::output_name_for(stem, false),
        |path, staging_dir| cbz::write_imported_cbz(path, &file.path, &elements, staging_dir),
    )?)
}

/// zipとして開け、ページがあり、パスワードが掛かっていないことを確かめる。
fn check_archive(path: &Path, name: &str) -> Result<(), ImportError> {
    let open = || -> anyhow::Result<(bool, bool)> {
        let mut archive = ZipArchive::new(std::fs::File::open(path)?)?;
        let (mut has_page, mut encrypted) = (false, false);
        for i in 0..archive.len() {
            let entry = archive.by_index_raw(i)?;
            if entry.name().starts_with(MACOS_METADATA_PREFIX) {
                continue;
            }
            has_page |= library::is_page_image_entry(entry.name()) || library::is_page_video_entry(entry.name());
            encrypted |= entry.encrypted();
        }
        Ok((has_page, encrypted))
    };
    match open() {
        Err(e) => Err(ImportError::Invalid(format!("{name}を開けません: {e:#}"))),
        Ok((_, true)) => Err(ImportError::Invalid(format!(
            "{name}はパスワードが掛かっているため登録できません"
        ))),
        Ok((false, _)) => Err(ImportError::Invalid(format!("{name}に画像がありません"))),
        Ok(_) => Ok(()),
    }
}

/// 履歴はプラグインが正規化したURLで記録されるため、それにそろえる(URLが無ければ空文字)。
fn canonical_url(manager: &PluginManager, url: Option<String>) -> String {
    url.map(|url| manager.canonicalize(&url)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::user_folder::{create_folder, unlist_folder};
    use std::io::Write;

    struct Library {
        dir: tempfile::TempDir,
        downloader: Mutex<BatchDownloader>,
        manager: PluginManager,
    }

    impl Library {
        fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            Self {
                downloader: Mutex::new(BatchDownloader::try_new(dir.path().to_path_buf()).unwrap()),
                manager: PluginManager::empty(
                    crate::concurrency::DomainLimits::unlimited(),
                    crate::http::HttpOptions::default(),
                )
                .unwrap(),
                dir,
            }
        }

        /// `files`(名前と中身)を登録し、保存先をライブラリからの相対パスで返す。
        fn import(&self, metadata: ImportMetadata, files: &[(&str, &[u8])]) -> Result<PathBuf, ImportError> {
            let files = files
                .iter()
                .map(|(name, bytes)| {
                    let mut file = tempfile::NamedTempFile::new_in(self.dir.path()).unwrap();
                    file.write_all(bytes).unwrap();
                    ImportFile {
                        name: name.to_string(),
                        path: file.into_temp_path(),
                    }
                })
                .collect();
            let path = import_work(&self.downloader, &self.manager, metadata, files)?;
            Ok(path.strip_prefix(self.dir.path()).unwrap().to_path_buf())
        }

        fn entry(&self, path: &Path) -> library::WorkEntry {
            library::read_entry(&self.dir.path().join(path)).unwrap()
        }
    }

    fn titled(title: &str) -> ImportMetadata {
        ImportMetadata {
            title: Some(title.to_string()),
            ..Default::default()
        }
    }

    fn zip_of(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for (name, bytes) in entries {
            zip.start_file(*name, zip::write::SimpleFileOptions::default()).unwrap();
            zip.write_all(bytes).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }

    #[test]
    fn images_are_saved_in_order_in_the_format_of_their_kind() {
        let library = Library::new();
        let files: &[(&str, &[u8])] = &[("b.png", b"first"), ("a.jpg", b"second"), (".DS_Store", b"x")];
        let metadata = ImportMetadata {
            author: Some(" 作者 ".to_string()),
            tags: vec!["タグ1, タグ2".to_string()],
            ..titled("作品")
        };

        let manga = library.import(metadata.clone(), files).unwrap();
        assert_eq!(manga, Path::new("作者/作品.cbz"));
        let entry = library.entry(&manga);
        assert_eq!((entry.title.as_str(), entry.page_count), ("作品", 2));
        assert_eq!(entry.tags, ["タグ1", "タグ2"]);
        assert_eq!(entry.source_url, None);
        assert_eq!(entry.thumbnail.unwrap(), b"first");

        // 同じ名前の作品があっても上書きしない。
        let illustration = ImportMetadata {
            kind: WorkKind::Illustration,
            ..metadata
        };
        let folder = library.import(illustration, files).unwrap();
        assert_eq!(folder, Path::new("作者/作品 (2)"));
        assert_eq!(
            std::fs::read(library.dir.path().join(&folder).join("001.jpg")).unwrap(),
            b"second"
        );
    }

    #[test]
    fn files_that_are_not_pages_become_attachments_but_cannot_make_a_work_alone() {
        let library = Library::new();
        let path = library
            .import(titled("音声付き"), &[("a.mp4", b"video"), ("voice.mp3", b"voice")])
            .unwrap();
        assert_eq!(path, Path::new("音声付き"), "動画を含む作品は種別によらずフォルダ");
        assert!(library.dir.path().join("音声付き.files/voice.mp3").is_file());
        assert_eq!(
            library.entry(&path).kind,
            WorkKind::Illustration,
            "動画を含む作品はギャラリー"
        );

        let error = library.import(titled("音声"), &[("voice.mp3", b"voice")]).unwrap_err();
        assert!(matches!(error, ImportError::Invalid(_)), "{error}");
        let error = library
            .import(ImportMetadata::default(), &[("a.png", b"x")])
            .unwrap_err();
        assert!(matches!(error, ImportError::Invalid(_)), "{error}");
    }

    #[test]
    fn a_cbz_keeps_its_pages_and_comic_info_except_for_the_given_fields() {
        let library = Library::new();
        let info = "<?xml version=\"1.0\"?><ComicInfo><Title>元の題</Title><Writer>元の作者</Writer>\
                    <Series>シリーズ</Series></ComicInfo>";
        let cbz = zip_of(&[
            ("ch1/1.png", b"page"),
            ("__MACOSX/ch1/._1.png", b"junk"),
            ("ComicInfo.xml", info.as_bytes()),
        ]);

        let as_is = library
            .import(ImportMetadata::default(), &[("file.cbz", &cbz)])
            .unwrap();
        assert_eq!(as_is, Path::new("元の作者/元の題.cbz"));
        assert_eq!(library.entry(&as_is).page_count, 1);

        let edited = library.import(titled("新しい題"), &[("file.cbz", &cbz)]).unwrap();
        let entry = library.entry(&edited);
        assert_eq!(entry.title, "新しい題");
        assert_eq!(entry.author.as_deref(), Some("元の作者"));
        let mut saved = ZipArchive::new(std::fs::File::open(library.dir.path().join(&edited)).unwrap()).unwrap();
        let xml = std::io::read_to_string(saved.by_name("ComicInfo.xml").unwrap()).unwrap();
        assert!(xml.contains("<Series>シリーズ</Series>"), "{xml}");
        assert_eq!(xml.matches("<Title>").count(), 1, "{xml}");
    }

    #[test]
    fn a_zip_without_comic_info_is_named_after_the_file() {
        let library = Library::new();
        let zip = zip_of(&[("1.png", b"page")]);
        let path = library
            .import(ImportMetadata::default(), &[("第1巻.zip", &zip)])
            .unwrap();
        assert_eq!(path, Path::new("第1巻.cbz"));
        assert_eq!(library.entry(&path).title, "第1巻");
    }

    #[test]
    fn broken_and_pageless_archives_are_rejected_without_leaving_files() {
        let library = Library::new();
        let no_pages = zip_of(&[("readme.txt", b"x")]);
        let ok = zip_of(&[("1.png", b"page")]);
        for files in [
            vec![("broken.cbz", b"not a zip".as_slice())],
            vec![("text.zip", no_pages.as_slice())],
            vec![("a.cbz", ok.as_slice()), ("b.cbz", ok.as_slice())],
        ] {
            let error = library.import(ImportMetadata::default(), &files).unwrap_err();
            assert!(matches!(error, ImportError::Invalid(_)), "{error}");
        }
        assert!(library::list_work_paths(library.dir.path()).unwrap().is_empty());
    }

    #[test]
    fn a_source_url_is_recorded_as_downloaded_and_cannot_be_saved_twice() {
        let library = Library::new();
        let with_url = |url: &str| ImportMetadata {
            source_url: Some(url.to_string()),
            ..titled("作品")
        };
        let url = "https://example.com/works/1";
        let path = library.import(with_url(url), &[("a.png", b"x")]).unwrap();
        assert_eq!(path, Path::new("example.com/作品.cbz"));
        assert!(library.downloader.lock().unwrap().is_known(url));

        let error = library.import(with_url(url), &[("a.png", b"x")]).unwrap_err();
        assert!(matches!(error, ImportError::Duplicate(_)), "{error}");
        let error = library
            .import(with_url("javascript:alert(1)"), &[("a.png", b"x")])
            .unwrap_err();
        assert!(matches!(error, ImportError::Invalid(_)), "{error}");
    }

    fn into_folder(title: &str, author: Option<&str>) -> ImportMetadata {
        ImportMetadata {
            author: author.map(str::to_string),
            folder: Some("F".to_string()),
            ..titled(title)
        }
    }

    #[test]
    fn a_work_is_imported_into_a_folder() {
        let library = Library::new();
        create_folder(library.dir.path(), "F", false, &[]).unwrap();
        let png: &[(&str, &[u8])] = &[("a.png", b"x")];
        let saved = library.import(into_folder("作品", Some("作者")), png).unwrap();
        assert_eq!(saved, Path::new("F").join("作者").join("作品.cbz"));
        assert_eq!(
            library.import(into_folder("作品", None), png).unwrap(),
            Path::new("F").join("作品.cbz")
        );

        let zip = zip_of(&[("1.png", b"page")]);
        let saved = library
            .import(into_folder("本", Some("作者")), &[("b.zip", &zip)])
            .unwrap();
        assert_eq!(saved, Path::new("F").join("作者").join("本.cbz"));

        let url = "https://example.com/works/1";
        let with_url = || ImportMetadata {
            source_url: Some(url.to_string()),
            ..into_folder("URLあり", Some("作者"))
        };
        let saved = library.import(with_url(), png).unwrap();
        assert_eq!(saved, Path::new("F").join("作者").join("URLあり.cbz"));
        assert!(library.downloader.lock().unwrap().is_known(url));
        assert!(matches!(
            library.import(with_url(), png),
            Err(ImportError::Duplicate(_))
        ));
    }

    #[test]
    fn a_missing_folder_is_not_recreated() {
        let library = Library::new();
        let png: &[(&str, &[u8])] = &[("a.png", b"x")];
        let error = library.import(into_folder("作品", None), png).unwrap_err();
        assert!(
            matches!(&error, ImportError::Invalid(msg) if msg == "保存先のフォルダが見つかりません"),
            "{error}"
        );
        assert!(!library.dir.path().join("F").exists());

        create_folder(library.dir.path(), "F", false, &[]).unwrap();
        unlist_folder(library.dir.path(), "F").unwrap();
        assert!(matches!(
            library.import(into_folder("作品", None), png),
            Err(ImportError::Invalid(_))
        ));
        assert_eq!(std::fs::read_dir(library.dir.path().join("F")).unwrap().count(), 0);
        let left = std::fs::read_dir(library.dir.path())
            .unwrap()
            .map(|e| e.unwrap().file_name());
        assert!(left.into_iter().all(|name| name == "F"
            || name.to_string_lossy().starts_with(".comic")
            || name.to_string_lossy().starts_with(".fetchtrove")));
    }

    #[test]
    fn the_author_cannot_leave_the_folder() {
        let library = Library::new();
        create_folder(library.dir.path(), "F", false, &[]).unwrap();
        let saved = library
            .import(into_folder("作品", Some("../x")), &[("a.png", b"x")])
            .unwrap();
        assert!(saved.starts_with("F"), "{}", saved.display());
        assert!(!saved.iter().any(|part| part == ".."), "{}", saved.display());
    }
}
