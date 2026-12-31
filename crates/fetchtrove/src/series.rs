//! 作品のシリーズ名と巻。`ComicInfo.xml`の`<Series>`と`<Number>`に持つ。

use std::path::Path;

use crate::append::{WORK_NOT_FOUND, work_exists};
use crate::page_edit::lock_works;
use crate::{cbz, library};

/// 作品の属するシリーズ。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Series {
    /// シリーズ名。シリーズは名前だけで見分ける。
    pub name: String,
    /// 巻。`3.5`や`上`もある。
    pub number: Option<String>,
}

impl Series {
    /// 前後の空白を除き、制御文字(XMLに書けないものがある)を空白にする。名前が空なら
    /// シリーズは無いものとし、`None`を返す。
    pub fn new(name: &str, number: Option<&str>) -> Option<Self> {
        let clean = |text: &str| {
            let text = text.replace(char::is_control, " ").trim().to_string();
            (!text.is_empty()).then_some(text)
        };
        Some(Self {
            name: clean(name)?,
            number: number.and_then(clean),
        })
    }
}

/// 作品`work`のシリーズを`series`にする(`None`なら消す)。ページと、`ComicInfo.xml`の
/// ほかの項目は変えない。更新日時は元に戻す(「最近追加」の並びを変えないため)。
///
/// 更新日時も大きさも変わらないことがあり、索引に反映し損ねると次の「更新」でも直らない。
/// そのため、反映できなければエラーにする。同じ値でもう一度呼べば反映される。
pub fn set_series(work: &Path, series: Option<&Series>, staging_dir: &Path) -> anyhow::Result<()> {
    let _lock = lock_works();
    anyhow::ensure!(work_exists(work), WORK_NOT_FOUND);
    let (_, current) = library::title_and_series(work)?;
    if current.as_ref() != series {
        match series {
            Some(series) => {
                let elements = [
                    ("Series", series.name.clone()),
                    // 巻が無くても空の要素を書く。無いと、`<Volume>`が巻として読まれる。
                    ("Number", series.number.clone().unwrap_or_default()),
                ];
                cbz::rewrite_comic_info(work, &elements, &[], staging_dir)?;
            }
            None => cbz::rewrite_comic_info(work, &[], &["Series", "Number"], staging_dir)?,
        }
    }
    library::index_work(work).map_err(|e| e.context("保存しましたが、一覧に反映できませんでした"))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use std::time::{Duration, SystemTime};

    use crate::append::test_support::{Fixture, pages, zip_text};
    use crate::model::{PageImage, ScrapedWork, WorkKind, WorkMetadata};

    fn series(name: &str, number: Option<&str>) -> Option<Series> {
        Series::new(name, number)
    }

    fn read(work: &Path) -> Option<Series> {
        library::title_and_series(work).unwrap().1
    }

    fn set(f: &Fixture, work: &Path, value: Option<Series>) -> anyhow::Result<()> {
        let result = set_series(work, value.as_ref(), &f.staging());
        assert_eq!(
            std::fs::read_dir(f.staging()).unwrap().count(),
            0,
            "作業ファイルを残さない"
        );
        result
    }

    fn comic_info(work: &Path) -> String {
        if work.is_dir() {
            std::fs::read_to_string(work.join("ComicInfo.xml")).unwrap()
        } else {
            zip_text(work, "ComicInfo.xml").unwrap()
        }
    }

    fn info_zip(f: &Fixture, elements: &str) -> PathBuf {
        let xml = format!("<ComicInfo><Title>他</Title>{elements}</ComicInfo>");
        f.zip(&[("1.png", b"p0"), ("ComicInfo.xml", xml.as_bytes())])
    }

    #[test]
    fn names_are_trimmed_and_an_empty_name_means_no_series() {
        assert_eq!(series(" \u{3000} ", Some("1")), None);
        let trimmed = series("\u{3000}連載\u{1}A ", Some(" ")).unwrap();
        assert_eq!((trimmed.name.as_str(), trimmed.number), ("連載 A", None));
    }

    #[test]
    fn series_is_written_and_read_back() {
        for kind in [WorkKind::Manga, WorkKind::Illustration] {
            let f = Fixture::new();
            let work = f.work(kind, &[("a.png", b"p0"), ("b.jpg", b"p1")]);
            let old = SystemTime::UNIX_EPOCH + Duration::from_secs(1_600_000_000);
            if work.is_dir() {
                cbz::set_dir_modified(&work, old).unwrap();
            } else {
                let file = std::fs::File::options().write(true).open(&work).unwrap();
                file.set_modified(old).unwrap();
            }
            let before = pages(&work);

            for value in [
                series("連載 & <記号>", Some("3.5")),
                series("連載", Some("上")),
                series("連載", None),
            ] {
                set(&f, &work, value.clone()).unwrap();
                assert_eq!(read(&work), value);
            }
            assert_eq!(comic_info(&work).matches("<Series>").count(), 1);
            assert_eq!(library::read_entry(&work).unwrap().title, "作品");
            assert_eq!(pages(&work), before);
            assert_eq!(std::fs::metadata(&work).unwrap().modified().unwrap(), old);
        }
    }

    #[test]
    fn clearing_the_series_removes_both_elements() {
        let f = Fixture::new();
        let work = info_zip(&f, "<Series>連載</Series><Number>2</Number><Tags>タグ</Tags>");
        assert_eq!(read(&work), series("連載", Some("2")));
        set(&f, &work, None).unwrap();
        assert_eq!(read(&work), None);
        let xml = comic_info(&work);
        assert!(!xml.contains("Series") && !xml.contains("Number"), "{xml}");
        assert!(
            xml.contains("<Tags>タグ</Tags>") && xml.contains("<Title>他</Title>"),
            "{xml}"
        );
    }

    #[test]
    fn volume_is_used_only_without_number() {
        let f = Fixture::new();
        let work = info_zip(&f, "<Series>連載</Series><Volume>-1</Volume>");
        assert_eq!(read(&work), series("連載", None), "-1は値が無いという意味");
        let work = info_zip(&f, "<Series>連載</Series><Number>2</Number><Volume>3</Volume>");
        assert_eq!(read(&work), series("連載", Some("2")));
        let work = info_zip(&f, "<Series>連載</Series><Volume>3</Volume>");
        assert_eq!(read(&work), series("連載", Some("3")));

        set(&f, &work, series("連載", None)).unwrap();
        assert_eq!(read(&work), series("連載", None), "空にした巻がVolumeの値に戻らない");
        assert!(comic_info(&work).contains("<Volume>3</Volume>"));
    }

    #[test]
    fn a_cbz_without_comic_info_gets_one() {
        let f = Fixture::new();
        let work = f.zip(&[("1.png", b"p0")]);
        set(&f, &work, series("連載", Some("1"))).unwrap();
        assert_eq!(read(&work), series("連載", Some("1")));
        assert_eq!(pages(&work), [("1.png".to_string(), b"p0".to_vec())]);
        assert_eq!(
            library::read_entry(&work).unwrap().title,
            "他",
            "題名はファイル名のまま"
        );
    }

    #[test]
    fn broken_comic_info_is_not_overwritten() {
        for broken in ["壊れている".as_bytes(), b"\xff\xfe<\0C\0"] {
            let f = Fixture::new();
            let work = f.zip(&[("1.png", b"p0"), ("ComicInfo.xml", broken)]);
            let before = std::fs::read(&work).unwrap();
            set(&f, &work, series("連載", None)).unwrap_err();
            assert_eq!(std::fs::read(&work).unwrap(), before);
        }
    }

    #[test]
    fn an_encrypted_cbz_is_refused() {
        let f = Fixture::new();
        let work = f.zip(&[("1.png", b"p0")]);
        // 暗号化の印(汎用フラグの最下位ビット)を、エントリと一覧の両方に付ける。
        let mut bytes = std::fs::read(&work).unwrap();
        let central = bytes.windows(4).position(|w| w == b"PK\x01\x02").unwrap();
        bytes[6] |= 1;
        bytes[central + 8] |= 1;
        std::fs::write(&work, &bytes).unwrap();
        let error = set(&f, &work, series("連載", None)).unwrap_err();
        assert!(format!("{error:#}").contains("暗号化"), "{error:#}");
        assert_eq!(std::fs::read(&work).unwrap(), bytes);
    }

    #[test]
    fn the_same_value_does_not_rewrite_the_file() {
        let f = Fixture::new();
        let work = info_zip(&f, "<Series> 連載 </Series><Number>2</Number>");
        let before = std::fs::read(&work).unwrap();
        set(&f, &work, series("連載", Some("2"))).unwrap();
        assert_eq!(std::fs::read(&work).unwrap(), before);
    }

    #[test]
    fn a_missing_work_is_an_error() {
        let f = Fixture::new();
        set(&f, &f.dir.path().join("無い.cbz"), None).unwrap_err();
    }

    #[test]
    fn a_series_from_a_plugin_is_saved() {
        let f = Fixture::new();
        let work = f.dir.path().join("作品.cbz");
        let metadata = WorkMetadata::new("作品", "").series(Some(" 連載 ".into()), Some("4".into()));
        let pages = vec![PageImage::in_memory(0, "a.png", b"p0".to_vec())];
        cbz::write_work(&work, ScrapedWork { metadata, pages }).unwrap();
        assert_eq!(read(&work), series("連載", Some("4")));
        assert_eq!(library::comic_info(&work).unwrap().series, series("連載", Some("4")));
    }
}
