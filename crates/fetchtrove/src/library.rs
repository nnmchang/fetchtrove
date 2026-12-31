//! 出力先ディレクトリに保存済みの作品を走査し、閲覧用の軽量な一覧情報や
//! ページ画像を取り出す。[`crate::cbz::write_cbz`] が書き出す形式
//! (`NNN.ext` のページファイル + `ComicInfo.xml`)を読み取る側。
//!
//! 作品の格納形式は2種類ある([`WorkContainer`])。
//!
//! - **cbz**(`作品名.cbz`): 漫画。上記の構成をzipにまとめたもの。
//! - **作品フォルダ**(`作品名/`): イラスト・動画と、動画を含む作品。同じ構成を
//!   zipにせず、フォルダにそのまま置いたもの。中身を他のアプリでも直接開け、
//!   配信時の`Range`指定もファイルの読み出しだけで済む。`ComicInfo.xml`を
//!   直下に持つフォルダだけを作品とみなす(それ以外のフォルダは無視する)。

use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Seek};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, UNIX_EPOCH};

use anyhow::Context;
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use sea_orm::sqlx::sqlite::SqliteConnectOptions;
use sea_orm::{
    ConnectOptions, Database, DatabaseConnection, FromQueryResult, QueryOrder, QuerySelect, TransactionTrait,
};
use serde::{Deserialize, Serialize};
use zip::ZipArchive;

use crate::model::{WorkKind, WorkMetadata};
use crate::series::Series;

mod query_syntax;
mod search;

pub use search::configure as configure_search_index;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "entries")]
    pub struct Model {
        /// `dir`(索引DBを持つディレクトリ)からの相対パス(ドメインサブ
        /// フォルダを含む)。[`super::relative_key`]参照。
        #[sea_orm(primary_key, auto_increment = false)]
        pub file_name: String,
        pub title: String,
        pub author: Option<String>,
        pub tags: String,
        pub page_count: i64,
        pub added_at: i64,
        pub source_url: Option<String>,
        /// `WorkKind::as_format`の値(`Manga`/`Illustration`)。
        pub kind: String,
        pub mtime_secs: i64,
        pub size: i64,
        pub description: Option<String>,
        /// 外部リンク(`WorkEntry::external_links`)のJSON配列。`NULL`は未読み取り。
        pub external_links: Option<String>,
        /// 取得元での掲載日時(`WorkEntry::published_at`)。
        pub published_at: Option<String>,
        /// `published_at`のUNIX時刻(並び替え用。オフセットの違う日時同士は
        /// 文字列のままでは正しく比べられないため)。
        pub published_ts: Option<i64>,
        /// この行を最後に追加・更新した時の変更番号(全文検索の索引との同期用。
        /// [`super::search`]参照)。この列を足す前の行は`NULL`。
        pub search_seq: Option<i64>,
        /// 動画ページを含むか(`WorkEntry::has_video`)。
        pub has_video: bool,
        /// シリーズ名(`WorkEntry::series`)。`NULL`は未読み取り、空文字は無し。
        pub series: Option<String>,
        /// シリーズの中での巻(`WorkEntry::series_number`)。
        pub series_number: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel as EntryActiveModel, Column as EntryColumn, Entity as Entries};

/// ライブラリ一覧の1件分。サムネイル以外の全ページ画像は読み込まない
/// 軽量な情報。
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkEntry {
    pub path: PathBuf,
    pub title: String,
    pub author: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    pub page_count: usize,
    /// cbzファイル自体のmtime(unix秒)。「最近追加」の判定に使う近似値
    /// (ダウンロード直後は書き込み時刻とほぼ一致するが、手動でファイルに
    /// 触った場合はズレる)。`#[serde(default)]`は、この列を追加する前の
    /// 既存の`.comic-scraper-library-index.json`キャッシュを壊さないため。
    #[serde(default)]
    pub added_at: i64,
    /// 取得元URL(`ComicInfo.xml`の`<Web>`)。このアプリで書き出したcbzには
    /// 必ず入るが、他ツール製cbzや手動で用意したファイルには無いことがある。
    /// `#[serde(default)]`は、この列を追加する前の既存の索引キャッシュ
    /// (`.comic-scraper-library-index.json`)を壊さないため
    /// ([`LEGACY_INDEX_JSON_FILE_NAME`]からの移行時、この列は移行元の
    /// JSONに元々存在しない場合があるため必須にできない)。
    #[serde(default)]
    pub source_url: Option<String>,
    /// 作品種別(`ComicInfo.xml`の`<Format>`)。`<Format>`が無い/未知の値の
    /// cbz(他ツール製や旧バージョンで書き出したもの)は`Manga`。
    #[serde(default)]
    pub kind: WorkKind,
    /// 概要文(`ComicInfo.xml`の`<Summary>`)。無ければ`None`。
    #[serde(default)]
    pub description: Option<String>,
    /// 外部のファイル共有サービスへのリンク([`external_links`]と同じもの)。
    /// `None`は未読み取り(この列を足す前に作った索引の行。全件の読み直しを
    /// 避けるため、必要になった時に[`external_links_indexed`]が補う)。
    #[serde(default)]
    pub external_links: Option<Vec<String>>,
    /// 取得元での掲載日時(`ComicInfo.xml`の独自の`<PublishedAt>`、無ければ
    /// 標準の`<Year>`/`<Month>`/`<Day>`)。[`scraper_plugin_protocol::date`]の正規形。
    #[serde(default)]
    pub published_at: Option<String>,
    /// 動画ページを含むか。
    #[serde(default)]
    pub has_video: bool,
    /// シリーズ名。空文字は、シリーズに属さないことを表す。`None`は未読み取り(この列を
    /// 足す前に作った索引の行。[`list_series_indexed`]等が補う)。
    #[serde(default)]
    pub series: Option<String>,
    /// シリーズの中での巻。
    #[serde(default)]
    pub series_number: Option<String>,
    /// 先頭ページの画像バイト列(サムネイル表示用)。
    #[serde(skip_serializing, skip_deserializing)]
    pub thumbnail: Option<Vec<u8>>,
}

/// シリーズを、[`WorkEntry::series`]と[`WorkEntry::series_number`]の値にする。
fn series_columns(series: Option<Series>) -> (Option<String>, Option<String>) {
    match series {
        Some(series) => (Some(series.name), series.number),
        None => (Some(String::new()), None),
    }
}

/// 2作品のタグ集合の類似度(Jaccard係数: 共通タグ数 ÷ タグの和集合数)。
/// 大文字小文字は区別しない。どちらかのタグが空、または共通タグが
/// 無ければ0。
pub fn tag_similarity(a: &[String], b: &[String]) -> f64 {
    if a.is_empty() || b.is_empty() {
        return 0.0;
    }
    let a: std::collections::HashSet<String> = a.iter().map(|t| t.to_lowercase()).collect();
    let b: std::collections::HashSet<String> = b.iter().map(|t| t.to_lowercase()).collect();
    let intersection = a.intersection(&b).count();
    if intersection == 0 {
        return 0.0;
    }
    intersection as f64 / a.union(&b).count() as f64
}

/// 取得元URLからホスト名を取り出す(`www.`は表示上のノイズなので除く)。作品の取得元
/// グループのキーにする。
pub fn extract_host(source_url: &str) -> Option<&str> {
    let after_scheme = source_url.split_once("://").map(|(_, rest)| rest).unwrap_or(source_url);
    let host = after_scheme.split(['/', '?', '#']).next()?;
    let host = host.strip_prefix("www.").unwrap_or(host);
    (!host.is_empty()).then_some(host)
}

fn file_mtime_secs(path: &Path) -> i64 {
    std::fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 作品`path`(cbzか作品フォルダ)の版。更新日時(ナノ秒)と大きさの16進で、ページを編集
/// ([`crate::page_edit`])すると必ず変わる。画面が読み込んだ後に変わったかの判定と、画像の
/// URLに使う。
pub fn work_version(path: &Path) -> std::io::Result<String> {
    let metadata = std::fs::metadata(path)?;
    let modified = match metadata.modified()?.duration_since(UNIX_EPOCH) {
        Ok(after) => format!("{:x}", after.as_nanos()),
        // 1970年より前の日時が付いたファイルもある。
        Err(before) => format!("n{:x}", before.duration().as_nanos()),
    };
    Ok(format!("{modified}-{:x}", metadata.len()))
}

/// `ComicInfo.xml`のエントリ名(cbz内)/ファイル名(作品フォルダ内)。
pub(crate) const COMIC_INFO_FILE_NAME: &str = "ComicInfo.xml";

/// 作品1件の格納形式(モジュールドキュメント参照)。どちらも「ページファイル群 +
/// `ComicInfo.xml`」という同じ構成なので、ページの列挙・読み込みだけを
/// 形式ごとに切り替え、並び順・メタデータの解釈は共通の処理を使う。
enum WorkContainer {
    Zip(ZipArchive<std::fs::File>),
    Dir(PathBuf),
}

impl WorkContainer {
    fn open(path: &Path) -> anyhow::Result<Self> {
        if path.is_dir() {
            Ok(Self::Dir(path.to_path_buf()))
        } else {
            Ok(Self::Zip(ZipArchive::new(std::fs::File::open(path)?)?))
        }
    }

    /// ページとして扱うエントリ名の一覧(未ソート)。
    fn page_names(&self) -> Vec<String> {
        match self {
            Self::Zip(zip) => zip
                .file_names()
                .filter(|n| is_page_name(n))
                .map(str::to_string)
                .collect(),
            // 作品フォルダは直下のファイルだけを見る(サブフォルダは辿らない)。
            Self::Dir(dir) => std::fs::read_dir(dir)
                .map(|entries| {
                    entries
                        .filter_map(|e| {
                            let e = e.ok()?;
                            if !e.file_type().ok()?.is_file() {
                                return None;
                            }
                            let name = e.file_name().into_string().ok()?;
                            is_page_name(&name).then_some(name)
                        })
                        .collect()
                })
                .unwrap_or_default(),
        }
    }

    /// 作品フォルダ内の`name`の実ファイルパス。`name`は[`Self::page_names`]か
    /// 固定のファイル名だけが渡る想定だが、フォルダの外を指さないよう
    /// パス区切り・`..`を含む名前は拒否する。
    fn dir_entry_path(dir: &Path, name: &str) -> Option<PathBuf> {
        if name.is_empty() || name.contains(['/', '\\']) || name == ".." || name == "." {
            return None;
        }
        Some(dir.join(name))
    }

    fn read(&mut self, name: &str) -> Option<Vec<u8>> {
        match self {
            Self::Zip(zip) => read_zip_entry(zip, name),
            Self::Dir(dir) => std::fs::read(Self::dir_entry_path(dir, name)?).ok(),
        }
    }

    /// 先頭`limit`バイトだけを読む(画像ヘッダーからの寸法取得用)。
    fn read_prefix(&mut self, name: &str, limit: u64) -> Option<Vec<u8>> {
        let mut prefix = Vec::new();
        match self {
            Self::Zip(zip) => {
                zip.by_name(name).ok()?.take(limit).read_to_end(&mut prefix).ok()?;
            }
            Self::Dir(dir) => {
                std::fs::File::open(Self::dir_entry_path(dir, name)?)
                    .ok()?
                    .take(limit)
                    .read_to_end(&mut prefix)
                    .ok()?;
            }
        }
        Some(prefix)
    }

    fn comic_info(&mut self) -> Option<ComicInfoXml> {
        parse_comic_info(&self.read(COMIC_INFO_FILE_NAME)?)
    }

    /// 画像の寸法を、全体を読まずに取得する。まず先頭
    /// [`DIMENSION_PROBE_BYTES`]だけ読んで試し、EXIF等でヘッダーが長く
    /// 失敗した場合のみ全体を読んでやり直す(以前は常に全ページを丸ごと
    /// 読んでおり、ページ数の多いcbzを開くと全画像分のI/Oと解凍が発生した)。
    fn dimensions(&mut self, name: &str) -> Option<(u32, u32)> {
        let prefix = self.read_prefix(name, DIMENSION_PROBE_BYTES)?;
        if let Some(d) = image_dimensions(&prefix) {
            return Some(d);
        }
        if (prefix.len() as u64) < DIMENSION_PROBE_BYTES {
            // 先頭で全体を読み切っている=これ以上読んでも結果は変わらない。
            return None;
        }
        image_dimensions(&self.read(name)?)
    }
}

/// `dir`配下を再帰的に走査し、見つかった作品(cbzファイルと作品フォルダ)の
/// パスを列挙する(サブディレクトリの深さに制限は無い)。
///
/// 作品フォルダかどうかは`ComicInfo.xml`の有無で判定する(フォルダの数だけ
/// statが増えるが、ファイル単体のcbzには追加のstatは発生しない)。`.`で
/// 始まるフォルダ(サムネイルキャッシュ・書き出し途中の一時フォルダ)は
/// 作品として扱わない。`ComicInfo.xml`を持たない非表示フォルダは
/// (ドメインサブフォルダ・ユーザーが作った整理用フォルダ等)単なる中間
/// フォルダとみなし、直下をさらに同じ規則で再帰的に見る(`ComicInfo.xml`を
/// 直下に持つフォルダに達したらそこで止め、その内部は辿らない)。これにより、
/// 新しい保存構造(`output_dir/<domain>/<作品>`)や旧バージョンで`dir`直下に
/// フラットに保存された作品に加え、ユーザーが手動で作ったサブフォルダの
/// 何階層下にある作品も読み取れる。
pub fn list_work_paths(dir: &Path) -> std::io::Result<Vec<PathBuf>> {
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(dir)? {
        let entry = entry?;
        let path = entry.path();
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            let hidden = entry.file_name().to_str().is_none_or(|n| n.starts_with('.'));
            if hidden {
                continue;
            }
            if path.join(COMIC_INFO_FILE_NAME).is_file() {
                paths.push(path);
            } else {
                paths.extend(list_work_paths(&path)?);
            }
        } else if path.extension().and_then(|e| e.to_str()) == Some("cbz") {
            paths.push(path);
        }
    }
    Ok(paths)
}

/// 索引の鮮度判定に使う、作品の`(mtime(unix秒), サイズ)`。
///
/// 作品フォルダ自体のmtimeはページの追加・削除(と、書き出し時の
/// `rename`)でしか変わらず、`ComicInfo.xml`をその場で書き換えても
/// 変わらない。そのため、フォルダと`ComicInfo.xml`のmtimeの新しい方と、
/// `ComicInfo.xml`のサイズを使う。
fn work_stat(path: &Path) -> Option<(u64, u64)> {
    let mtime_of = |m: &std::fs::Metadata| {
        m.modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0)
    };
    let metadata = std::fs::metadata(path).ok()?;
    if metadata.is_dir() {
        let info = std::fs::metadata(path.join(COMIC_INFO_FILE_NAME)).ok()?;
        Some((mtime_of(&metadata).max(mtime_of(&info)), info.len()))
    } else {
        Some((mtime_of(&metadata), metadata.len()))
    }
}

/// ビューアで表示する1ページ分。
#[derive(Debug, Clone)]
pub struct WorkPage {
    pub file_name: String,
    pub bytes: Vec<u8>,
    /// 画像の横/縦ピクセル数(取得できた場合)。見開き自動判定に使う。
    pub dimensions: Option<(u32, u32)>,
    /// 動画ページ(`PAGE_VIDEO_EXTENSIONS`)かどうか。ビューアが`<img>`ではなく
    /// `<video>`で描画する必要があるかの判定に使う。
    pub is_video: bool,
}

/// `dir`配下をサブディレクトリまで再帰的に走査し、見つかった作品
/// (cbz・作品フォルダ)のタイトル/ページ数/先頭ページのサムネイルを
/// 読み込む。壊れているファイル(zipとして開けない等)はスキップする。
/// ディレクトリが存在しない場合は空の一覧を返す。
pub fn scan_dir(dir: &Path) -> anyhow::Result<Vec<WorkEntry>> {
    let mut entries = Vec::new();
    if !dir.is_dir() {
        return Ok(entries);
    }
    for path in list_work_paths(dir)? {
        if let Ok(manga) = read_entry(&path) {
            entries.push(manga);
        }
    }
    entries.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(entries)
}

/// 1件だけ(1個のcbz・作品フォルダ)を読み込む。Webサーバーのサムネイル
/// 配信APIなど、フォルダ全体を [`scan_dir`] しなくても済む場面向け。
pub fn read_entry(path: &Path) -> anyhow::Result<WorkEntry> {
    let mut container = WorkContainer::open(path)?;

    let mut page_names = container.page_names();
    sort_natural(&mut page_names);

    let ComicInfoXml {
        title,
        author,
        tags,
        source_url,
        kind,
        description,
        links,
        published_at,
        series,
        ..
    } = container.comic_info().unwrap_or_default();
    let title = if title.is_empty() { fallback_title(path) } else { title };
    let (series, series_number) = series_columns(series);
    let external_links = Some(crate::debrid::hoster_links(
        links.iter().map(String::as_str),
        description.as_deref(),
    ));

    let thumbnail = first_image_page(&page_names).and_then(|name| container.read(name));

    Ok(WorkEntry {
        path: path.to_path_buf(),
        title,
        author,
        tags,
        page_count: page_names.len(),
        has_video: page_names.iter().any(|name| is_page_video_entry(name)),
        added_at: file_mtime_secs(path),
        source_url,
        kind,
        description,
        external_links,
        published_at,
        series,
        series_number,
        thumbnail,
    })
}

/// 作品のページ名(ビューアに出る順)と種別。
pub(crate) struct PageListing {
    pub names: Vec<String>,
    pub kind: WorkKind,
}

pub(crate) fn page_listing(path: &Path) -> anyhow::Result<PageListing> {
    let mut container = WorkContainer::open(path)?;
    let mut names = container.page_names();
    sort_natural(&mut names);
    let kind = container.comic_info().unwrap_or_default().kind;
    Ok(PageListing { names, kind })
}

/// `ComicInfo.xml`の取得元URL(`<Web>`)だけを軽量に取得する。[`read_entry`]と
/// 違い、ページ一覧やサムネイル(先頭ページ画像の展開)は行わない。
/// メタデータ全件ではなくURLだけが必要な場面向け。
pub fn source_url_of(path: &Path) -> Option<String> {
    let mut container = WorkContainer::open(path).ok()?;
    container.comic_info()?.source_url
}

/// `ComicInfo.xml`に書かれた情報。`ComicInfo.xml`が無い、または項目が無ければ、
/// タイトル・取得元URLは空にする。
pub(crate) fn embedded_metadata(path: &Path) -> anyhow::Result<WorkMetadata> {
    let info = WorkContainer::open(path)?.comic_info().unwrap_or_default();
    Ok(WorkMetadata::new(info.title, info.source_url.unwrap_or_default())
        .author(info.author)
        .kind(info.kind))
}

/// `ComicInfo.xml`だけを読み、作品の題名とシリーズを返す。
pub fn title_and_series(path: &Path) -> anyhow::Result<(String, Option<Series>)> {
    let info = WorkContainer::open(path)?.comic_info().unwrap_or_default();
    let title = if info.title.is_empty() {
        fallback_title(path)
    } else {
        info.title
    };
    Ok((title, info.series))
}

/// 作品を開き、全ページを読み込んで返す(ビューア用)。`(タイトル, ページ一覧)`。
pub fn open_work(path: &Path) -> anyhow::Result<(String, Vec<WorkPage>)> {
    let mut container = WorkContainer::open(path)?;

    let mut page_names = container.page_names();
    sort_natural(&mut page_names);

    let ComicInfoXml { title, .. } = container.comic_info().unwrap_or_default();
    let title = if title.is_empty() { fallback_title(path) } else { title };

    let mut pages = Vec::with_capacity(page_names.len());
    for name in page_names {
        let is_video = is_page_video_entry(&name);
        let bytes = container
            .read(&name)
            .ok_or_else(|| anyhow::anyhow!("作品内のページを読み込めませんでした: {name}"))?;
        let dimensions = (!is_video).then(|| image_dimensions(&bytes)).flatten();
        pages.push(WorkPage {
            file_name: name,
            bytes,
            dimensions,
            is_video,
        });
    }

    Ok((title, pages))
}

/// [`scan_dir`] の軽量版。サムネイル画像は読み込まず、タイトル/著者/
/// ページ数だけを返す。サムネイルはページ本体の展開(zip解凍)を伴い、
/// 件数の多いフォルダでは無視できないコストになるため、一覧表示では
/// 使わず [`read_entry`] 等で1件ずつ遅延取得する側に任せる。
/// I/Oのレイテンシを隠すため複数スレッドで並行に読む。
pub fn scan_dir_meta(dir: &Path) -> anyhow::Result<Vec<WorkEntry>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    let paths = list_work_paths(dir)?;

    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let mut chunks: Vec<Vec<PathBuf>> = vec![Vec::new(); worker_count];
    for (i, path) in paths.into_iter().enumerate() {
        chunks[i % worker_count].push(path);
    }

    let mut entries: Vec<WorkEntry> = std::thread::scope(|scope| {
        chunks
            .into_iter()
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .into_iter()
                        .filter_map(|p| read_entry_meta(&p).ok())
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });

    entries.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(entries)
}

fn read_entry_meta(path: &Path) -> anyhow::Result<WorkEntry> {
    let mut container = WorkContainer::open(path)?;

    let page_names = container.page_names();
    let ComicInfoXml {
        title,
        author,
        tags,
        source_url,
        kind,
        description,
        links,
        published_at,
        series,
        ..
    } = container.comic_info().unwrap_or_default();
    let title = if title.is_empty() { fallback_title(path) } else { title };
    let (series, series_number) = series_columns(series);
    let external_links = Some(crate::debrid::hoster_links(
        links.iter().map(String::as_str),
        description.as_deref(),
    ));

    Ok(WorkEntry {
        path: path.to_path_buf(),
        title,
        author,
        tags,
        page_count: page_names.len(),
        has_video: page_names.iter().any(|name| is_page_video_entry(name)),
        added_at: file_mtime_secs(path),
        source_url,
        kind,
        description,
        external_links,
        published_at,
        series,
        series_number,
        thumbnail: None,
    })
}

/// [`read_entry_meta`] に加えて、先頭ページを縮小したサムネイルを
/// [`thumbnail_cache_path`] へ書き出す。cbzはこの時点でどのみち開くため、
/// [`scan_dir_indexed`] の(再)スキャン時にまとめて済ませておくことで、
/// 後段の `/api/library/thumbnail` がcbzを再度開かずに済むようにする。
fn read_entry_meta_and_cache_thumbnail(path: &Path) -> anyhow::Result<WorkEntry> {
    let mut container = WorkContainer::open(path)?;

    let mut page_names = container.page_names();
    sort_natural(&mut page_names);
    let ComicInfoXml {
        title,
        author,
        tags,
        source_url,
        kind,
        description,
        links,
        published_at,
        series,
        ..
    } = container.comic_info().unwrap_or_default();
    let title = if title.is_empty() { fallback_title(path) } else { title };
    let (series, series_number) = series_columns(series);
    let external_links = Some(crate::debrid::hoster_links(
        links.iter().map(String::as_str),
        description.as_deref(),
    ));

    // サムネイル生成(zipエントリの展開+リサイズ+JPEG再エンコード)は
    // ここでの処理の大半を占める重い部分。索引のメタデータだけが古くなった
    // 場合(例: `WorkEntry`にフィールドを追加して索引ファイル自体を
    // 作り直させた場合)でも、キャッシュ済みのサムネイルがまだ存在するなら
    // 再生成せずそのまま使う。
    let cache_path = thumbnail_cache_path(path);
    let cache_exists = cache_path.as_deref().is_some_and(Path::exists);
    if !cache_exists
        && let Some(first) = first_image_page(&page_names)
        && let Some(raw) = container.read(first)
        && let Some(resized) = resize_thumbnail(&raw)
        && let Some(cache_path) = &cache_path
    {
        write_thumbnail_cache(cache_path, &resized);
    }

    Ok(WorkEntry {
        path: path.to_path_buf(),
        title,
        author,
        tags,
        page_count: page_names.len(),
        has_video: page_names.iter().any(|name| is_page_video_entry(name)),
        added_at: file_mtime_secs(path),
        source_url,
        kind,
        description,
        external_links,
        published_at,
        series,
        series_number,
        thumbnail: None,
    })
}

/// サムネイル画像を取得する。[`scan_dir_indexed`] が作ったキャッシュ
/// ([`thumbnail_cache_path`])があればそれを返す(cbzを開かず高速)。
/// キャッシュがまだ無い場合(索引作成前に呼ばれた等)は、従来どおり
/// cbzから直接1ページ目を取り出す。
pub fn read_thumbnail(entry_path: &Path) -> anyhow::Result<Vec<u8>> {
    if let Some(cache_path) = thumbnail_cache_path(entry_path)
        && let Ok(bytes) = std::fs::read(&cache_path)
    {
        return Ok(bytes);
    }
    let entry = read_entry(entry_path)?;
    entry.thumbnail.ok_or_else(|| anyhow::anyhow!("サムネイルがありません"))
}

/// 静止画のページが無い作品フォルダの、最初の動画ページ。静止画があるか、動画も
/// 無ければ`None`。
fn video_for_thumbnail(entry_path: &Path) -> Option<PathBuf> {
    if !entry_path.is_dir() {
        return None;
    }
    let mut names = WorkContainer::open(entry_path).ok()?.page_names();
    if first_image_page(&names).is_some() {
        return None;
    }
    sort_natural(&mut names);
    names.first().map(|name| entry_path.join(name))
}

/// 動画だけの作品のサムネイルとして、画像`image`(アップロードした画面が動画から
/// 切り出したもの)をキャッシュに保存する。静止画のページがある作品では何もしない。
pub fn set_video_thumbnail(entry_path: &Path, image: &[u8]) {
    if video_for_thumbnail(entry_path).is_some()
        && let Some(resized) = resize_thumbnail(image)
        && let Some(cache_path) = thumbnail_cache_path(entry_path)
    {
        write_thumbnail_cache(&cache_path, &resized);
    }
}

/// 動画だけの作品のサムネイルを、`ffmpeg`(実行ファイル)で動画から作ってキャッシュに
/// 保存し、返す。静止画のページがある作品と、フレームを取り出せない動画はエラー。
pub fn create_video_thumbnail(entry_path: &Path, ffmpeg: &Path) -> anyhow::Result<Vec<u8>> {
    /// フレームを取り出せなかった動画と、その更新時刻。一覧を表示するたびに
    /// 試さないように覚えておく。
    static FAILED: LazyLock<Mutex<HashSet<(PathBuf, i64)>>> = LazyLock::new(Mutex::default);

    let video = video_for_thumbnail(entry_path).context("サムネイルにする動画がありません")?;
    let cache_path = thumbnail_cache_path(entry_path).context("サムネイルの保存先がありません")?;
    // 一覧の表示では多数の作品が同時に要求されるため、ffmpegは1つずつ動かす。
    let mut failed = FAILED.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    // 待っている間に、同じ作品への別の要求が作っていればそれを使う。
    if let Ok(bytes) = std::fs::read(&cache_path) {
        return Ok(bytes);
    }
    let key = (video, file_mtime_secs(entry_path));
    if failed.contains(&key) {
        anyhow::bail!("動画からサムネイルを作れません");
    }
    let resized = crate::tools::video_frame(ffmpeg, &key.0, THUMBNAIL_MAX_DIM)
        .and_then(|frame| resize_thumbnail(&frame).context("取り出したフレームを読めません"));
    match resized {
        Ok(resized) => {
            write_thumbnail_cache(&cache_path, &resized);
            Ok(resized)
        }
        Err(e) => {
            eprintln!("警告: 動画のサムネイルを作れませんでした({}): {e:#}", key.0.display());
            failed.insert(key);
            Err(e)
        }
    }
}

fn write_thumbnail_cache(cache_path: &Path, jpeg: &[u8]) {
    if let Some(parent) = cache_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Err(e) = std::fs::write(cache_path, jpeg) {
        eprintln!("警告: サムネイルキャッシュの保存に失敗しました: {e}");
    }
}

// 出力先に置くファイルの名前(`.comic-scraper-*`。履歴DB・作業フォルダ等も同じ)は旧名のまま。
// 変えると、既存のライブラリの索引・履歴・サムネイルが見つからず、すべて作り直しになる。
//
// v2: `WorkEntry`に`source_url`を追加した際、ファイル名自体を変えて
// 索引を作り直させている(mtime/サイズが変わらない既存ファイルは
// 索引のキャッシュヒット判定をすり抜けるため、フィールド追加だけでは
// 既存分に新しい値が入らない)。移行専用に読むだけなので残す
// ([`migrate_legacy_json_index`]参照)。
const LEGACY_INDEX_JSON_FILE_NAME: &str = ".comic-scraper-library-index.v2.json";
// v3: 単一JSONファイル(変更が1件でもあれば全件を書き直す)からSQLiteへ
// 移行した際にファイル名を変えている。理由はv2と同じく、既存の
// `.v2.json`を持つフォルダで自動的に(空の状態から)移行処理が走るように
// するため。
pub(crate) const INDEX_DB_FILE_NAME: &str = ".comic-scraper-library-index.v3.sqlite3";
pub(crate) const THUMBNAIL_CACHE_DIR: &str = ".comic-scraper-thumbnails";
/// サムネイルの縮小先の最大辺(px)。一覧では150x190前後でしか表示しない
/// ため、これで十分な解像度でありながら元画像よりずっと軽い。
const THUMBNAIL_MAX_DIM: u32 = 320;

/// 索引DB内でこの作品を一意に特定するためのキー。`dir`(ライブラリの出力先
/// ディレクトリ)からの相対パスの文字列表現(ドメインサブフォルダを含む)。
/// `<domain>/<作品名>`という保存構造([`crate::download`]参照)により、
/// `dir`直下のファイル名だけでは複数ドメイン間で衝突しうるため、単純な
/// ファイル名ではなく相対パス全体をキーにする。
fn relative_key(dir: &Path, path: &Path) -> Option<String> {
    path.strip_prefix(dir).ok()?.to_str().map(str::to_string)
}

/// `entry_path`(cbzの実体)に対応するサムネイルキャッシュファイルの場所。
/// cbzと同じディレクトリ直下の `.comic-scraper-thumbnails/` に置く。
/// まだ作られていない場合もある(存在するかは呼び出し側で確かめる)。
pub fn thumbnail_cache_path(entry_path: &Path) -> Option<PathBuf> {
    let dir = entry_path.parent()?;
    let file_name = entry_path.file_name()?.to_str()?;
    Some(dir.join(THUMBNAIL_CACHE_DIR).join(format!("{file_name}.jpg")))
}

/// 元画像を [`THUMBNAIL_MAX_DIM`] 以下に縮小し、JPEGとして再エンコードする。
/// (フォーマットを問わず縮小後は毎回JPEGにすることで、キャッシュ側の
/// 拡張子/MIME判定を単純にできる。)画像として読めなければ`None`。
pub fn resize_thumbnail(bytes: &[u8]) -> Option<Vec<u8>> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.thumbnail(THUMBNAIL_MAX_DIM, THUMBNAIL_MAX_DIM);
    let mut out = Vec::new();
    resized
        .write_to(&mut Cursor::new(&mut out), image::ImageFormat::Jpeg)
        .ok()?;
    Some(out)
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct IndexedEntry {
    entry: WorkEntry,
    mtime_secs: u64,
    size: u64,
}

/// 旧v2形式(単一JSONファイル)の索引。[`migrate_legacy_json_index`]での
/// 読み込み専用に残している(現行の保存先はSQLite、下記参照)。
#[derive(Debug, Default, Serialize, Deserialize)]
struct LibraryIndex {
    /// ファイル名(`dir` 直下、拡張子込み)をキーにする。フォルダを
    /// 別の場所に移動してもキーの対応関係が崩れないようにするため。
    entries: HashMap<String, IndexedEntry>,
}

/// [`query_dir_indexed`]で指定できる並び替えキー。索引DB(`entries`
/// テーブル)の列だけで完結する項目のみ(★評価・読書進捗はユーザーごとの
/// 別DB — `fetchtrove-web`の`ratings`/`viewer_settings` — にあるため、
/// このクレートの対象外。呼び出し側がアプリ層で扱う)。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IndexSortKey {
    Title,
    Author,
    PageCount,
    FileName,
    /// 取得元での掲載日時。日付の無い作品は並び順に関わらず末尾に置く。
    PublishedAt,
    /// 検索語との関連度(高い順。並び順の指定は使わない)。全文検索を使えない
    /// (検索語が無い・索引を用意中・CLIから呼んだ)場合はタイトル順。
    Relevance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortOrder {
    Asc,
    Desc,
}

/// [`query_dir_indexed`]の絞り込み・並び替え・ページング条件。
#[derive(Debug, Clone)]
pub struct IndexQuery {
    /// 検索語。空白で区切った語をすべて満たす作品に絞る。語ごとに`title:`・`tag:`・
    /// `author:`・`source:`で探す項目を、`-`で除くことを指定できる。`has:video`・`is:manga`の
    /// ような語で作品の状態でも絞れる(書き方は[`query_syntax`])。
    /// 全文検索の索引([`search`])を使えればそれで探し、まだ用意できていなければ
    /// SQLの部分一致で探す。
    pub title: Option<String>,
    /// タグの部分一致(複数指定時はAND条件)。検索語の`tag:`と同じ扱い。
    pub tags: Vec<String>,
    /// 取得元URLのホスト名の部分一致。
    pub source_host: Option<String>,
    /// 作品種別での絞り込み。`None`なら全種別。
    pub kind: Option<WorkKind>,
    /// `true`なら動画を含む作品フォルダを除く。動画を再生できない外部の
    /// 閲覧アプリ向けのOPDS配信で使う(画像だけの作品フォルダはcbzにまとめて
    /// 渡せるため残す)。動画の入ったcbz(旧バージョンで書き出したもの)も残す。
    pub exclude_video_folders: bool,
    /// ライブラリ直下のフォルダ([`crate::user_folder`])の名前。その中(階層は問わない)の
    /// 作品に絞る。
    pub folder: Option<String>,
    /// 一覧のフォルダ(作者・クリエイターごとのまとまり。[`list_groups_indexed`])の
    /// 1つに絞る。
    pub group: Option<GroupFilter>,
    pub sort: IndexSortKey,
    pub order: SortOrder,
    pub offset: usize,
    /// `None`なら無制限(件数を絞らず絞り込み後の全件を返す)。
    /// ★評価・読書進捗が絡む並び替え・絞り込みをアプリ層で行うために
    /// 呼び出し側が使う(そのユースケースでは最終的なページ抽出は
    /// 呼び出し側がRustのスライスで行う)。
    pub limit: Option<usize>,
}

impl Default for IndexQuery {
    fn default() -> Self {
        IndexQuery {
            title: None,
            tags: Vec::new(),
            source_host: None,
            kind: None,
            exclude_video_folders: false,
            folder: None,
            group: None,
            sort: IndexSortKey::Title,
            order: SortOrder::Asc,
            offset: 0,
            limit: None,
        }
    }
}

/// [`scan_dir_indexed`]の高速パスに、絞り込み・並び替え・ページングを
/// SQLへpushdownしたもの。ファイルの`stat`による鮮度確認(外部でのcbz
/// 追加/削除/上書きの検知)は行わない。数万件規模のフォルダでは`stat`
/// だけでも数秒〜十数秒かかることがあり、一覧画面を開く/フォルダを
/// 切り替えるたびにこのコストを払うのは体感を損なう。呼び出し側
/// (Web UI)は、外部での変更を自動検知する必要はなく、ユーザーが明示的に
/// 「更新」した時だけ最新化されれば十分という前提のもとで、通常の一覧
/// 表示はこちらを使い、[`scan_dir_indexed`]は「更新」操作からだけ呼ぶ。
///
/// 索引がまだ空(フォルダを一度もスキャンしていない)の場合に限り、
/// 何も表示できないままにしないよう[`scan_dir_indexed`]で埋めてから
/// 同じ条件で問い合わせ直す。
///
/// 返り値の`usize`は`offset`/`limit`適用前の、絞り込み後の総件数
/// (ページング用)。
pub fn query_dir_indexed(dir: &Path, query: &IndexQuery) -> anyhow::Result<(usize, Vec<WorkEntry>)> {
    if !dir.is_dir() {
        return Ok((0, Vec::new()));
    }

    let index = indexed(dir)?;
    prepare_flags(dir, &index, query)?;
    let rt = index_runtime();
    let engine = search::engine_for(&index, query);
    if query.group.is_none() && engine.is_none() {
        return rt.block_on(run_index_query(&index.reader, dir, query));
    }
    // フォルダで絞る・全文検索で探す場合は、条件に合う作品名を並び順に求めてから
    // 件数の数え上げとページングを行う。全列はページ分だけ読む。
    let names = matching_names(&index, query, engine.as_deref())?;
    let page: Vec<String> = names
        .iter()
        .skip(query.offset)
        .take(query.limit.unwrap_or(usize::MAX))
        .cloned()
        .collect();
    let rows = rt.block_on(load_rows_by_names(&index.reader, &page))?;
    Ok((
        names.len(),
        rows.into_iter().map(|row| entry_from_row(dir, row)).collect(),
    ))
}

/// `query`の`has:`・`is:`の判定に要る値を索引に揃える(`has:link`なら、まだ読み取って
/// いない外部リンクを[`fill_external_links`]で補う)。
fn prepare_flags(dir: &Path, index: &IndexDb, query: &IndexQuery) -> anyhow::Result<()> {
    let needs_links = query_syntax::flags_of(query)
        .iter()
        .any(|term| term.flag == query_syntax::SearchFlag::HasLink);
    if needs_links {
        fill_external_links(dir, index)?;
    }
    Ok(())
}

/// 索引DBへの接続。索引がまだ空なら先に[`scan_dir_indexed`]で埋める
/// ([`query_dir_indexed`]参照)。
fn indexed(dir: &Path) -> anyhow::Result<Arc<IndexDb>> {
    let index = index_db(dir)?;
    if index_runtime().block_on(Entries::find().count(&index.reader))? == 0 {
        scan_dir_indexed(dir)?;
    }
    Ok(index)
}

/// `query`の条件に合う作品のパスだけを、並び順どおりに全件返す(`offset`/`limit`は
/// 使わない)。★評価・読書進捗のように索引DBに無い値で並び替え・絞り込みする
/// 呼び出し側向け。全件の全列(概要文など)を読むと数万件規模では秒単位かかるため、
/// パスだけで並び替え・ページングを済ませ、表示する分だけ[`entries_indexed`]で読む。
pub fn query_paths_indexed(dir: &Path, query: &IndexQuery) -> anyhow::Result<Vec<PathBuf>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let index = indexed(dir)?;
    prepare_flags(dir, &index, query)?;
    let engine = search::engine_for(&index, query);
    Ok(matching_names(&index, query, engine.as_deref())?
        .iter()
        .map(|name| dir.join(name))
        .collect())
}

/// `query`の条件(`offset`/`limit`は使わない)に合う作品の索引のキーを、並び順どおりに
/// 返す。判定は軽い列だけで済ませ、結果は索引が変わるまで覚えておく(フォルダの中や
/// ★評価順の一覧をスクロールするたびに、全件を読み直さないため)。
///
/// `engine`があれば検索語を全文検索で探す([`search::engine_for`])。
fn matching_names(
    index: &Arc<IndexDb>,
    query: &IndexQuery,
    engine: Option<&search::SearchIndex>,
) -> anyhow::Result<Arc<Vec<String>>> {
    // 全文検索の索引を用意している間はSQLの部分一致の結果になるため、用意できた
    // 後に同じ条件で古い結果を返さないよう、どちらで探したかもキーに含める。
    let key = format!(
        "{} {:?}",
        engine.is_some(),
        IndexQuery {
            offset: 0,
            limit: None,
            ..query.clone()
        }
    );
    index.names.get_or_try_insert(index.version(), key, || {
        if let Some(engine) = engine
            && let Some(hits) = search::search(engine, index, query)?
        {
            return Ok(search::ordered_names(hits, query));
        }
        let select = sorted_entries(query);
        index_runtime().block_on(async {
            match &query.group {
                Some(group) => Ok(load_key_rows(&index.reader, select, group)
                    .await?
                    .into_iter()
                    .map(|row| row.file_name)
                    .collect()),
                None => select
                    .select_only()
                    .column(EntryColumn::FileName)
                    .into_tuple()
                    .all(&index.reader)
                    .await
                    .context("ライブラリ索引の読み込みに失敗しました"),
            }
        })
    })
}

/// `paths`の作品を索引から読み、同じ順に返す(索引に無いものは除く)。
pub fn entries_indexed(dir: &Path, paths: &[PathBuf]) -> anyhow::Result<Vec<WorkEntry>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let db = index_db(dir)?.reader.clone();
    let names: Vec<String> = paths.iter().filter_map(|path| relative_key(dir, path)).collect();
    let rows = index_runtime().block_on(load_rows_by_names(&db, &names))?;
    Ok(rows.into_iter().map(|row| entry_from_row(dir, row)).collect())
}

/// 一覧で作品をフォルダにまとめる方法。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Grouping {
    /// 作者名ごと(同じ名前なら取得元のページが別でも1つにまとめる)。
    Author,
    /// クリエイターのページごと。取得元URLのパスの先頭のうち、このパターン
    /// (`/*/user/*`。プラグインの`creator_page`)に一致する部分をキーにする
    /// ([`creator_key`])。
    CreatorPage(String),
}

impl Grouping {
    /// 作品の属するフォルダのキー。作者名が無い・URLがパターンに一致しない作品は
    /// 空文字(「その他」のフォルダ)。
    pub fn key(&self, source_url: Option<&str>, author: Option<&str>) -> String {
        match self {
            Self::Author => author.filter(|a| !a.trim().is_empty()).unwrap_or_default().to_string(),
            Self::CreatorPage(pattern) => source_url.and_then(|url| creator_key(pattern, url)).unwrap_or_default(),
        }
    }
}

/// 一覧のフォルダの1つに絞る条件([`IndexQuery::group`])。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupFilter {
    pub grouping: Grouping,
    /// [`Grouping::key`]の値。
    pub key: String,
}

/// 取得元URL`source_url`のパスの先頭のうち、`pattern`(`/`区切りの各階層に固定の
/// 文字か`*`(任意の1階層)を書いたもの)に一致する部分(`/alpha/user/123`)。
/// 一致しなければ`None`。
pub fn creator_key(pattern: &str, source_url: &str) -> Option<String> {
    let after_scheme = source_url.split_once("://").map_or(source_url, |(_, rest)| rest);
    let path = after_scheme.split(['?', '#']).next()?;
    let mut segments = path.split('/').skip(1).filter(|s| !s.is_empty());
    let mut key = String::new();
    for expected in pattern.split('/').filter(|s| !s.is_empty()) {
        let segment = segments.next()?;
        if expected != "*" && expected != segment {
            return None;
        }
        key.push('/');
        key.push_str(segment);
    }
    (!key.is_empty()).then_some(key)
}

/// 取得元URL`source_url`の作品を投稿したクリエイターのページのURL
/// (`https://creators.example/alpha/user/123`)。[`creator_key`]の部分だけを残し、
/// クエリ・フラグメントは落とす。http(s)でない・パターンに一致しなければ`None`。
pub fn creator_page_url(pattern: &str, source_url: &str) -> Option<String> {
    let mut url = url::Url::parse(source_url).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let key = creator_key(pattern, url.as_str())?;
    url.set_path(&key);
    url.set_query(None);
    url.set_fragment(None);
    Some(url.into())
}

/// クリエイターのアイコン画像のURL。`key`([`creator_key`]の値)が`pattern`に
/// ちょうど一致するときだけ、`template`の`{n}`(n番目の`*`に当たる階層)を置き換えて
/// 作る。`/`始まりの`template`は`https://{host}`からのパスとみなす。
///
/// `host`と`key`は画面から渡ってくる値なので、組み立てたURLが`template`の意図から
/// 外れないよう、置き換える階層は英数字と`-`・`_`・`.`だけ(`.`・`..`は除く)に限る。
pub fn creator_icon_url(pattern: &str, template: &str, host: &str, key: &str) -> Option<String> {
    let valid_host = !host.is_empty() && host.chars().all(|c| c.is_ascii_alphanumeric() || c == '.' || c == '-');
    if !valid_host || creator_key(pattern, &format!("https://{host}{key}")).as_deref() != Some(key) {
        return None;
    }
    let captures: Vec<&str> = pattern
        .split('/')
        .filter(|s| !s.is_empty())
        .zip(key.split('/').filter(|s| !s.is_empty()))
        .filter(|(expected, _)| *expected == "*")
        .map(|(_, segment)| segment)
        .collect();
    let safe = |s: &str| {
        s != "."
            && s != ".."
            && s.chars()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'))
    };
    if !captures.iter().all(|s| safe(s)) {
        return None;
    }
    let mut url = template.to_string();
    for (i, capture) in captures.iter().enumerate() {
        url = url.replace(&format!("{{{}}}", i + 1), capture);
    }
    if url.contains('{') {
        return None;
    }
    if url.starts_with('/') {
        Some(format!("https://{host}{url}"))
    } else if url.starts_with("https://") || url.starts_with("http://") {
        Some(url)
    } else {
        None
    }
}

/// 一覧のフォルダ1つ分([`list_groups_indexed`]の返り値)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkGroup {
    /// [`Grouping::key`]の値(空文字は「その他」)。
    pub key: String,
    /// 作者名。クリエイターのページごとのフォルダでは、最も新しい作品の作者名
    /// (改名していれば新しい名前)。分からなければ`None`。
    pub author: Option<String>,
    pub count: usize,
    /// 最も新しい作品(掲載日時、無ければ追加日時で比べる。サムネイルに使う)。
    pub latest: PathBuf,
    /// `latest`のページ数(0ならサムネイルが無い)。
    pub latest_page_count: usize,
    /// `latest`の[`WorkEntry::added_at`]。
    pub latest_added_at: i64,
    /// 最も新しい作品の掲載日時(無ければ追加日時)のUNIX時刻。
    pub latest_at: i64,
    /// 最も新しい作品の取得元URL(作者名でまとめたフォルダのアイコンを、その作品の
    /// クリエイターのものにするため)。
    pub latest_source_url: Option<String>,
}

/// `query`の条件(`group`・並び替え・ページングは使わない)に合う作品を、
/// `grouping`でフォルダにまとめる。キーの順に並べる。
pub fn list_groups_indexed(dir: &Path, query: &IndexQuery, grouping: &Grouping) -> anyhow::Result<Vec<WorkGroup>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let index = indexed(dir)?;
    prepare_flags(dir, &index, query)?;
    let engine = search::engine_for(&index, query);
    let key = format!("{grouping:?} {} {query:?}", engine.is_some());
    let groups = index.groups.get_or_try_insert(index.version(), key, || {
        if let Some(engine) = engine.as_deref()
            && let Some(hits) = search::search(engine, &index, query)?
        {
            let rows = hits.into_iter().map(|hit| GroupRow {
                file_name: hit.file_name,
                author: hit.author,
                source_url: hit.source_url,
                page_count: hit.page_count,
                added_at: hit.added_at,
                published_ts: hit.published_ts,
            });
            return Ok(aggregate_groups(dir, rows, grouping));
        }
        group_rows(dir, &index.reader, query, grouping)
    })?;
    Ok((*groups).clone())
}

fn group_rows(
    dir: &Path,
    db: &DatabaseConnection,
    query: &IndexQuery,
    grouping: &Grouping,
) -> anyhow::Result<Vec<WorkGroup>> {
    // 概要文などの大きな列は使わないので、まとめるのに要る列だけ読む。
    let rows = index_runtime()
        .block_on(
            filtered_entries(query)
                .select_only()
                .columns([
                    EntryColumn::FileName,
                    EntryColumn::Author,
                    EntryColumn::SourceUrl,
                    EntryColumn::PageCount,
                    EntryColumn::AddedAt,
                    EntryColumn::PublishedTs,
                ])
                .into_model::<GroupRow>()
                .all(db),
        )
        .context("ライブラリ索引の読み込みに失敗しました")?;
    Ok(aggregate_groups(dir, rows, grouping))
}

/// 作品をフォルダにまとめる([`list_groups_indexed`])。
fn aggregate_groups(dir: &Path, rows: impl IntoIterator<Item = GroupRow>, grouping: &Grouping) -> Vec<WorkGroup> {
    let mut groups: std::collections::BTreeMap<String, WorkGroup> = std::collections::BTreeMap::new();
    for row in rows {
        let key = grouping.key(row.source_url.as_deref(), row.author.as_deref());
        let at = row.published_ts.unwrap_or(row.added_at);
        let author = row.author.filter(|a| !a.trim().is_empty());
        let group = groups.entry(key.clone()).or_insert_with(|| WorkGroup {
            key,
            author: None,
            count: 0,
            latest: PathBuf::new(),
            latest_page_count: 0,
            latest_added_at: 0,
            latest_at: i64::MIN,
            latest_source_url: None,
        });
        group.count += 1;
        if at > group.latest_at {
            group.latest_at = at;
            group.latest = dir.join(&row.file_name);
            group.latest_page_count = row.page_count.max(0) as usize;
            group.latest_added_at = row.added_at;
            group.latest_source_url = row.source_url;
            if author.is_some() {
                group.author = author;
            }
        } else if group.author.is_none() {
            group.author = author;
        }
    }
    groups.into_values().collect()
}

/// 検索語の1語をSQLの条件にする(全文検索の索引を用意できるまでの代わり)。
/// 部分一致はSQLiteの`LIKE`(ASCIIだけ大文字小文字を区別しない)で、全文検索と違い
/// 全角・半角や記号の違いは同一視しない。
fn term_condition(term: &query_syntax::SearchTerm) -> sea_orm::Condition {
    use query_syntax::SearchField;
    use sea_orm::sea_query::Expr;
    let escape = |s: &str| s.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    let like = |sql_column: &str, pattern: String| {
        Expr::cust_with_values(format!("{sql_column} LIKE ? ESCAPE '\\'"), [pattern])
    };
    let text = term.text.as_str();
    let value = |sql_column: &str| {
        let pattern = if term.exact {
            escape(text)
        } else {
            format!("%{}%", escape(text))
        };
        like(sql_column, pattern)
    };
    // タグは索引DBではJSON配列の文字列なので、全体の一致は`"タグ"`を含むかで見る。
    let tags = || {
        if term.exact {
            let quoted = serde_json::to_string(text).unwrap_or_default();
            like("\"tags\"", format!("%{}%", escape(&quoted)))
        } else {
            value("\"tags\"")
        }
    };
    let title = || value("\"title\"");
    let author = || value("COALESCE(\"author\", '')");
    // 取得元全体の一致は、URLのホスト名(`www.`・ポート番号を除く)との一致。
    let source = || {
        const URL: &str = "COALESCE(\"source_url\", '')";
        if !term.exact {
            return sea_orm::Condition::all().add(value(URL));
        }
        let host = escape(source_host_of_query(text));
        let mut any = sea_orm::Condition::any();
        for scheme_end in ["://", "://www."] {
            for rest in ["", "/%", "?%", "#%", ":%"] {
                any = any.add(like(URL, format!("%{scheme_end}{host}{rest}")));
            }
        }
        any
    };
    let condition = match term.field {
        SearchField::Any => sea_orm::Condition::any().add(title()).add(tags()).add(author()),
        SearchField::Title => sea_orm::Condition::all().add(title()),
        SearchField::Tag => sea_orm::Condition::all().add(tags()),
        SearchField::Author => sea_orm::Condition::all().add(author()),
        SearchField::Source => source(),
    };
    if term.negated { condition.not() } else { condition }
}

/// `source:=`の値を、取得元URLのホスト名と比べる形にする(`www.`を除く)。
fn source_host_of_query(text: &str) -> &str {
    text.strip_prefix("www.").unwrap_or(text)
}

/// 取得元URL`url`のホスト名が`text`(`source:=`の値)と一致するか(ASCIIの大文字小文字は
/// 区別しない)。SQLで探す場合の同じ判定は[`term_condition`]。
fn source_host_matches(url: &str, text: &str) -> bool {
    extract_host(url).is_some_and(|host| {
        let host = host.split(':').next().unwrap_or(host);
        host.eq_ignore_ascii_case(source_host_of_query(text))
    })
}

/// `has:`・`is:`の1語をSQLの条件にする。全文検索で探す場合の同じ判定は
/// [`search::filter_hits`]。
fn flag_condition(term: &query_syntax::FlagTerm) -> sea_orm::Condition {
    use query_syntax::SearchFlag;
    use sea_orm::sea_query::Expr;
    let condition = match term.flag {
        SearchFlag::HasVideo => sea_orm::Condition::all().add(EntryColumn::HasVideo.eq(true)),
        SearchFlag::HasDescription => sea_orm::Condition::all().add(Expr::cust(HAS_DESCRIPTION_SQL)),
        SearchFlag::HasLink => sea_orm::Condition::all().add(Expr::cust(HAS_LINK_SQL)),
        SearchFlag::Kind(kind) => sea_orm::Condition::all().add(EntryColumn::Kind.eq(kind.as_format())),
    };
    if term.negated { condition.not() } else { condition }
}

/// 概要文がある行の条件(`NULL`にはならない)。
const HAS_DESCRIPTION_SQL: &str = "(\"description\" IS NOT NULL AND TRIM(\"description\") <> '')";
/// 外部リンクがある行の条件(`NULL`にはならない)。リンクを読み取っていない行(`NULL`)は
/// 無いものとして扱うため、使う前に[`fill_external_links`]で補っておく。
const HAS_LINK_SQL: &str = "(\"external_links\" IS NOT NULL AND \"external_links\" NOT IN ('', '[]'))";

/// [`IndexQuery::folder`]の中の作品の、索引のキー([`relative_key`])の始まり。
fn folder_prefix(query: &IndexQuery) -> Option<String> {
    let folder = query.folder.as_deref()?;
    Some(format!("{folder}{}", std::path::MAIN_SEPARATOR))
}

/// `query`の絞り込み(検索語・取得元・種別・動画の除外)だけを適用した問い合わせ。
/// `group`は呼び出し側が扱う(キーがSQLでは求められないため)。
fn filtered_entries(query: &IndexQuery) -> sea_orm::Select<Entries> {
    let mut select = Entries::find();
    for term in query_syntax::terms_of(query) {
        select = select.filter(term_condition(&term));
    }
    for flag in query_syntax::flags_of(query) {
        select = select.filter(flag_condition(&flag));
    }
    if let Some(host) = query.source_host.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        select = select.filter(EntryColumn::SourceUrl.contains(host));
    }
    if let Some(kind) = query.kind {
        select = select.filter(EntryColumn::Kind.eq(kind.as_format()));
    }
    if query.exclude_video_folders {
        // 作品フォルダの名前は`.cbz`で終わらない([`crate::cbz::output_name`])。
        select = select.filter(
            sea_orm::Condition::any()
                .add(EntryColumn::FileName.like("%.cbz"))
                .add(EntryColumn::HasVideo.eq(false)),
        );
    }
    if let Some(prefix) = folder_prefix(query) {
        // `LIKE`は、名前の`%`・`_`をワイルドカードとみなし、大文字小文字も区別しない。
        let length = prefix.chars().count() as i64;
        select = select.filter(sea_orm::sea_query::Expr::cust_with_values(
            "substr(\"file_name\", 1, ?) = ?",
            [sea_orm::Value::from(length), sea_orm::Value::from(prefix)],
        ));
    }
    if let Some(group) = &query.group {
        // キーはSQLでは求められないため、ここでは候補を絞るだけにし、正確な判定は
        // 読み込んでから行う([`run_index_query`])。
        select = match (&group.grouping, group.key.as_str()) {
            (Grouping::Author, "") => select.filter(
                sea_orm::Condition::any()
                    .add(EntryColumn::Author.is_null())
                    .add(EntryColumn::Author.eq("")),
            ),
            (Grouping::Author, author) => select.filter(EntryColumn::Author.eq(author)),
            (Grouping::CreatorPage(_), "") => select,
            (Grouping::CreatorPage(_), key) => select.filter(EntryColumn::SourceUrl.contains(format!("{key}/"))),
        };
    }
    select
}

/// [`filtered_entries`]に`query`の並び替えを足した問い合わせ。
fn sorted_entries(query: &IndexQuery) -> sea_orm::Select<Entries> {
    let select = filtered_entries(query);
    let column = match query.sort {
        IndexSortKey::Title => EntryColumn::Title,
        IndexSortKey::Author => EntryColumn::Author,
        IndexSortKey::PageCount => EntryColumn::PageCount,
        IndexSortKey::FileName => EntryColumn::FileName,
        IndexSortKey::PublishedAt => EntryColumn::PublishedTs,
        // 全文検索を使えない場合の関連度順はタイトル順にする。
        IndexSortKey::Relevance => EntryColumn::Title,
    };
    let order = match query.order {
        SortOrder::Asc => sea_orm::Order::Asc,
        SortOrder::Desc => sea_orm::Order::Desc,
    };
    if query.sort == IndexSortKey::PublishedAt {
        // 日付の無い作品(大半の既存作品)が昇順で先頭を埋めないよう、常に末尾へ。
        // 同じ日時の作品同士はタイトル順にする。
        select
            .order_by_with_nulls(column, order, sea_orm::sea_query::NullOrdering::Last)
            .order_by(EntryColumn::Title, sea_orm::Order::Asc)
    } else {
        select.order_by(column, order)
    }
}

/// 絞り込み・並び替えの判定に要る列だけを読んだ行。概要文などの大きな列まで
/// 全件読むと、数万件規模では読み込みだけで秒単位かかるため、全件を読む必要が
/// ある処理はこれで済ませ、全列は表示する分だけ[`load_rows_by_names`]で読む。
#[derive(Debug, FromQueryResult)]
struct KeyRow {
    file_name: String,
    author: Option<String>,
    source_url: Option<String>,
}

/// [`list_groups_indexed`]がフォルダにまとめるのに要る列だけを読んだ行。
#[derive(Debug, FromQueryResult)]
struct GroupRow {
    file_name: String,
    author: Option<String>,
    source_url: Option<String>,
    page_count: i64,
    added_at: i64,
    published_ts: Option<i64>,
}

/// `select`の結果を[`KeyRow`]として全件読み、`group`のフォルダの作品だけに絞る。
async fn load_key_rows(
    db: &DatabaseConnection,
    select: sea_orm::Select<Entries>,
    group: &GroupFilter,
) -> anyhow::Result<Vec<KeyRow>> {
    let mut rows = select
        .select_only()
        .columns([EntryColumn::FileName, EntryColumn::Author, EntryColumn::SourceUrl])
        .into_model::<KeyRow>()
        .all(db)
        .await
        .context("ライブラリ索引の読み込みに失敗しました")?;
    rows.retain(|row| group.grouping.key(row.source_url.as_deref(), row.author.as_deref()) == group.key);
    Ok(rows)
}

/// `names`(索引のキー)の行を全列読み、`names`と同じ順に返す。
async fn load_rows_by_names(db: &DatabaseConnection, names: &[String]) -> anyhow::Result<Vec<entity::Model>> {
    let mut by_name = HashMap::with_capacity(names.len());
    for chunk in names.chunks(SQLITE_MAX_BIND_VARIABLES) {
        let rows = Entries::find()
            .filter(EntryColumn::FileName.is_in(chunk.to_vec()))
            .all(db)
            .await
            .context("ライブラリ索引の読み込みに失敗しました")?;
        by_name.extend(rows.into_iter().map(|row| (row.file_name.clone(), row)));
    }
    Ok(names.iter().filter_map(|name| by_name.remove(name)).collect())
}

fn entry_from_row(dir: &Path, row: entity::Model) -> WorkEntry {
    let tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
    WorkEntry {
        path: dir.join(&row.file_name),
        title: row.title,
        author: row.author,
        tags,
        page_count: row.page_count.max(0) as usize,
        added_at: row.added_at,
        source_url: row.source_url,
        kind: WorkKind::from_format(&row.kind).unwrap_or_default(),
        description: row.description,
        external_links: row.external_links.as_deref().and_then(|s| serde_json::from_str(s).ok()),
        published_at: row.published_at,
        has_video: row.has_video,
        series: row.series,
        series_number: row.series_number,
        thumbnail: None,
    }
}

/// フォルダで絞らない([`IndexQuery::group`]が無い)問い合わせ。絞り込み・並び替え・
/// ページングをすべてSQLで行う。
async fn run_index_query(
    db: &DatabaseConnection,
    dir: &Path,
    query: &IndexQuery,
) -> anyhow::Result<(usize, Vec<WorkEntry>)> {
    let select = sorted_entries(query);
    let total = select
        .clone()
        .count(db)
        .await
        .context("ライブラリ索引の件数取得に失敗しました")? as usize;
    // SQLiteは`LIMIT`を伴わない`OFFSET`単独を許可しないため、`limit`未指定
    // (絞り込み後の全件を返したい呼び出し側向け)でも`offset`が0より大きい
    // 場合は上限をsentinel値にして`LIMIT`句自体は必ず付与する。
    let select = if query.offset > 0 || query.limit.is_some() {
        select
            .offset(query.offset as u64)
            .limit(query.limit.map(|l| l as u64).unwrap_or(u64::MAX))
    } else {
        select
    };
    let rows = select.all(db).await.context("ライブラリ索引の読み込みに失敗しました")?;
    let entries = rows.into_iter().map(|row| entry_from_row(dir, row)).collect();
    Ok((total, entries))
}

/// タグ・作者1件分の名前と、それを持つ作品の数。[`LibraryFacets`]の要素。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameCount {
    pub name: String,
    pub count: u64,
}

/// 検索欄の補完・サイドバーの候補一覧。[`list_facets`]の返り値。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LibraryFacets {
    /// 全タグと、そのタグを持つ作品の数(作品の多い順、同数なら名前順)。
    pub tags: Vec<NameCount>,
    /// 全作者と、その作者の作品の数(並びは`tags`と同じ)。
    pub authors: Vec<NameCount>,
    /// 取得元グループのホスト名(名前順)。表示名はプラグインの宣言による
    /// ([`crate::plugin_manager::PluginManager::site_label`])。
    pub source_hosts: Vec<String>,
}

/// `dir`配下の索引にある全タグ・全作者(それぞれ作品数付き)と、取得元グループを
/// 返す。一覧の絞り込みUIの候補表示用(検索欄のオートコンプリート・サイドバーの
/// 取得元グループ)。ページングで一覧本体を全件保持しなくなった分、候補一覧は
/// こちらから別途取得する。
///
/// 全行のタグを読むため数万件規模では秒単位かかる一方、結果は索引が変わらない
/// 限り同じなので、索引DBごとに覚えておき、索引が変わった時だけ作り直す
/// ([`IndexDb::version`])。
pub fn list_facets(dir: &Path) -> anyhow::Result<LibraryFacets> {
    if !dir.is_dir() {
        return Ok(LibraryFacets::default());
    }
    let index = index_db(dir)?;
    let facets = index
        .facets
        .get_or_try_insert(index.version(), String::new(), || load_facets(&index.reader))?;
    Ok((*facets).clone())
}

#[derive(Debug, FromQueryResult)]
struct FacetRow {
    tags: String,
    author: Option<String>,
    source_url: Option<String>,
}

/// 名前ごとの数を、数の多い順(同数なら名前順)に並べる。
fn sorted_counts(counts: HashMap<String, u64>) -> Vec<NameCount> {
    let mut list: Vec<NameCount> = counts
        .into_iter()
        .map(|(name, count)| NameCount { name, count })
        .collect();
    list.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.name.cmp(&b.name)));
    list
}

fn load_facets(db: &DatabaseConnection) -> anyhow::Result<LibraryFacets> {
    let rows = index_runtime().block_on(
        Entries::find()
            .select_only()
            .columns([EntryColumn::Tags, EntryColumn::Author, EntryColumn::SourceUrl])
            .into_model::<FacetRow>()
            .all(db),
    )?;

    let mut tags: HashMap<String, u64> = HashMap::new();
    let mut authors: HashMap<String, u64> = HashMap::new();
    let mut hosts = std::collections::HashSet::new();
    for row in rows {
        let mut parsed: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
        // 同じ作品に同じタグが重複していても1作品として数える。
        parsed.sort_unstable();
        parsed.dedup();
        for tag in parsed {
            *tags.entry(tag).or_default() += 1;
        }
        if let Some(author) = row.author.as_deref().map(str::trim).filter(|a| !a.is_empty()) {
            *authors.entry(author.to_string()).or_default() += 1;
        }
        if let Some(url) = row.source_url.as_deref()
            && let Some(host) = extract_host(url)
        {
            hosts.insert(host.to_string());
        }
    }

    let mut source_hosts: Vec<String> = hosts.into_iter().collect();
    source_hosts.sort_unstable();
    Ok(LibraryFacets {
        tags: sorted_counts(tags),
        authors: sorted_counts(authors),
        source_hosts,
    })
}

/// `dir`内の各cbzに埋め込まれた収集元URL(`ComicInfo.xml`の`Web`タグ、
/// [`crate::cbz`]参照)から、URL→ファイルパスの対応表を作る。
/// [`crate::download::BatchDownloader`]が「既にダウンロード済みか」を
/// 判定する際に使う([`crate::download`]の`known`参照)。
///
/// ダウンロード履歴を別ファイル(`.comic-scraper-downloaded.sqlite3`)の
/// URL→絶対パスの記録だけに頼ると、その絶対パスは記録した時点の実行
/// 環境(カレントディレクトリ)に依存するため、同じ`output_dir`を別の
/// 環境(例: 開発時の`cargo run`とDocker Composeコンテナ)から見た場合に
/// 絶対パスの前置きが食い違い、実際にはファイルがあるのに
/// 「未ダウンロード」と誤判定されうる。ここでは代わりにファイル自身に
/// 埋め込まれたURLを見るため、そのような環境依存が起きない。手動で
/// コピー/移動してきたcbz(ダウンロード履歴には記録が無い)も、埋め込み
/// URLさえ一致すれば正しく「既にダウンロード済み」として拾える。
///
/// [`scan_dir_indexed`]と同じ索引DB([`INDEX_DB_FILE_NAME`])を経由する
/// ため、こちらも新規/更新分のcbzだけを読み直す(未変更分はキャッシュ
/// 済みの`source_url`をそのまま使う)。索引がまだ無い/大半のファイルが
/// 未キャッシュの初回呼び出し(=初回の「一覧更新」相当)は全件読み直しに
/// なるため、cbzが多いライブラリでは相応に時間がかかる。
pub fn source_url_index(dir: &Path) -> anyhow::Result<HashMap<String, PathBuf>> {
    let entries = scan_dir_indexed(dir)?;
    Ok(entries
        .into_iter()
        .filter_map(|e| Some((e.source_url?, e.path)))
        .collect())
}

/// 取得元URLが`urls`のどれかの作品のパス(URL→パス)。`dir`の索引を引くだけで、索引が
/// 無ければ空を返す。
pub(crate) fn indexed_works_of(dir: &Path, urls: &[String]) -> anyhow::Result<HashMap<String, PathBuf>> {
    if urls.is_empty() || !dir.join(INDEX_DB_FILE_NAME).is_file() {
        return Ok(HashMap::new());
    }
    let index = index_db(dir)?;
    let rows: Vec<(String, String)> = index_runtime().block_on(
        Entries::find()
            .select_only()
            .columns([EntryColumn::SourceUrl, EntryColumn::FileName])
            .filter(EntryColumn::SourceUrl.is_in(urls))
            .into_tuple()
            .all(&index.reader),
    )?;
    Ok(rows.into_iter().map(|(url, name)| (url, dir.join(name))).collect())
}

/// [`scan_dir_meta`] の索引付き版。`dir` 直下のSQLiteファイル
/// ([`INDEX_DB_FILE_NAME`])に、ファイル名をキーとして1件1行で索引を持つ。
/// 前回スキャン時と `mtime`/サイズが変わっていないファイルは再度zipを
/// 開かずにキャッシュ済みのメタデータをそのまま使う。新規/更新された
/// ファイルだけを実際に読み直すため、2回目以降のスキャンが大幅に速くなる。
/// 削除されたファイルは索引からも取り除く。
///
/// 索引が無い/大半のファイルが未キャッシュの初回スキャンでは、読み直しが
/// 必要なファイルの一覧を先に(スタットだけの軽い処理で)確定させてから、
/// [`scan_dir_meta`] と同様に複数スレッドで並行に読む。
///
/// 以前は索引全体を1つのJSONファイルに保持しており、1件でも変化があると
/// 全件をシリアライズして書き直していた(数万件規模では毎回数十MBの
/// 読み書きになる)。SQLiteへ移すことで、変更があった行だけをUPSERT/DELETE
/// する。呼び出し側(CLIには存在せずWebサーバーのみ)は同期処理のままで
/// 良いよう、SQLアクセス(sqlx)は関数内で完結する小さなTokioランタイム上で
/// 行う([`crate::download::BatchDownloader`]と同じ設計)。
pub fn scan_dir_indexed(dir: &Path) -> anyhow::Result<Vec<WorkEntry>> {
    scan_dir_indexed_with_progress(dir, |_| {})
}

/// [`scan_dir_indexed_with_progress`]が工程ごとに報告する進捗。
/// 以前は「全ファイルのstat」の間に何も報告せず、バーが`0 / 総数`のまま
/// 長く止まって見えたため、時間のかかる工程を個別に報告する。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScanProgress {
    /// 索引DBを読み込み中(件数不明)。
    LoadingIndex,
    /// `dir`配下をサブディレクトリまで再帰的に走査し、作品一覧を取得中
    /// (件数不明)。
    Listing,
    /// 各ファイルのmtime/サイズを取得して索引と照合できる状態にしている。
    /// `total`は`dir`配下の作品総数。
    Checking { current: u64, total: u64 },
    /// 新規/更新分のcbzを開いて読み直している。`total`はその対象件数
    /// (索引にヒットして読み直さないファイルは含まない)。
    Reading { current: u64, total: u64 },
}

/// [`scan_dir_indexed`]に進捗コールバックを追加した版。工程ごとの
/// [`ScanProgress`]を渡す。実際に時間がかかるのは索引の読み込み・ファイル
/// 一覧の取得・全ファイルのstat・(あれば)新規/更新分の読み直しなので、
/// 索引との照合(メモリ上のみで一瞬)以外はすべて報告する。
///
/// stat・読み直しは複数ワーカースレッドから同時に呼ばれるため
/// `on_progress`は`Sync`を要求する。
pub fn scan_dir_indexed_with_progress(
    dir: &Path,
    on_progress: impl Fn(ScanProgress) + Sync,
) -> anyhow::Result<Vec<WorkEntry>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }

    let rt = index_runtime();
    on_progress(ScanProgress::LoadingIndex);
    let index = index_db(dir)?;
    let db = index.writer.clone();
    let mut index_entries: HashMap<String, IndexedEntry> = rt.block_on(load_all_entries(&db))?;

    // 1. まずディレクトリ一覧だけ取る(stat無し、これは元々シーケンシャルにしか
    //    できない)。
    on_progress(ScanProgress::Listing);
    let work_paths = list_work_paths(dir)?;
    let total = work_paths.len() as u64;
    on_progress(ScanProgress::Checking { current: 0, total });

    // 2. stat (mtime/サイズ取得)は件数が多いと無視できないI/O待ちになる
    //    ため、複数スレッドで並行に行う。
    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let mut stat_chunks: Vec<Vec<PathBuf>> = vec![Vec::new(); worker_count];
    for (i, path) in work_paths.into_iter().enumerate() {
        stat_chunks[i % worker_count].push(path);
    }
    let stat_counter = AtomicU64::new(0);
    let stat_counter = &stat_counter;
    let on_progress = &on_progress;
    let stats: Vec<(String, PathBuf, u64, u64)> = std::thread::scope(|scope| {
        stat_chunks
            .into_iter()
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .into_iter()
                        .filter_map(|path| {
                            let result = (|| {
                                let file_name = relative_key(dir, &path)?;
                                let (mtime_secs, size) = work_stat(&path)?;
                                Some((file_name, path, mtime_secs, size))
                            })();
                            let done = stat_counter.fetch_add(1, Ordering::Relaxed) + 1;
                            on_progress(ScanProgress::Checking { current: done, total });
                            result
                        })
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    });

    // 3. 索引と照合し、変わっていないファイルはキャッシュ済みメタデータを
    //    そのまま使い、新規/更新分だけを読み直し対象にする。
    let mut seen = std::collections::HashSet::new();
    let mut results = Vec::new();
    let mut to_scan: Vec<(String, PathBuf, u64, u64)> = Vec::new();
    for (file_name, path, mtime_secs, size) in stats {
        seen.insert(file_name.clone());
        let up_to_date = index_entries
            .get(&file_name)
            .is_some_and(|cached| cached.mtime_secs == mtime_secs && cached.size == size);
        if up_to_date {
            // `entry.path`はキャッシュ作成時点の絶対パス。索引ファイル自体を
            // 別OS/別マウント点(例: Windows側でスキャンした索引をLinuxの
            // devcontainerで読む場合)からコピー/バインドマウントすると、
            // mtime/サイズが一致していても記録済みパスは今のディレクトリと
            // 食い違う。ここで今回の実スキャンで得たパス(`dir`直下の実ファイル)
            // に必ず上書きすることで、`library_roots.resolve()`が許可ルートと
            // 一致しない古いパスを返すのを防ぐ。
            let mut entry = index_entries[&file_name].entry.clone();
            entry.path = path;
            results.push(entry);
        } else {
            to_scan.push((file_name, path, mtime_secs, size));
        }
    }

    let removed_names: Vec<String> = index_entries
        .keys()
        .filter(|name| !seen.contains(*name))
        .cloned()
        .collect();
    index_entries.retain(|name, _| seen.contains(name));
    if !removed_names.is_empty() {
        rt.block_on(delete_entries(&db, &removed_names))?;
        index.mark_changed();
    }

    // 索引から消えたファイルに対応するサムネイルキャッシュも削除する。
    // ここで消さないと、ライブラリを整理する(cbzをリネーム/移動/削除する)
    // たびに `.comic-scraper-thumbnails/` に孤立ファイルが溜まり続ける。
    // キャッシュの実際の置き場所([`thumbnail_cache_path`])はドメイン
    // サブフォルダ内(cbzと同じ親ディレクトリ)なので、同じ関数で場所を
    // 揃えて計算する。
    for name in &removed_names {
        if let Some(cache_path) = thumbnail_cache_path(&dir.join(name))
            && let Err(e) = std::fs::remove_file(&cache_path)
            && e.kind() != std::io::ErrorKind::NotFound
        {
            eprintln!("警告: 孤立サムネイルキャッシュの削除に失敗しました: {e}");
        }
    }

    // 4. 新規/更新分を並行して読み直す。この際サムネイルも縮小してキャッシュ
    //    しておく(cbzをどのみち開くタイミングでまとめて済ませる)ので、
    //    後段の `/api/library/thumbnail` はcbzを再度開かずに済む。
    if !to_scan.is_empty() {
        let scan_total = to_scan.len() as u64;
        on_progress(ScanProgress::Reading {
            current: 0,
            total: scan_total,
        });
        let mut chunks: Vec<Vec<(String, PathBuf, u64, u64)>> = vec![Vec::new(); worker_count];
        for (i, item) in to_scan.into_iter().enumerate() {
            chunks[i % worker_count].push(item);
        }

        let scanned_counter = AtomicU64::new(0);
        let scanned_counter = &scanned_counter;
        let scanned: Vec<(String, u64, u64, WorkEntry)> = std::thread::scope(|scope| {
            chunks
                .into_iter()
                .map(|chunk| {
                    scope.spawn(move || {
                        chunk
                            .into_iter()
                            .filter_map(|(name, path, mtime_secs, size)| {
                                let result = read_entry_meta_and_cache_thumbnail(&path)
                                    .ok()
                                    .map(|manga| (name, mtime_secs, size, manga));
                                let done = scanned_counter.fetch_add(1, Ordering::Relaxed) + 1;
                                on_progress(ScanProgress::Reading {
                                    current: done,
                                    total: scan_total,
                                });
                                result
                            })
                            .collect::<Vec<_>>()
                    })
                })
                .collect::<Vec<_>>()
                .into_iter()
                .flat_map(|h| h.join().unwrap_or_default())
                .collect()
        });

        if !scanned.is_empty() {
            rt.block_on(upsert_entries(&db, &scanned))?;
            index.mark_changed();
        }
        let vanished = remove_vanished(&index, dir, scanned.iter().map(|(name, ..)| name))?;
        for (name, _, _, manga) in scanned {
            if !vanished.contains(&name) {
                results.push(manga);
            }
        }
    }

    results.sort_by(|a, b| a.title.cmp(&b.title));
    Ok(results)
}

/// 索引に書いたばかりの作品`names`のうち、読んでから書くまでの間にゴミ箱へ移されるなどして
/// 無くなったものを、索引から消して返す。放っておくと、移したときに索引から消した作品
/// ([`unindex_work`])が一覧に戻ってしまう。
///
/// 書いた後に確かめるので、確かめた後に移された作品は、移した側が索引から消す。
fn remove_vanished<'a>(
    index: &IndexDb,
    dir: &Path,
    names: impl Iterator<Item = &'a String>,
) -> anyhow::Result<HashSet<String>> {
    let is_gone = |name: &String| work_stat(&dir.join(name)).is_none();
    let mut gone: Vec<String> = names.filter(|name| is_gone(name)).cloned().collect();
    if gone.is_empty() {
        return Ok(HashSet::new());
    }
    // 消す直前に復元された作品を消さないよう、復元が割り込まない状態で確かめ直す
    // (復元した側は、その後で索引に足す)。
    let _lock = crate::page_edit::lock_works();
    gone.retain(is_gone);
    index_runtime().block_on(delete_entries(&index.writer, &gone))?;
    index.mark_changed();
    for name in &gone {
        remove_thumbnail_cache(&dir.join(name));
    }
    Ok(gone.into_iter().collect())
}

/// 書き出したばかりの作品`path`1件を、それを含むライブラリの索引DBへ
/// 追加(既にあれば更新)する。スクレイピング直後に呼ぶことで、ユーザーが
/// 「更新」(=[`scan_dir_indexed`]による全件のstat)をしなくても一覧に
/// 現れるようにする。
///
/// 一覧は`path`の祖先のどのフォルダを`dir`として開いても良いため、祖先を
/// 辿って見つかった索引DBすべてに追記する。索引DBがまだ無いフォルダには
/// 作らない。ここで1件だけの索引を作ってしまうと、[`query_dir_indexed`]が
/// 「索引が空ではない=スキャン済み」とみなして初回の全件スキャンを
/// 飛ばし、その1件しか表示されなくなるため(索引が無ければ、初めて
/// 開いた時の全件スキャンで今回の作品も拾われる)。
///
/// 返り値は追記した索引DBの数。
pub fn index_work(path: &Path) -> anyhow::Result<usize> {
    index_work_inner(path)
}

/// 書き出したばかりの作品を索引へ追記する([`index_work`]と同じ)。そのパスに
/// 以前あった作品(消された・移された作品と同じ名前で保存した場合)のサムネイル
/// キャッシュが残っていれば、今回の作品の先頭ページで作り直す
/// ([`index_work`]は、キャッシュがあればそのまま使うため)。
pub fn index_written_work(path: &Path) -> anyhow::Result<usize> {
    remove_thumbnail_cache(path);
    index_work_inner(path)
}

fn remove_thumbnail_cache(path: &Path) {
    if let Some(cache) = thumbnail_cache_path(path)
        && let Err(e) = std::fs::remove_file(&cache)
        && e.kind() != std::io::ErrorKind::NotFound
    {
        eprintln!(
            "警告: 古いサムネイルキャッシュを消せませんでした({}): {e}",
            cache.display()
        );
    }
}

fn index_work_inner(path: &Path) -> anyhow::Result<usize> {
    let Some((mtime_secs, size)) = work_stat(path) else {
        anyhow::bail!("作品の情報を取得できませんでした: {}", path.display());
    };
    let dirs: Vec<&Path> = path
        .ancestors()
        .skip(1)
        .filter(|dir| dir.join(INDEX_DB_FILE_NAME).is_file())
        .collect();
    if dirs.is_empty() {
        return Ok(0);
    }

    let entry = read_entry_meta_and_cache_thumbnail(path)?;
    let rt = index_runtime();
    for dir in &dirs {
        let Some(file_name) = relative_key(dir, path) else {
            continue;
        };
        let index = index_db(dir)?;
        rt.block_on(upsert_entries(
            &index.writer,
            &[(file_name, mtime_secs, size, entry.clone())],
        ))?;
        index.mark_changed();
    }
    Ok(dirs.len())
}

/// 消した・移した作品`path`を、祖先のフォルダにあるすべての索引DBから消し(全文検索にも
/// 反映される)、サムネイルのキャッシュも消す。`path`に作品が残っていなくてもよい。
///
/// 1つの索引DBで失敗しても残りからは消し、最初の失敗を返す。
pub fn unindex_work(path: &Path) -> anyhow::Result<()> {
    remove_thumbnail_cache(path);
    let mut result = Ok(());
    for dir in path.ancestors().skip(1) {
        if !dir.join(INDEX_DB_FILE_NAME).is_file() {
            continue;
        }
        let Some(file_name) = relative_key(dir, path) else {
            continue;
        };
        let removed = index_db(dir).and_then(|index| {
            index_runtime().block_on(delete_entries(&index.writer, &[file_name]))?;
            index.mark_changed();
            Ok(())
        });
        result = result.and(removed);
    }
    result
}

/// フォルダを`from`から`to`へ改名した(し終えている)ことを、`from`の祖先のフォルダにある
/// すべての索引DBに反映する。中の作品は変わらないので、読み直さない。
///
/// 1つの索引DBで失敗しても残りは直し、最初の失敗を返す。
pub fn rename_indexed_folder(from: &Path, to: &Path) -> anyhow::Result<()> {
    let mut result = Ok(());
    for dir in from.ancestors().skip(1) {
        if !dir.join(INDEX_DB_FILE_NAME).is_file() {
            continue;
        }
        let (Some(from), Some(to)) = (relative_key(dir, from), relative_key(dir, to)) else {
            continue;
        };
        let renamed = index_db(dir).and_then(|index| {
            index_runtime()
                .block_on(rename_entries(&index.writer, &from, &to))
                .context("ライブラリ索引のフォルダの名前を変えられませんでした")?;
            index.mark_changed();
            Ok(())
        });
        result = result.and(renamed);
    }
    result
}

/// キーがフォルダ`from`の中を指す行を、`to`の中を指すようにする。
async fn rename_entries(db: &DatabaseConnection, from: &str, to: &str) -> anyhow::Result<()> {
    let from = format!("{from}{}", std::path::MAIN_SEPARATOR);
    let to = format!("{to}{}", std::path::MAIN_SEPARATOR);
    // SQLiteの`substr`は文字数で数える。
    let length = from.chars().count() as i64;
    let txn = db.begin().await?;
    let seq = next_search_seq(&txn).await?;
    let statement = |sql: &str, values: Vec<sea_orm::Value>| {
        sea_orm::Statement::from_sql_and_values(txn.get_database_backend(), sql, values)
    };
    // 全文検索の索引は、消した作品と変わった作品として追いつく。
    txn.execute_raw(statement(
        "INSERT INTO entry_deletions (file_name, seq) \
         SELECT file_name, ? FROM entries WHERE substr(file_name, 1, ?) = ? \
         ON CONFLICT (file_name) DO UPDATE SET seq = excluded.seq",
        vec![seq.into(), length.into(), from.clone().into()],
    ))
    .await?;
    txn.execute_raw(statement(
        "UPDATE OR REPLACE entries SET file_name = ? || substr(file_name, ?), search_seq = ? \
         WHERE substr(file_name, 1, ?) = ?",
        vec![to.into(), (length + 1).into(), seq.into(), length.into(), from.into()],
    ))
    .await?;
    txn.commit().await?;
    Ok(())
}

/// `folder`とその中にある索引DBへの接続を閉じ、閉じ終わるまで待つ。改名した後も使い回すと、元の
/// 場所を開いたままになるため。Windowsでは、開いているファイルのあるフォルダは改名できない。
pub(crate) fn close_indexes_in(folder: &Path) {
    let folder = std::fs::canonicalize(folder).unwrap_or_else(|_| folder.to_path_buf());
    let mut indexes = open_indexes();
    let closing: Vec<_> = indexes.extract_if(|dir, _| dir.starts_with(&folder)).collect();
    // 閉じている間に開き直されないよう、ロックを持ったまま待つ。
    for (dir, index) in closing {
        for db in [&index.reader, &index.writer] {
            if let Err(e) = index_runtime().block_on(db.close_by_ref()) {
                eprintln!("警告: ライブラリ索引DBを閉じられませんでした({}): {e}", dir.display());
            }
        }
    }
}

/// 索引DBの読み取り用接続の数。一覧APIは仮想スクロール中に並行して届くため、
/// 書き込み(1本に直列化)とは別に複数持つ。
const INDEX_DB_READER_CONNECTIONS: u32 = 4;

/// 書き込み用の接続が空くのを待つ上限。書き込みは1本の接続に並ぶため、初回の
/// 全件スキャンのような大きな一括UPSERTの後ろでも諦めずに待てる長さにする。
const INDEX_DB_ACQUIRE_TIMEOUT: Duration = Duration::from_secs(600);

/// 1つのフォルダの索引DBへの接続。[`index_db`]がプロセス全体で使い回す。
///
/// 以前は呼び出しのたびに接続を開いて閉じていたため、多数のタスクを同時に
/// 走らせると、作品の保存ごとの[`index_work`]と一覧APIが同じ索引DBの開閉を
/// 繰り返し、ロック競合(WALの最後の接続を閉じる際のチェックポイント等)で
/// 「ライブラリ索引DBを開けませんでした」が多発した。出力先がWindowsの
/// ドライブ(WSL2の9p/drvfs)上だとSQLiteのロックが不安定で特に起きやすい。
///
/// 書き込みは1本の接続(`writer`)に集めてプロセス内で順番待ちにし、SQLite側で
/// 書き込みロックを奪い合わないようにする。読み取りは書き込み中も待たされない
/// よう、別の接続(`reader`)から並行して行う。
struct IndexDb {
    writer: DatabaseConnection,
    reader: DatabaseConnection,
    /// 索引DBのファイル([`INDEX_DB_FILE_NAME`])。
    path: PathBuf,
    /// このプロセスから書き込むたびに増やす([`IndexDb::mark_changed`])。
    generation: AtomicU64,
    /// [`list_facets`]の結果。
    facets: QueryCache<LibraryFacets>,
    /// [`list_groups_indexed`]の結果。
    groups: QueryCache<Vec<WorkGroup>>,
    /// [`matching_names`]の結果。
    names: QueryCache<Vec<String>>,
    /// 全文検索の索引([`search`])。
    search: search::SearchSlot,
}

/// [`QueryCache`]が覚えておく結果の数(問い合わせの種類ごと)。全件分の作品名を
/// 覚えることもある([`matching_names`])ため、少なめにする。
const QUERY_CACHE_CAPACITY: usize = 4;

/// 索引が変わらない限り同じ結果になる問い合わせの結果を、直近の数件だけ覚えておく。
/// 結果を作った時の[`IndexVersion`]と今のものが違えば捨てて作り直す。
struct QueryCache<T> {
    entries: Mutex<std::collections::VecDeque<(IndexVersion, String, Arc<T>)>>,
}

impl<T> QueryCache<T> {
    fn new() -> Self {
        QueryCache {
            entries: Mutex::new(std::collections::VecDeque::new()),
        }
    }

    fn get_or_try_insert(
        &self,
        version: IndexVersion,
        key: String,
        load: impl FnOnce() -> anyhow::Result<T>,
    ) -> anyhow::Result<Arc<T>> {
        {
            let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
            entries.retain(|(cached_version, _, _)| *cached_version == version);
            if let Some((_, _, value)) = entries.iter().find(|(_, cached_key, _)| *cached_key == key) {
                return Ok(Arc::clone(value));
            }
        }
        // 読み込み中はロックを持たない(同じ条件が同時に来れば両方読むが、結果は同じ)。
        let value = Arc::new(load()?);
        let mut entries = self.entries.lock().unwrap_or_else(|e| e.into_inner());
        entries.push_back((version, key, Arc::clone(&value)));
        if entries.len() > QUERY_CACHE_CAPACITY {
            entries.pop_front();
        }
        Ok(value)
    }
}

/// 索引の内容が変わったかを見分けるための値。このプロセスからの書き込みは
/// `generation`で、別プロセス(CLIでのダウンロード等)からの書き込みは索引DBと
/// WALファイルの更新日時・サイズで見分ける。
#[derive(Debug, Clone, PartialEq, Eq)]
struct IndexVersion {
    generation: u64,
    files: [Option<(std::time::SystemTime, u64)>; 2],
}

impl IndexDb {
    fn mark_changed(&self) {
        self.generation.fetch_add(1, Ordering::Relaxed);
    }

    fn version(&self) -> IndexVersion {
        let stamp = |path: &Path| {
            let meta = std::fs::metadata(path).ok()?;
            Some((meta.modified().ok()?, meta.len()))
        };
        let mut wal = self.path.clone().into_os_string();
        wal.push("-wal");
        IndexVersion {
            generation: self.generation.load(Ordering::Relaxed),
            files: [stamp(&self.path), stamp(Path::new(&wal))],
        }
    }
}

/// 索引DBへのアクセスに使う、プロセス全体で1つのTokioランタイム。sqlxの
/// 接続プールは作ったランタイムに紐づくため、呼び出しごとの使い捨てランタイム
/// では接続を使い回せない。呼び出し側は同期関数のまま`block_on`する(複数の
/// スレッドから同時に呼んで良い)。
fn index_runtime() -> &'static tokio::runtime::Runtime {
    static RUNTIME: OnceLock<tokio::runtime::Runtime> = OnceLock::new();
    RUNTIME.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .thread_name("library-index-db")
            .enable_time()
            .build()
            .expect("ライブラリ索引DB用のTokioランタイムを起動できませんでした")
    })
}

/// 開いている索引DBへの接続(フォルダの正規化したパスごと)。
fn open_indexes() -> std::sync::MutexGuard<'static, HashMap<PathBuf, Arc<IndexDb>>> {
    static CACHE: OnceLock<Mutex<HashMap<PathBuf, Arc<IndexDb>>>> = OnceLock::new();
    CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner())
}

/// `dir`直下の索引DBへの接続を返す。フォルダごとに初回だけ開き(無ければ
/// 作成)、以降は同じ接続を使い回す。
fn index_db(dir: &Path) -> anyhow::Result<Arc<IndexDb>> {
    // 同じフォルダを相対パス/絶対パスの両方で指しても1組の接続にまとめる。
    let key = std::fs::canonicalize(dir).unwrap_or_else(|_| dir.to_path_buf());
    let mut cache = open_indexes();
    if let Some(db) = cache.get(&key) {
        // 索引DBが消された(一覧を作り直したい等)場合、古い接続は消えた
        // ファイルを指したままになるため開き直す。
        if key.join(INDEX_DB_FILE_NAME).is_file() {
            return Ok(Arc::clone(db));
        }
        cache.remove(&key);
    }
    // 同じフォルダを同時に初めて開いてもスキーマの初期化が二重に走らないよう、
    // ロックを持ったまま開く(開くのはフォルダごとに初回だけなので待ちは短い)。
    let rt = index_runtime();
    let writer = rt.block_on(open_index_db(&key))?;
    let reader = rt.block_on(connect_index_db(&key, INDEX_DB_READER_CONNECTIONS))?;
    let db = Arc::new(IndexDb {
        writer,
        reader,
        path: key.join(INDEX_DB_FILE_NAME),
        generation: AtomicU64::new(0),
        facets: QueryCache::new(),
        groups: QueryCache::new(),
        names: QueryCache::new(),
        search: search::SearchSlot::default(),
    });
    cache.insert(key, Arc::clone(&db));
    Ok(db)
}

/// SQLiteのファイル`db_path`へ(無ければ作って)つなぐ接続設定。`configure`で
/// 接続ごとの設定を足す。
///
/// パスは接続URLに埋め込まず、sqlxへ直接渡す。URLにすると、パス中の`?`・`#`が
/// パラメータの区切りと解釈されて開けなくなる。Windowsでは`std::fs::canonicalize`が
/// `\\?\C:\…`の形を返すため、どのフォルダでも起きる。
pub(crate) fn sqlite_file_options(
    db_path: &Path,
    configure: impl Fn(SqliteConnectOptions) -> SqliteConnectOptions + Send + Sync + 'static,
) -> ConnectOptions {
    let db_path = db_path.to_path_buf();
    let mut options = ConnectOptions::new("sqlite:");
    options.map_sqlx_sqlite_opts(move |opts| configure(opts.filename(&db_path).create_if_missing(true)));
    options
}

/// `dir`直下の索引DBへ、最大`max_connections`本の接続プールを張る。
async fn connect_index_db(dir: &Path, max_connections: u32) -> anyhow::Result<DatabaseConnection> {
    // 別プロセス(CLI等)と書き込みが競合した際は、即エラーにせず待たせる。
    // PRAGMAで設定するとプール内の1接続にしか効かないため、接続ごとに設定する。
    let mut options = sqlite_file_options(&dir.join(INDEX_DB_FILE_NAME), |opts| {
        opts.busy_timeout(Duration::from_secs(10))
    });
    options
        .max_connections(max_connections)
        // 使い回す前提なので、アイドル時も閉じずに開閉の繰り返しを避ける。
        .idle_timeout(None::<Duration>)
        .max_lifetime(None::<Duration>)
        .acquire_timeout(INDEX_DB_ACQUIRE_TIMEOUT)
        .sqlx_logging(false);
    Database::connect(options)
        .await
        .context("ライブラリ索引DBを開けませんでした")
}

/// `dir`直下の索引DB([`INDEX_DB_FILE_NAME`])を書き込み用(接続1本)に開き(無ければ作成)、
/// テーブルを用意し、旧v2 JSON索引が残っていれば取り込む。
async fn open_index_db(dir: &Path) -> anyhow::Result<DatabaseConnection> {
    let db = connect_index_db(dir, 1).await?;
    db.execute_unprepared("PRAGMA journal_mode = WAL;")
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?;

    db.execute_unprepared(
        "CREATE TABLE IF NOT EXISTS entries (
            file_name TEXT PRIMARY KEY,
            title TEXT NOT NULL,
            author TEXT,
            tags TEXT NOT NULL,
            page_count INTEGER NOT NULL,
            added_at INTEGER NOT NULL,
            source_url TEXT,
            mtime_secs INTEGER NOT NULL,
            size INTEGER NOT NULL
        )",
    )
    .await
    .context("ライブラリ索引DBの初期化に失敗しました")?;

    // `kind`列は後から追加した。既存の索引(この列を持たないもの)へは
    // ALTERで足す。旧バージョンで書いたcbzは`<Format>`を持たず漫画なので、
    // 既定値`Manga`のままで再スキャンは要らない。
    let has_kind: bool = db
        .query_one_raw(sea_orm::Statement::from_string(
            db.get_database_backend(),
            "SELECT 1 FROM pragma_table_info('entries') WHERE name = 'kind'",
        ))
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?
        .is_some();
    if !has_kind {
        db.execute_unprepared("ALTER TABLE entries ADD COLUMN kind TEXT NOT NULL DEFAULT 'Manga'")
            .await
            .context("ライブラリ索引DBの初期化に失敗しました")?;
    }

    // `description`列も同様に後から追加した(概要文が無いcbzは`NULL`のままでよく、
    // 既存行の再スキャンは不要)。
    let has_description: bool = db
        .query_one_raw(sea_orm::Statement::from_string(
            db.get_database_backend(),
            "SELECT 1 FROM pragma_table_info('entries') WHERE name = 'description'",
        ))
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?
        .is_some();
    if !has_description {
        db.execute_unprepared("ALTER TABLE entries ADD COLUMN description TEXT")
            .await
            .context("ライブラリ索引DBの初期化に失敗しました")?;
    }

    // `external_links`列も後から追加した。既存行は`NULL`(未読み取り)のままにし、
    // 一覧の更新で全件を読み直させない([`external_links_indexed`]が必要な分だけ補う)。
    let has_external_links: bool = db
        .query_one_raw(sea_orm::Statement::from_string(
            db.get_database_backend(),
            "SELECT 1 FROM pragma_table_info('entries') WHERE name = 'external_links'",
        ))
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?
        .is_some();
    if !has_external_links {
        db.execute_unprepared("ALTER TABLE entries ADD COLUMN external_links TEXT")
            .await
            .context("ライブラリ索引DBの初期化に失敗しました")?;
    }

    // `published_at`/`published_ts`列も後から追加した。掲載日時を書き出すように
    // なる前の作品は日付を持たないので、既存行は`NULL`のままで再スキャンは要らない。
    //
    // `series`/`series_number`列も同じ。既存行の`NULL`は未読み取りで、必要になったときに
    // 補う([`fill_series`])。
    for (column, ty) in [
        ("published_at", "TEXT"),
        ("published_ts", "INTEGER"),
        ("series", "TEXT"),
        ("series_number", "TEXT"),
    ] {
        let exists = db
            .query_one_raw(sea_orm::Statement::from_string(
                db.get_database_backend(),
                format!("SELECT 1 FROM pragma_table_info('entries') WHERE name = '{column}'"),
            ))
            .await
            .context("ライブラリ索引DBの初期化に失敗しました")?
            .is_some();
        if !exists {
            db.execute_unprepared(&format!("ALTER TABLE entries ADD COLUMN {column} {ty}"))
                .await
                .context("ライブラリ索引DBの初期化に失敗しました")?;
        }
    }

    add_has_video_column(&db)
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?;

    prepare_search_seq(&db, dir)
        .await
        .context("ライブラリ索引DBの初期化に失敗しました")?;

    migrate_legacy_json_index(&db, dir).await;

    Ok(db)
}

/// `has_video`列も後から追加した。この列を足す前は動画を含む作品だけを作品
/// フォルダにしていたので、既存行の値は名前から決められ、全件の読み直しは要らない。
/// 列だけ足して値を入れる前に止まらないよう、1つのトランザクションで行う。
async fn add_has_video_column(db: &DatabaseConnection) -> anyhow::Result<()> {
    let exists = db
        .query_one_raw(sea_orm::Statement::from_string(
            db.get_database_backend(),
            "SELECT 1 FROM pragma_table_info('entries') WHERE name = 'has_video'",
        ))
        .await?
        .is_some();
    if exists {
        return Ok(());
    }
    let txn = db.begin().await?;
    txn.execute_unprepared("ALTER TABLE entries ADD COLUMN has_video BOOLEAN NOT NULL DEFAULT 0")
        .await?;
    txn.execute_unprepared("UPDATE entries SET has_video = 1 WHERE file_name NOT LIKE '%.cbz'")
        .await?;
    txn.commit().await?;
    Ok(())
}

/// 全文検索の索引([`search`])と同期するための変更番号の列・表を用意する。
///
/// - `search_meta`: 最新の変更番号`seq`と、この索引DBを作った時に決める識別子
///   `db_id`(索引DBが作り直されたことを全文検索の側で見分けるため)の1行だけ。
/// - `entries.search_seq`: その行を最後に追加・更新した時の変更番号。
/// - `entry_deletions`: 削除した作品と、削除した時の変更番号。
async fn prepare_search_seq(db: &DatabaseConnection, dir: &Path) -> anyhow::Result<()> {
    let has_search_seq = db
        .query_one_raw(sea_orm::Statement::from_string(
            db.get_database_backend(),
            "SELECT 1 FROM pragma_table_info('entries') WHERE name = 'search_seq'",
        ))
        .await?
        .is_some();
    if !has_search_seq {
        db.execute_unprepared("ALTER TABLE entries ADD COLUMN search_seq INTEGER")
            .await?;
    }
    db.execute_unprepared("CREATE INDEX IF NOT EXISTS entries_search_seq ON entries (search_seq)")
        .await?;
    db.execute_unprepared(
        "CREATE TABLE IF NOT EXISTS entry_deletions (
            file_name TEXT PRIMARY KEY,
            seq INTEGER NOT NULL
        )",
    )
    .await?;
    db.execute_unprepared("CREATE INDEX IF NOT EXISTS entry_deletions_seq ON entry_deletions (seq)")
        .await?;
    db.execute_unprepared(
        "CREATE TABLE IF NOT EXISTS search_meta (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            seq INTEGER NOT NULL,
            db_id TEXT NOT NULL
        )",
    )
    .await?;
    let seed = format!(
        "{}:{}:{:?}",
        dir.display(),
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
    );
    let db_id: String = sha2::Digest::finalize(<sha2::Sha256 as sha2::Digest>::new_with_prefix(seed.as_bytes()))[..16]
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    db.execute_raw(sea_orm::Statement::from_sql_and_values(
        db.get_database_backend(),
        "INSERT OR IGNORE INTO search_meta (id, seq, db_id) VALUES (1, 0, ?)",
        [db_id.into()],
    ))
    .await?;
    Ok(())
}

/// 変更番号を1つ進めて返す。書き込みのトランザクションの最初に呼ぶ(最初の文を
/// 書き込みにすることで、別プロセスと書き込みが重なってもSQLiteの書き込みロックを
/// 待つだけで済み、読み取りから書き込みへの切り替えで失敗しないようにする)。
async fn next_search_seq(txn: &sea_orm::DatabaseTransaction) -> anyhow::Result<i64> {
    txn.execute_unprepared("UPDATE search_meta SET seq = seq + 1 WHERE id = 1")
        .await?;
    let row = txn
        .query_one_raw(sea_orm::Statement::from_string(
            txn.get_database_backend(),
            "SELECT seq FROM search_meta WHERE id = 1",
        ))
        .await?
        .context("ライブラリ索引に変更番号がありません")?;
    Ok(row.try_get("", "seq")?)
}

/// 旧バージョン(v2の単一JSON索引)からの移行。DBがまだ空で、かつ旧
/// 索引ファイルが存在する場合のみ、その内容を取り込む(cbzの再読み込みは
/// 発生しない)。実データ(約8000件)を持つライブラリで索引ストレージを
/// 作り替えると「想定外に時間のかかる全件再走査」が起きた実績があるため、
/// キャッシュ済みメタデータをそのまま1回のUPSERTでまとめて移すことで
/// これを避ける。旧JSONファイル自体は削除せず放置する(次回以降は
/// 無視されるだけで無害)。
async fn migrate_legacy_json_index(db: &DatabaseConnection, dir: &Path) {
    let legacy_path = dir.join(LEGACY_INDEX_JSON_FILE_NAME);
    let Ok(json) = std::fs::read_to_string(&legacy_path) else {
        return;
    };
    let Ok(legacy_index) = serde_json::from_str::<LibraryIndex>(&json) else {
        return;
    };
    let count = Entries::find().count(db).await.unwrap_or(0);
    if count > 0 {
        return;
    }

    let items: Vec<(String, u64, u64, WorkEntry)> = legacy_index
        .entries
        .into_iter()
        .map(|(file_name, indexed)| (file_name, indexed.mtime_secs, indexed.size, indexed.entry))
        .collect();
    if let Err(e) = upsert_entries(db, &items).await {
        eprintln!("警告: 旧ライブラリ索引の移行に失敗しました: {e}");
    }
}

/// 索引DBの全行を読み込む。`WorkEntry::path`はキャッシュ作成時点の値を
/// そのまま保持せず空にしておく(呼び出し側が今回のスキャンで得た実際の
/// パスに必ず上書きするため、`scan_dir_indexed`本体を参照)。
async fn load_all_entries(db: &DatabaseConnection) -> anyhow::Result<HashMap<String, IndexedEntry>> {
    let rows = Entries::find()
        .all(db)
        .await
        .context("ライブラリ索引DBの読み込みに失敗しました")?;

    let mut map = HashMap::with_capacity(rows.len());
    for row in rows {
        let tags: Vec<String> = serde_json::from_str(&row.tags).unwrap_or_default();
        map.insert(
            row.file_name,
            IndexedEntry {
                entry: WorkEntry {
                    path: PathBuf::new(),
                    title: row.title,
                    author: row.author,
                    tags,
                    page_count: row.page_count.max(0) as usize,
                    added_at: row.added_at,
                    source_url: row.source_url,
                    kind: WorkKind::from_format(&row.kind).unwrap_or_default(),
                    description: row.description,
                    external_links: row.external_links.as_deref().and_then(|s| serde_json::from_str(s).ok()),
                    published_at: row.published_at,
                    has_video: row.has_video,
                    series: row.series,
                    series_number: row.series_number,
                    thumbnail: None,
                },
                mtime_secs: row.mtime_secs.max(0) as u64,
                size: row.size.max(0) as u64,
            },
        );
    }
    Ok(map)
}

/// SQLiteの1ステートメントあたりのバインド変数上限(`SQLITE_MAX_VARIABLE_NUMBER`)は
/// ビルド(バンドル版か、システムリンクの古いSQLiteか)により999〜32766と幅が
/// あるため、どちらでも安全なよう小さい方(999)を基準に安全マージンを取った値。
/// 索引は数千件規模になりうる(旧v2 JSON索引からの移行、`output_dir`をドメイン
/// サブフォルダ構成へ移行した直後の全件再スキャン等で、一度に数千件を
/// UPSERT/DELETEすることがある)ため、これを超えると1ステートメントに収めようと
/// した際に「too many SQL variables」でクエリごと失敗する。
const SQLITE_MAX_BIND_VARIABLES: usize = 900;

/// 指定したファイル名の行を索引DBから削除する。[`SQLITE_MAX_BIND_VARIABLES`]を
/// 超えないようチャンクに分け、全体を1トランザクションにまとめることで
/// (件数が多くても)途中失敗時に一部だけ削除された状態にはならないようにする。
async fn delete_entries(db: &DatabaseConnection, file_names: &[String]) -> anyhow::Result<()> {
    if file_names.is_empty() {
        return Ok(());
    }
    let txn = db.begin().await.context("ライブラリ索引からの削除に失敗しました")?;
    let seq = next_search_seq(&txn)
        .await
        .context("ライブラリ索引からの削除に失敗しました")?;
    for chunk in file_names.chunks(SQLITE_MAX_BIND_VARIABLES) {
        Entries::delete_many()
            .filter(EntryColumn::FileName.is_in(chunk.to_vec()))
            .exec(&txn)
            .await
            .context("ライブラリ索引からの削除に失敗しました")?;
    }
    // 全文検索の索引からも消せるよう、消した作品を記録しておく。
    for chunk in file_names.chunks(SQLITE_MAX_BIND_VARIABLES / 2) {
        let placeholders = vec!["(?, ?)"; chunk.len()].join(", ");
        let values = chunk
            .iter()
            .flat_map(|name| [sea_orm::Value::from(name.clone()), sea_orm::Value::from(seq)]);
        txn.execute_raw(sea_orm::Statement::from_sql_and_values(
            txn.get_database_backend(),
            format!(
                "INSERT INTO entry_deletions (file_name, seq) VALUES {placeholders} \
                 ON CONFLICT (file_name) DO UPDATE SET seq = excluded.seq"
            ),
            values,
        ))
        .await
        .context("ライブラリ索引からの削除に失敗しました")?;
    }
    txn.commit().await.context("ライブラリ索引からの削除に失敗しました")?;
    Ok(())
}

/// このテーブルの列数。[`upsert_entries`]が1回のUPSERTに含めて良い行数の
/// 上限(=[`SQLITE_MAX_BIND_VARIABLES`] ÷ 列数)を決めるのに使う。
const ENTRY_COLUMN_COUNT: usize = 18;

/// 新規/更新分をまとめてUPSERTする(初回スキャン等、件数が多い場合に1件ずつ
/// 送るより大幅に速い)。[`SQLITE_MAX_BIND_VARIABLES`]を超えないようチャンクに
/// 分け、全体を1トランザクションにまとめることで(件数が多くても)途中失敗時に
/// 一部だけ反映された状態にはならないようにする。
async fn upsert_entries(db: &DatabaseConnection, items: &[(String, u64, u64, WorkEntry)]) -> anyhow::Result<()> {
    if items.is_empty() {
        return Ok(());
    }
    let chunk_size = (SQLITE_MAX_BIND_VARIABLES / ENTRY_COLUMN_COUNT).max(1);
    let txn = db.begin().await.context("ライブラリ索引へのUPSERTに失敗しました")?;
    let seq = next_search_seq(&txn)
        .await
        .context("ライブラリ索引へのUPSERTに失敗しました")?;
    for chunk in items.chunks(chunk_size) {
        let models: Vec<EntryActiveModel> = chunk
            .iter()
            .map(|(file_name, mtime_secs, size, entry)| {
                let tags_json = serde_json::to_string(&entry.tags).unwrap_or_else(|_| "[]".to_string());
                EntryActiveModel {
                    file_name: Set(file_name.clone()),
                    title: Set(entry.title.clone()),
                    author: Set(entry.author.clone()),
                    tags: Set(tags_json),
                    page_count: Set(entry.page_count as i64),
                    added_at: Set(entry.added_at),
                    source_url: Set(entry.source_url.clone()),
                    kind: Set(entry.kind.as_format().to_string()),
                    mtime_secs: Set(*mtime_secs as i64),
                    size: Set(*size as i64),
                    description: Set(entry.description.clone()),
                    external_links: Set(entry
                        .external_links
                        .as_ref()
                        .map(|links| serde_json::to_string(links).unwrap_or_else(|_| "[]".to_string()))),
                    published_at: Set(entry.published_at.clone()),
                    published_ts: Set(published_ts(entry.published_at.as_deref())),
                    search_seq: Set(Some(seq)),
                    has_video: Set(entry.has_video),
                    series: Set(entry.series.clone()),
                    series_number: Set(entry.series_number.clone()),
                }
            })
            .collect();

        Entries::insert_many(models)
            .on_conflict(
                OnConflict::column(EntryColumn::FileName)
                    .update_columns([
                        EntryColumn::Title,
                        EntryColumn::Author,
                        EntryColumn::Tags,
                        EntryColumn::PageCount,
                        EntryColumn::AddedAt,
                        EntryColumn::SourceUrl,
                        EntryColumn::Kind,
                        EntryColumn::MtimeSecs,
                        EntryColumn::Size,
                        EntryColumn::Description,
                        EntryColumn::ExternalLinks,
                        EntryColumn::PublishedAt,
                        EntryColumn::PublishedTs,
                        EntryColumn::SearchSeq,
                        EntryColumn::HasVideo,
                        EntryColumn::Series,
                        EntryColumn::SeriesNumber,
                    ])
                    .to_owned(),
            )
            .exec_without_returning(&txn)
            .await
            .context("ライブラリ索引へのUPSERTに失敗しました")?;
    }
    txn.commit().await.context("ライブラリ索引へのUPSERTに失敗しました")?;
    Ok(())
}

/// [`open_work`] の軽量版。ページ画像本体(フル解像度バイト列)は返さず、
/// タイトル/著者/ページごとの横長判定だけを返す(Webサーバーの
/// 一覧・メタデータAPI向け)。
///
/// 横長判定を[`PageInfo::is_wide`]としてここで済ませておくことで、以前
/// フロントエンド側(`ViewerPage.tsx`)が見開き自動判定のために全ページを
/// `new Image()`でフル解像度のまま並行ダウンロード+デコードしていた
/// (200ページ・1枚800KBなら開いた瞬間に約160MB)処理が丸ごと不要になる。
/// ここでの寸法取得は画像ヘッダーだけを見る(`image::ImageReader::into_dimensions`
/// はピクセルデータまでは読まない)ため、フルデコードよりずっと軽い。
#[derive(Debug, Clone)]
pub struct ComicInfo {
    pub title: String,
    pub author: Option<String>,
    pub description: Option<String>,
    pub published_at: Option<String>,
    pub tags: Vec<String>,
    pub kind: WorkKind,
    /// 取得元URL(`ComicInfo.xml`の`<Web>`)。無ければ`None`。
    pub source_url: Option<String>,
    pub series: Option<Series>,
    pub pages: Vec<PageInfo>,
}

#[derive(Debug, Clone)]
pub struct PageInfo {
    /// ページのファイル名(cbzなら中でのパス)。
    pub name: String,
    /// 横幅が高さより大きければ`true`。寸法を読み取れなかった場合は
    /// `false`(見開き自動判定では「横長ではない」として扱われるだけで
    /// 実害は無い)。
    pub is_wide: bool,
    /// 動画ページ(`PAGE_VIDEO_EXTENSIONS`)かどうか。ビューアが`<img>`ではなく
    /// `<video>`で描画する必要があるかの判定に使う。
    pub is_video: bool,
}

pub fn comic_info(path: &Path) -> anyhow::Result<ComicInfo> {
    let mut container = WorkContainer::open(path)?;

    // `read_page`(1ページ配信)と同じ並び順(自然順)でindexを揃える必要が
    // あるため、ここでもソートする。
    let mut page_names = container.page_names();
    sort_natural(&mut page_names);
    let ComicInfoXml {
        title,
        author,
        description,
        tags,
        kind,
        published_at,
        source_url,
        series,
        ..
    } = container.comic_info().unwrap_or_default();
    let title = if title.is_empty() { fallback_title(path) } else { title };

    let pages = page_names
        .iter()
        .map(|name| {
            let is_video = is_page_video_entry(name);
            let is_wide = !is_video && container.dimensions(name).map(|(w, h)| w > h).unwrap_or(false);
            PageInfo {
                name: name.clone(),
                is_wide,
                is_video,
            }
        })
        .collect();

    Ok(ComicInfo {
        title,
        author,
        description,
        published_at,
        tags,
        kind,
        source_url,
        series,
        pages,
    })
}

/// 作品が持つ外部のファイル共有サービス(Mega・Rapidgator等)へのリンク。
/// `ComicInfo.xml`に保存したもの(`<ExternalLinks>`)に加え、概要文に書かれたものも
/// 拾う(リンクを保存するようになる前に書き出した作品向け)。ページは読まない。
pub fn external_links(path: &Path) -> anyhow::Result<Vec<String>> {
    let mut container = WorkContainer::open(path)?;
    let info = container.comic_info().unwrap_or_default();
    Ok(crate::debrid::hoster_links(
        info.links.iter().map(String::as_str),
        info.description.as_deref(),
    ))
}

/// 外部リンクを持つ作品1件分([`external_links_indexed`]の要素)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkExternalLinks {
    pub path: PathBuf,
    pub title: String,
    pub links: Vec<String>,
}

/// `dir`配下の索引にある作品のうち、外部リンクを持つものをタイトル順で返す
/// (外部リンクの一覧画面向け)。[`query_dir_indexed`]と同じく索引をそのまま
/// 読み、索引が空の時だけ走査する。リンクがまだ読み取られていない行は、先に
/// [`fill_external_links`]で補う。
pub fn external_links_indexed(dir: &Path) -> anyhow::Result<Vec<WorkExternalLinks>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let index = indexed(dir)?;
    fill_external_links(dir, &index)?;
    let rows = index_runtime()
        .block_on(Entries::find().order_by_asc(EntryColumn::Title).all(&index.reader))
        .context("ライブラリ索引の読み込みに失敗しました")?;
    Ok(rows
        .into_iter()
        .filter_map(|row| {
            let links: Vec<String> = row
                .external_links
                .as_deref()
                .and_then(|s| serde_json::from_str(s).ok())?;
            (!links.is_empty()).then(|| WorkExternalLinks {
                path: dir.join(row.file_name),
                title: row.title,
                links,
            })
        })
        .collect())
}

/// 外部リンクがまだ読み取られていない行(列を足す前に作った索引の行)について、
/// `ComicInfo.xml`だけを読んで索引に補う(ページは読まないため、一覧の更新での
/// 全件読み直しより軽い)。読めなかった作品(消された等)は`NULL`のまま残し、
/// 次の一覧の更新に任せる。
fn fill_external_links(dir: &Path, index: &IndexDb) -> anyhow::Result<()> {
    let rt = index_runtime();
    let unread: Vec<String> = rt
        .block_on(
            Entries::find()
                .select_only()
                .column(EntryColumn::FileName)
                .filter(EntryColumn::ExternalLinks.is_null())
                .into_tuple()
                .all(&index.reader),
        )
        .context("ライブラリ索引の読み込みに失敗しました")?;
    if unread.is_empty() {
        return Ok(());
    }
    let read = read_unread(dir, unread, external_links);
    if read.is_empty() {
        return Ok(());
    }
    rt.block_on(save_external_links(&index.writer, &read))?;
    index.mark_changed();
    Ok(())
}

/// 索引のキー`names`の作品を、並列に`read`で読む。読めなかった作品は結果に含めない。
fn read_unread<T: Send>(
    dir: &Path,
    names: Vec<String>,
    read: impl Fn(&Path) -> anyhow::Result<T> + Sync,
) -> HashMap<String, T> {
    let worker_count = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 16);
    let mut chunks: Vec<Vec<String>> = vec![Vec::new(); worker_count];
    for (i, name) in names.into_iter().enumerate() {
        chunks[i % worker_count].push(name);
    }
    let read = &read;
    std::thread::scope(|scope| {
        chunks
            .into_iter()
            .map(|chunk| {
                scope.spawn(move || {
                    chunk
                        .into_iter()
                        .filter_map(|name| read(&dir.join(&name)).ok().map(|value| (name, value)))
                        .collect::<Vec<_>>()
                })
            })
            .collect::<Vec<_>>()
            .into_iter()
            .flat_map(|h| h.join().unwrap_or_default())
            .collect()
    })
}

/// シリーズがまだ読み取られていない行を補う([`fill_external_links`]と同じ)。
fn fill_series(dir: &Path, index: &IndexDb) -> anyhow::Result<()> {
    let rt = index_runtime();
    let unread: Vec<String> = rt
        .block_on(
            Entries::find()
                .select_only()
                .column(EntryColumn::FileName)
                .filter(EntryColumn::Series.is_null())
                .into_tuple()
                .all(&index.reader),
        )
        .context("ライブラリ索引の読み込みに失敗しました")?;
    if unread.is_empty() {
        return Ok(());
    }
    let read = read_unread(dir, unread, |path| Ok(title_and_series(path)?.1));
    if read.is_empty() {
        return Ok(());
    }
    rt.block_on(save_series(&index.writer, read))
        .context("ライブラリ索引の更新に失敗しました")?;
    index.mark_changed();
    Ok(())
}

async fn save_series(db: &DatabaseConnection, read: HashMap<String, Option<Series>>) -> anyhow::Result<()> {
    let txn = db.begin().await?;
    for (file_name, series) in read {
        let (series, number) = series_columns(series);
        Entries::update_many()
            .col_expr(EntryColumn::Series, Expr::value(series))
            .col_expr(EntryColumn::SeriesNumber, Expr::value(number))
            .filter(EntryColumn::FileName.eq(file_name))
            // 読んでいる間に設定された値([`index_work`])を、古い値に戻さない。
            .filter(EntryColumn::Series.is_null())
            .exec(&txn)
            .await?;
    }
    txn.commit().await?;
    Ok(())
}

/// シリーズ1つ分([`list_series_indexed`]の要素)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeriesSummary {
    pub name: String,
    pub count: usize,
    /// サムネイルに使う作品。巻の順で最初の、ページのある作品(どれにも無ければ最初の作品)。
    pub cover: PathBuf,
    /// `cover`のページ数(0ならサムネイルが無い)。
    pub cover_page_count: usize,
    /// `cover`の[`WorkEntry::added_at`]。
    pub cover_added_at: i64,
}

/// シリーズの並び替えと集計に使う列。
#[derive(sea_orm::FromQueryResult)]
struct SeriesRow {
    file_name: String,
    title: String,
    page_count: i64,
    added_at: i64,
    series: String,
    series_number: Option<String>,
}

/// `dir`配下のシリーズを、名前の自然順に返す。
pub fn list_series_indexed(dir: &Path) -> anyhow::Result<Vec<SeriesSummary>> {
    if !dir.is_dir() {
        return Ok(Vec::new());
    }
    let index = indexed(dir)?;
    fill_series(dir, &index)?;
    let rows = index_runtime()
        .block_on(
            Entries::find()
                .select_only()
                .columns([
                    EntryColumn::FileName,
                    EntryColumn::Title,
                    EntryColumn::PageCount,
                    EntryColumn::AddedAt,
                    EntryColumn::Series,
                    EntryColumn::SeriesNumber,
                ])
                .filter(EntryColumn::Series.ne(""))
                .into_model::<SeriesRow>()
                .all(&index.reader),
        )
        .context("ライブラリ索引の読み込みに失敗しました")?;
    let mut by_name: HashMap<String, Vec<SeriesRow>> = HashMap::new();
    for row in rows {
        by_name.entry(row.series.clone()).or_default().push(row);
    }
    let mut series: Vec<SeriesSummary> = by_name
        .into_iter()
        .filter_map(|(name, works)| {
            let count = works.len();
            let has_no_pages = |row: &SeriesRow| row.page_count <= 0;
            let cover = works.into_iter().min_by_key(|row| {
                (
                    has_no_pages(row),
                    volume_order(row.series_number.as_deref(), &row.title, &row.file_name),
                )
            })?;
            Some(SeriesSummary {
                name,
                count,
                cover: dir.join(&cover.file_name),
                cover_page_count: cover.page_count.max(0) as usize,
                cover_added_at: cover.added_at,
            })
        })
        .collect();
    series.sort_by_cached_key(|s| (NaturalKey(natural_segments(&s.name)), s.name.clone()));
    Ok(series)
}

/// シリーズ`name`の作品を、巻の順に返す。巻の無い作品は最後に置く。
pub fn series_works_indexed(dir: &Path, name: &str) -> anyhow::Result<Vec<WorkEntry>> {
    let Some(Series { name, .. }) = Series::new(name, None).filter(|_| dir.is_dir()) else {
        return Ok(Vec::new());
    };
    let index = indexed(dir)?;
    fill_series(dir, &index)?;
    let mut rows = index_runtime()
        .block_on(Entries::find().filter(EntryColumn::Series.eq(name)).all(&index.reader))
        .context("ライブラリ索引の読み込みに失敗しました")?;
    rows.sort_by_cached_key(|row| volume_order(row.series_number.as_deref(), &row.title, &row.file_name));
    Ok(rows.into_iter().map(|row| entry_from_row(dir, row)).collect())
}

/// シリーズの中での並び順。巻(無ければ最後)、題名、パスの順に比べる。
fn volume_order(number: Option<&str>, title: &str, file_name: &str) -> (bool, NaturalKey, NaturalKey, String) {
    let natural = |text: &str| NaturalKey(natural_segments(text));
    (
        number.is_none(),
        natural(&sortable_volume(number.unwrap_or_default())),
        natural(title),
        file_name.to_string(),
    )
}

/// 巻を、自然順で正しく並ぶ形にする。全角の数字は半角にする。`上`・`中`・`下`と
/// `前`・`中`・`後`は、文字の順では並ばないので数字にする。
fn sortable_volume(number: &str) -> String {
    match number.trim_end_matches(['巻', '編']) {
        "上" | "前" => "1".to_string(),
        "中" => "2".to_string(),
        "下" | "後" => "3".to_string(),
        _ => number
            .chars()
            .map(|c| match c {
                '０'..='９' => char::from(b'0' + (c as u32 - '０' as u32) as u8),
                '．' => '.',
                _ => c,
            })
            .collect(),
    }
}

/// [`external_links_indexed`]で読み取った外部リンクを索引に書き込む。
async fn save_external_links(db: &DatabaseConnection, links: &HashMap<String, Vec<String>>) -> anyhow::Result<()> {
    if links.is_empty() {
        return Ok(());
    }
    let txn = db.begin().await.context("ライブラリ索引の更新に失敗しました")?;
    // 全文検索の索引も外部リンクの有無(`has:link`)を持つため、変更番号を進めて反映させる。
    let seq = next_search_seq(&txn)
        .await
        .context("ライブラリ索引の更新に失敗しました")?;
    for (file_name, links) in links {
        Entries::update_many()
            .col_expr(
                EntryColumn::ExternalLinks,
                Expr::value(serde_json::to_string(links).unwrap_or_else(|_| "[]".to_string())),
            )
            .col_expr(EntryColumn::SearchSeq, Expr::value(seq))
            .filter(EntryColumn::FileName.eq(file_name.as_str()))
            .exec(&txn)
            .await
            .context("ライブラリ索引の更新に失敗しました")?;
    }
    txn.commit().await.context("ライブラリ索引の更新に失敗しました")?;
    Ok(())
}

/// 外部リンクから保存したファイル・フォルダの中の、画面に表示できる
/// 画像・動画・テキスト([`saved_media`]の要素)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SavedMedia {
    /// 保存したフォルダからの相対パス(区切りは`/`)。保存したもの自体が
    /// 画像・動画のファイルなら空文字列。
    pub relative: String,
    pub is_wide: bool,
    pub is_video: bool,
    /// テキストファイル([`is_saved_text_entry`])なら`true`。
    pub is_text: bool,
}

/// 外部リンクから保存したもの(`saved`。1つのファイル、またはフォルダ)のうち、
/// 画面に表示できる画像・動画・テキストを、自然順で列挙する。フォルダは
/// サブフォルダまで探す。それ以外のファイル(zip等)は含めない。
pub fn saved_media(saved: &Path) -> Vec<SavedMedia> {
    fn media(path: &Path, relative: String) -> Option<SavedMedia> {
        let name = path.file_name()?.to_str()?;
        let is_video = is_page_video_entry(name);
        let is_text = is_saved_text_entry(name);
        if !is_video && !is_text && !is_page_image_entry(name) {
            return None;
        }
        let is_wide = !is_video && !is_text && file_dimensions(path).is_some_and(|(w, h)| w > h);
        Some(SavedMedia {
            relative,
            is_wide,
            is_video,
            is_text,
        })
    }
    fn walk(dir: &Path, prefix: &str, names: &mut Vec<String>) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let Some(name) = entry.file_name().to_str().map(str::to_string) else {
                continue;
            };
            let relative = format!("{prefix}{name}");
            match entry.file_type() {
                Ok(t) if t.is_dir() => walk(&entry.path(), &format!("{relative}/"), names),
                Ok(t) if t.is_file() => names.push(relative),
                _ => {}
            }
        }
    }

    if saved.is_file() {
        return media(saved, String::new()).into_iter().collect();
    }
    let mut names = Vec::new();
    walk(saved, "", &mut names);
    sort_natural(&mut names);
    names
        .into_iter()
        .filter_map(|relative| media(&saved.join(&relative), relative))
        .collect()
}

/// 作品の添付ファイルのzip(`zip`)の中の、画面に表示できる画像・動画・テキストを、
/// 自然順で列挙する([`saved_media`]のzip版。`relative`はzip内のパス)。zipは展開
/// せず、中央ディレクトリだけを読む(寸法も調べないので`is_wide`は常に`false`)。
/// zipを作ったOSが紛れ込ませるもの(`__MACOSX/`・`.`始まりのファイル)は含めない。
pub fn zip_media(zip: &Path) -> anyhow::Result<Vec<SavedMedia>> {
    let archive = ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut names: Vec<String> = archive
        .file_names()
        .filter(|name| is_zip_media_entry(name))
        .map(str::to_string)
        .collect();
    sort_natural(&mut names);
    Ok(names
        .into_iter()
        .map(|relative| SavedMedia {
            is_wide: false,
            is_video: is_page_video_entry(&relative),
            is_text: is_saved_text_entry(&relative),
            relative,
        })
        .collect())
}

/// [`zip_media`]が列挙するエントリか。
fn is_zip_media_entry(name: &str) -> bool {
    let base = name.rsplit('/').next().unwrap_or(name);
    !name.split('/').any(|part| part == "__MACOSX")
        && !base.starts_with('.')
        && (is_page_image_entry(name) || is_page_video_entry(name) || is_saved_text_entry(name))
}

/// zip内の1エントリ([`open_zip_media`]の結果)。
#[derive(Debug)]
pub enum ZipMediaEntry {
    /// 無圧縮(`Stored`)で格納されている。中身の位置をそのまま配信できる。
    Stored(PageLocation),
    /// 圧縮されている(展開後のバイト数)。[`copy_zip_media`]で展開して読む。
    Compressed { size: u64 },
}

/// [`zip_media`]で列挙したzip内の`name`を開く。無圧縮なら中身の位置を返す
/// (動画の`Range`配信用。[`open_page`]のcbzと同じ)。
pub fn open_zip_media(zip: &Path, name: &str) -> anyhow::Result<ZipMediaEntry> {
    anyhow::ensure!(is_zip_media_entry(name), "表示できるファイルではありません: {name}");
    let mut archive = ZipArchive::new(std::fs::File::open(zip)?)?;
    let entry = archive.by_name(name)?;
    Ok(if entry.compression() == zip::CompressionMethod::Stored {
        ZipMediaEntry::Stored(PageLocation {
            file_name: name.to_string(),
            file: zip.to_path_buf(),
            offset: entry.data_start(),
            len: entry.size(),
        })
    } else {
        ZipMediaEntry::Compressed { size: entry.size() }
    })
}

/// zip内の`name`([`zip_media`]で列挙したもの)を展開して`out`へ書き出し、書き出した
/// バイト数を返す。
pub fn copy_zip_media(zip: &Path, name: &str, out: &mut dyn std::io::Write) -> anyhow::Result<u64> {
    anyhow::ensure!(is_zip_media_entry(name), "表示できるファイルではありません: {name}");
    let mut archive = ZipArchive::new(std::fs::File::open(zip)?)?;
    let mut entry = archive.by_name(name)?;
    Ok(std::io::copy(&mut entry, out)?)
}

/// 画像ファイルの寸法(ヘッダーだけを読む)。
fn file_dimensions(path: &Path) -> Option<(u32, u32)> {
    let file = std::fs::File::open(path).ok()?;
    let mut prefix = Vec::new();
    file.take(DIMENSION_PROBE_BYTES).read_to_end(&mut prefix).ok()?;
    if let Some(d) = image_dimensions(&prefix) {
        return Some(d);
    }
    if (prefix.len() as u64) < DIMENSION_PROBE_BYTES {
        return None;
    }
    image_dimensions(&std::fs::read(path).ok()?)
}

/// [`open_work`] の1ページ版。該当ページ以外は展開しないため、
/// ページ単位でリクエストするWebサーバーの画像配信APIに向く。
pub fn read_page(path: &Path, index: usize) -> anyhow::Result<WorkPage> {
    let mut container = WorkContainer::open(path)?;

    let mut page_names = container.page_names();
    sort_natural(&mut page_names);

    let name = page_names
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("ページが見つかりません: index={index}"))?
        .clone();
    let is_video = is_page_video_entry(&name);
    let bytes = container
        .read(&name)
        .ok_or_else(|| anyhow::anyhow!("作品内のページを読み込めませんでした: {name}"))?;
    let dimensions = (!is_video).then(|| image_dimensions(&bytes)).flatten();

    Ok(WorkPage {
        file_name: name,
        bytes,
        dimensions,
        is_video,
    })
}

/// 作品内のページの中身が、ファイル上のどこに無加工で置かれているか
/// ([`open_page`]参照)。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PageLocation {
    pub file_name: String,
    /// 中身を含む実ファイル(作品フォルダならページファイル自体、cbzならcbz)。
    pub file: PathBuf,
    /// `file`内での中身の開始位置(バイト)。
    pub offset: u64,
    /// 中身の長さ(バイト)。
    pub len: u64,
}

/// [`open_page`]の結果。
#[derive(Debug)]
pub enum PageContent {
    /// 読み込んだページ(静止画、および位置を特定できない動画)。
    Loaded(WorkPage),
    /// 動画ページの位置。配信側が必要な範囲(`Range`)だけを読む。
    Located(PageLocation),
}

/// [`read_page`]の、動画ページを読み込まない版(ビューアへのページ配信用)。
///
/// 動画ページは数百MB〜数GBになりうるうえ、ブラウザはシーク時に`Range`で
/// 一部分だけを要求する。そのため全体を読み込まず、中身の位置
/// ([`PageContent::Located`])だけを返す。作品フォルダではページファイルそのもの、
/// cbzでは無圧縮(`Stored`)で格納されたエントリのデータ部分を指す(圧縮されている
/// エントリは位置を特定できないため、従来どおり読み込んで返す)。
/// 静止画ページは[`read_page`]と同じく読み込んで返す。作品を開くのは1回だけ。
pub fn open_page(path: &Path, index: usize) -> anyhow::Result<PageContent> {
    let mut container = WorkContainer::open(path)?;
    let mut page_names = container.page_names();
    sort_natural(&mut page_names);
    let name = page_names
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("ページが見つかりません: index={index}"))?
        .clone();

    if is_page_video_entry(&name) {
        let location = match &mut container {
            WorkContainer::Dir(dir) => {
                let file = WorkContainer::dir_entry_path(dir, &name)
                    .ok_or_else(|| anyhow::anyhow!("不正なページ名です: {name}"))?;
                let len = std::fs::metadata(&file)?.len();
                Some(PageLocation {
                    file_name: name.clone(),
                    file,
                    offset: 0,
                    len,
                })
            }
            WorkContainer::Zip(zip) => {
                let entry = zip.by_name(&name)?;
                (entry.compression() == zip::CompressionMethod::Stored).then(|| PageLocation {
                    file_name: name.clone(),
                    file: path.to_path_buf(),
                    offset: entry.data_start(),
                    len: entry.size(),
                })
            }
        };
        if let Some(location) = location {
            return Ok(PageContent::Located(location));
        }
    }

    let bytes = container
        .read(&name)
        .ok_or_else(|| anyhow::anyhow!("作品内のページを読み込めませんでした: {name}"))?;
    let is_video = is_page_video_entry(&name);
    let dimensions = (!is_video).then(|| image_dimensions(&bytes)).flatten();
    Ok(PageContent::Loaded(WorkPage {
        file_name: name,
        bytes,
        dimensions,
        is_video,
    }))
}

fn fallback_title(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("untitled")
        .to_string()
}

/// ページ画像として扱う拡張子。これ以外(ディレクトリエントリ・
/// `Thumbs.db`・`credits.txt`等、他ツール製cbzに紛れ込みうるファイル)は
/// ページとして数えない/配信しない。
const PAGE_IMAGE_EXTENSIONS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "avif"];
/// ページ動画として扱う拡張子(静止画と同じ投稿単位で動画を
/// 配布するサイト向け)。[`PageInfo::is_video`]/`WorkPage::is_video`参照。
const PAGE_VIDEO_EXTENSIONS: &[&str] = &["mp4", "webm"];

fn page_entry_extension(name: &str) -> Option<&str> {
    if name.ends_with('/') {
        return None;
    }
    Path::new(name).extension().and_then(|e| e.to_str())
}

pub fn is_page_image_entry(name: &str) -> bool {
    page_entry_extension(name).is_some_and(|ext| PAGE_IMAGE_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// 外部リンクから保存したもののうち、テキストとして表示するファイルの拡張子
/// (説明書き・パスワードのメモ・字幕等)。
const SAVED_TEXT_EXTENSIONS: &[&str] = &[
    "txt", "text", "md", "markdown", "nfo", "diz", "log", "csv", "tsv", "json", "xml", "ini", "srt", "vtt",
];

/// 外部リンクから保存したファイルのうち、テキストとして表示するものか。
pub fn is_saved_text_entry(name: &str) -> bool {
    page_entry_extension(name).is_some_and(|ext| SAVED_TEXT_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

pub fn is_page_video_entry(name: &str) -> bool {
    page_entry_extension(name).is_some_and(|ext| PAGE_VIDEO_EXTENSIONS.iter().any(|e| e.eq_ignore_ascii_case(ext)))
}

/// 作品フォルダ`dir`が動画ページを含むか。
pub fn folder_has_video(dir: &Path) -> std::io::Result<bool> {
    for entry in std::fs::read_dir(dir)? {
        if entry?.file_name().to_str().is_some_and(is_page_video_entry) {
            return Ok(true);
        }
    }
    Ok(false)
}

pub(crate) fn is_page_name(name: &str) -> bool {
    name != COMIC_INFO_FILE_NAME && (is_page_image_entry(name) || is_page_video_entry(name))
}

/// 自然順に並んだページ名のうち、最初の静止画(サムネイルの元にする)。
/// 動画ページは静止画としてデコードできないため飛ばす。
fn first_image_page(sorted_page_names: &[String]) -> Option<&str> {
    sorted_page_names
        .iter()
        .map(String::as_str)
        .find(|n| is_page_image_entry(n))
}

/// ページ名を「自然順」(数字部分を数値として比較する辞書順)に並べ替える。
/// 自作cbz(`cbz.rs`)は常にゼロ埋めした連番なので単純な辞書順でも問題
/// ないが、他ツール製cbz(`page1.jpg`, `page2.jpg`, ..., `page10.jpg`)を
/// 取り込むと、単純な辞書順では `page1, page10, page11, page2, ...` の
/// ように並んでしまう。
///
/// 比較関数を`sort_by`に渡すと比較のたびに両方の名前をセグメント分割
/// (`String`確保)するため、ページ数の多いcbzでは O(n log n) 回の確保が
/// 発生する。キーを1回だけ計算する。
fn sort_natural(names: &mut [String]) {
    names.sort_by_cached_key(|n| NaturalKey(natural_segments(n)));
}

struct NaturalKey(Vec<Segment>);

impl PartialEq for NaturalKey {
    fn eq(&self, other: &Self) -> bool {
        self.cmp(other) == std::cmp::Ordering::Equal
    }
}
impl Eq for NaturalKey {}
impl PartialOrd for NaturalKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl Ord for NaturalKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        cmp_segments(&self.0, &other.0)
    }
}

fn cmp_segments(a_segs: &[Segment], b_segs: &[Segment]) -> std::cmp::Ordering {
    for (a_seg, b_seg) in a_segs.iter().zip(b_segs.iter()) {
        let ord = match (a_seg, b_seg) {
            (Segment::Num(x), Segment::Num(y)) => x.cmp(y),
            (Segment::Text(x), Segment::Text(y)) => x.cmp(y),
            // 数字か否かが噛み合わない場合(例: "page" と "10")は
            // 文字列表現同士を比較する(順序さえ決定的であればよいため)。
            (Segment::Num(x), Segment::Text(y)) => x.to_string().cmp(y),
            (Segment::Text(x), Segment::Num(y)) => x.cmp(&y.to_string()),
        };
        if ord != std::cmp::Ordering::Equal {
            return ord;
        }
    }
    a_segs.len().cmp(&b_segs.len())
}

enum Segment {
    Num(u64),
    Text(String),
}

/// 文字列を「数字の連続」と「数字以外の連続」が交互に並ぶセグメント列に
/// 分割する(`sort_natural`の下ごしらえ)。
fn natural_segments(s: &str) -> Vec<Segment> {
    let mut segments = Vec::new();
    let mut chars = s.chars().peekable();
    while let Some(&c) = chars.peek() {
        let mut buf = String::new();
        let is_digit_run = c.is_ascii_digit();
        while let Some(&c) = chars.peek() {
            if c.is_ascii_digit() != is_digit_run {
                break;
            }
            buf.push(c);
            chars.next();
        }
        segments.push(if is_digit_run {
            Segment::Num(buf.parse().unwrap_or(u64::MAX))
        } else {
            Segment::Text(buf)
        });
    }
    segments
}

/// ヘッダー解析に最初に読む先頭バイト数。ほとんどの画像はこれで寸法が
/// 取れる。
const DIMENSION_PROBE_BYTES: u64 = 64 * 1024;

/// 画像のバイト列(先頭部分だけでもよい)から寸法を読み取る。ヘッダーだけを
/// 見るため、ピクセルデータまではデコードしない。
fn image_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()
}

fn read_zip_entry<R: Read + Seek>(zip: &mut ZipArchive<R>, name: &str) -> Option<Vec<u8>> {
    let mut file = zip.by_name(name).ok()?;
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes).ok()?;
    Some(bytes)
}

/// [`parse_comic_info`]が`ComicInfo.xml`から読み取った内容。
#[derive(Default)]
struct ComicInfoXml {
    title: String,
    author: Option<String>,
    tags: Vec<String>,
    source_url: Option<String>,
    kind: WorkKind,
    description: Option<String>,
    /// 外部のファイル共有サービスへのリンク(`<ExternalLinks><Link>`。
    /// [`crate::cbz`]が書き出す独自の要素)。
    links: Vec<String>,
    /// 掲載日時。[`crate::cbz`]が書き出す独自の`<PublishedAt>`を優先し、無ければ
    /// 標準の`<Year>`/`<Month>`/`<Day>`(他のツールで作ったcbz。3つ揃っている
    /// 場合だけ)から日付だけを作る。
    published_at: Option<String>,
    /// `<Series>`と巻。巻は`<Number>`で、その要素が無ければ`<Volume>`。
    series: Option<Series>,
}

/// `ComicInfo.xml`から`Title`/`Writer`/`Tags`を読み取る。以前は
/// `<Title>`という文字列の単純検索(`extract_tag`)だったため、属性付き
/// タグ(`<Title lang="ja">`)・自己終了タグ・コメント内の出現などで
/// 誤動作しうるうえ、数値文字参照(`&#x30A2;`のような)もデコードできな
/// かった。`quick-xml`のイベントAPIで実際にXMLとして解析する。
fn parse_comic_info(bytes: &[u8]) -> Option<ComicInfoXml> {
    let xml = std::str::from_utf8(bytes).ok()?;

    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);

    let mut title = String::new();
    let mut author: Option<String> = None;
    let mut tags = Vec::new();
    let mut source_url: Option<String> = None;
    let mut kind = WorkKind::default();
    let mut description: Option<String> = None;
    let mut links = Vec::new();
    let mut published_at: Option<String> = None;
    let (mut series, mut number, mut volume) = (None, None, None);
    let (mut year, mut month, mut day): (Option<i32>, Option<u8>, Option<u8>) = (None, None, None);
    // 今どの要素の中にいるか(直近の`Start`イベントの要素名)。ネストは
    // 1階層(`<ComicInfo><Title>...`)しか無い前提で十分。
    let mut current = String::new();
    let mut buf = Vec::new();

    loop {
        match reader.read_event_into(&mut buf) {
            Ok(quick_xml::events::Event::Start(e)) => {
                current = String::from_utf8_lossy(e.local_name().as_ref()).into_owned();
                if current == "Number" {
                    number = Some(String::new());
                }
            }
            Ok(quick_xml::events::Event::Empty(e)) if e.local_name().as_ref() == b"Number" => {
                number = Some(String::new());
            }
            Ok(quick_xml::events::Event::Text(e)) => {
                let Ok(text) = e.unescape() else { continue };
                match current.as_str() {
                    "Series" => series = Some(text.into_owned()),
                    "Number" => number = Some(text.into_owned()),
                    // `-1`は、ComicInfoの仕様で値が無いことを表す。
                    "Volume" => volume = Some(text.into_owned()).filter(|v| v.trim() != "-1"),
                    "Title" => title = text.into_owned(),
                    "Writer" => author = Some(text.into_owned()),
                    "Tags" => tags = parse_tags(&text),
                    "Format" => kind = WorkKind::from_format(&text).unwrap_or_default(),
                    "Web" => {
                        let url = text.into_owned();
                        if !url.is_empty() {
                            source_url = Some(url);
                        }
                    }
                    "Summary" => {
                        let text = text.into_owned();
                        if !text.is_empty() {
                            description = Some(text);
                        }
                    }
                    "Year" => year = text.trim().parse().ok(),
                    "Month" => month = text.trim().parse().ok(),
                    "Day" => day = text.trim().parse().ok(),
                    crate::cbz::PUBLISHED_AT_ELEMENT => published_at = scraper_plugin_protocol::date::normalize(&text),
                    crate::cbz::EXTERNAL_LINK_ELEMENT => {
                        let link = text.trim();
                        if !link.is_empty() {
                            links.push(link.to_string());
                        }
                    }
                    _ => {}
                }
            }
            Ok(quick_xml::events::Event::End(_)) => current.clear(),
            Ok(quick_xml::events::Event::Eof) => break,
            Err(_) => break,
            _ => {}
        }
        buf.clear();
    }

    let published_at = published_at.or_else(|| {
        let date = scraper_plugin_protocol::date::PublishedAt::from_date(year?, month?, day?)?;
        Some(date.to_string())
    });

    Some(ComicInfoXml {
        title,
        author,
        tags,
        source_url,
        kind,
        description,
        links,
        published_at,
        series: series.and_then(|name| Series::new(&name, number.or(volume).as_deref())),
    })
}

/// 索引の`published_ts`列(並び替え用のUNIX時刻)の値。
fn published_ts(published_at: Option<&str>) -> Option<i64> {
    scraper_plugin_protocol::date::PublishedAt::parse(published_at?).map(|d| d.unix_seconds())
}

/// [`crate::cbz`] が `", "` 区切りで書き出す `<Tags>` の内容を分割する。
fn parse_tags(raw: &str) -> Vec<String> {
    raw.split(',')
        .map(|t| t.trim().to_string())
        .filter(|t| !t.is_empty())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// 1x1ピクセルの最小限のPNG。`image::load_from_memory` でデコードでき、
    /// `resize_thumbnail` がサムネイルキャッシュを実際に書き出す条件を
    /// 満たすために使う。
    const TINY_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 0, 0, 181, 28,
        12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1, 39, 24, 227, 102, 0, 0, 0, 0,
        73, 69, 78, 68, 174, 66, 96, 130,
    ];

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// 索引DBのパスに`?`・`#`があっても開ける(接続URLに埋め込むとパラメータの区切りと
    /// 解釈される。Windowsでは`std::fs::canonicalize`が`\\?\C:\…`を返すため、どの
    /// フォルダでも起きる)。Windowsのファイル名には`?`を使えないため、Unixで確かめる。
    #[cfg(unix)]
    #[test]
    fn index_db_opens_in_a_folder_whose_path_contains_url_delimiters() {
        let dir = temp_dir("url?delimiters#in-path");
        let (total, _) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(total, 0);
        assert!(dir.join(INDEX_DB_FILE_NAME).is_file());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn published_at_falls_back_to_a_complete_standard_year_month_day() {
        let info = |xml: &str| parse_comic_info(xml.as_bytes()).unwrap().published_at;
        assert_eq!(
            info("<ComicInfo><Year>2020</Year><Month>3</Month><Day>4</Day></ComicInfo>").as_deref(),
            Some("2020-03-04"),
            "他のツールで作ったcbz"
        );
        assert_eq!(
            info("<ComicInfo><Year>2020</Year><Month>3</Month></ComicInfo>"),
            None,
            "日が無ければ推測しない"
        );
        assert_eq!(
            info("<ComicInfo><Year>2020</Year><Month>2</Month><Day>30</Day></ComicInfo>"),
            None
        );
        assert_eq!(
            info(
                "<ComicInfo><Year>2020</Year><Month>3</Month><Day>4</Day>\
                 <PublishedAt>2020-03-04T23:00:00-05:00</PublishedAt></ComicInfo>"
            )
            .as_deref(),
            Some("2020-03-04T23:00:00-05:00"),
            "独自の要素があれば時刻まで"
        );
    }

    #[test]
    fn zip_media_lists_media_inside_the_zip_and_serves_them_without_extracting_stored_ones() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("bundle.zip");
        let mut zip = zip::ZipWriter::new(std::fs::File::create(&path).unwrap());
        let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
        let deflated = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        zip.add_directory("set/", stored).unwrap();
        zip.start_file("set/10.png", deflated).unwrap();
        zip.write_all(b"png10").unwrap();
        zip.start_file("set/2.mp4", stored).unwrap();
        zip.write_all(b"video").unwrap();
        zip.start_file("set/readme.txt", deflated).unwrap();
        zip.write_all(b"hello").unwrap();
        zip.start_file("set/model.psd", deflated).unwrap();
        zip.write_all(b"psd").unwrap();
        zip.start_file("__MACOSX/set/._2.mp4", stored).unwrap();
        zip.write_all(b"junk").unwrap();
        zip.finish().unwrap();

        let media = zip_media(&path).unwrap();
        let names: Vec<(&str, bool, bool)> = media
            .iter()
            .map(|m| (m.relative.as_str(), m.is_video, m.is_text))
            .collect();
        assert_eq!(
            names,
            [
                ("set/2.mp4", true, false),
                ("set/10.png", false, false),
                ("set/readme.txt", false, true)
            ]
        );

        let ZipMediaEntry::Stored(location) = open_zip_media(&path, "set/2.mp4").unwrap() else {
            panic!("無圧縮のエントリは位置を返す");
        };
        let bytes = std::fs::read(&path).unwrap();
        let start = location.offset as usize;
        assert_eq!(&bytes[start..start + location.len as usize], b"video");

        assert!(matches!(
            open_zip_media(&path, "set/10.png").unwrap(),
            ZipMediaEntry::Compressed { size: 5 }
        ));
        let mut out = Vec::new();
        assert_eq!(copy_zip_media(&path, "set/10.png", &mut out).unwrap(), 5);
        assert_eq!(out, b"png10");

        assert!(
            open_zip_media(&path, "set/model.psd").is_err(),
            "表示できないものは開かない"
        );
        assert!(copy_zip_media(&path, "__MACOSX/set/._2.mp4", &mut out).is_err());
    }

    #[test]
    fn saved_media_lists_images_and_videos_under_the_folder_in_natural_order() {
        let dir = temp_dir("saved-media");
        let mut wide = Vec::new();
        image::RgbImage::new(4, 2)
            .write_to(&mut Cursor::new(&mut wide), image::ImageFormat::Png)
            .unwrap();
        std::fs::create_dir_all(dir.join("part/sub")).unwrap();
        std::fs::write(dir.join("10.mp4"), b"video").unwrap();
        std::fs::write(dir.join("2.png"), &wide).unwrap();
        std::fs::write(dir.join("readme.txt"), b"text").unwrap();
        std::fs::write(dir.join("bundle.zip"), b"zip").unwrap();
        std::fs::write(dir.join("part/sub/1.png"), TINY_PNG).unwrap();

        let media = saved_media(&dir);
        let summary: Vec<_> = media
            .iter()
            .map(|m| (m.relative.as_str(), m.is_wide, m.is_video, m.is_text))
            .collect();
        assert_eq!(
            summary,
            vec![
                ("2.png", true, false, false),
                ("10.mp4", false, true, false),
                ("part/sub/1.png", false, false, false),
                ("readme.txt", false, false, true),
            ],
            "画像・動画・テキストだけを自然順で、サブフォルダは相対パスで返す"
        );

        let single = saved_media(&dir.join("10.mp4"));
        assert_eq!(
            single,
            vec![SavedMedia {
                relative: String::new(),
                is_wide: false,
                is_video: true,
                is_text: false,
            }]
        );
        assert_eq!(saved_media(&dir.join("readme.txt")).len(), 1);
        assert!(saved_media(&dir.join("bundle.zip")).is_empty());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn creator_key_takes_the_leading_path_segments_matching_the_pattern() {
        let pattern = "/*/user/*";
        assert_eq!(
            creator_key(pattern, "https://creators.example/alpha/user/123/post/9?o=1").as_deref(),
            Some("/alpha/user/123")
        );
        assert_eq!(
            creator_key(pattern, "https://creators.example/beta/user/123/post/9").as_deref(),
            Some("/beta/user/123"),
            "サービスが違えば別のキー"
        );
        assert_eq!(creator_key(pattern, "https://creators.example/posts?q=x"), None);
        assert_eq!(
            creator_key(pattern, "https://creators.example/alpha/users/123/post/9"),
            None
        );
        assert_eq!(creator_key(pattern, "https://creators.example/alpha/user"), None);
    }

    #[test]
    fn creator_page_url_keeps_only_the_creator_part_of_the_source_url() {
        let pattern = "/*/user/*";
        assert_eq!(
            creator_page_url(pattern, "https://creators.example/alpha/user/123/post/9?o=1#top").as_deref(),
            Some("https://creators.example/alpha/user/123")
        );
        assert_eq!(
            creator_page_url(pattern, "http://localhost:8080/alpha/user/1/post/2").as_deref(),
            Some("http://localhost:8080/alpha/user/1")
        );
        assert_eq!(creator_page_url(pattern, "https://creators.example/posts?q=x"), None);
        assert_eq!(creator_page_url(pattern, "javascript:alert(1)//alpha/user/1"), None);
        assert_eq!(creator_page_url(pattern, "not a url"), None);
    }

    #[test]
    fn creator_icon_url_fills_the_wildcards_of_a_matching_key() {
        let (pattern, template) = ("/*/user/*", "/icons/{1}/{2}");
        assert_eq!(
            creator_icon_url(pattern, template, "creators.example", "/alpha/user/424212").as_deref(),
            Some("https://creators.example/icons/alpha/424212")
        );
        assert_eq!(
            creator_icon_url(
                pattern,
                "https://img.example.com/{2}.png",
                "creators.example",
                "/alpha/user/1"
            )
            .as_deref(),
            Some("https://img.example.com/1.png")
        );
        // キーがパターンにちょうど一致しない・余計な階層がある
        assert_eq!(
            creator_icon_url(pattern, template, "creators.example", "/alpha/users/1"),
            None
        );
        assert_eq!(
            creator_icon_url(pattern, template, "creators.example", "/alpha/user/1/post/2"),
            None
        );
        assert_eq!(creator_icon_url(pattern, template, "creators.example", ""), None);
        // 画面から渡る値でURLの意図を変えられない
        assert_eq!(
            creator_icon_url(pattern, template, "creators.example", "/../user/1"),
            None
        );
        assert_eq!(
            creator_icon_url(pattern, template, "creators.example", "/alpha/user/1%2F..%2Fx"),
            None
        );
        assert_eq!(
            creator_icon_url(pattern, template, "evil.com/x?", "/alpha/user/1"),
            None
        );
        assert_eq!(
            creator_icon_url(pattern, template, "user@evil.com", "/alpha/user/1"),
            None
        );
        // 置き換えきれないテンプレート・相対パスは使わない
        assert_eq!(
            creator_icon_url(pattern, "/icons/{3}", "creators.example", "/alpha/user/1"),
            None
        );
        assert_eq!(
            creator_icon_url(pattern, "icons/{1}", "creators.example", "/alpha/user/1"),
            None
        );
    }

    /// 取得元URL・作者名・掲載日時を持つ作品(cbz)を書き出す。
    fn write_creator_work(dir: &Path, name: &str, source_url: &str, author: Option<&str>, published_at: &str) {
        let work = crate::model::ScrapedWork {
            metadata: crate::model::WorkMetadata::new(name, source_url)
                .author(author.map(str::to_string))
                .published_at(Some(published_at.to_string())),
            pages: vec![crate::model::PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        crate::cbz::write_work(&dir.join(format!("{name}.cbz")), work).unwrap();
    }

    #[test]
    fn works_are_grouped_by_creator_page_or_by_author_name() {
        let dir = temp_dir("groups");
        let base = "https://creators.example";
        write_creator_work(
            &dir,
            "a1",
            &format!("{base}/alpha/user/1/post/1"),
            Some("旧名"),
            "2024-01-01",
        );
        write_creator_work(
            &dir,
            "a2",
            &format!("{base}/alpha/user/1/post/2"),
            Some("作者A"),
            "2024-02-01",
        );
        write_creator_work(
            &dir,
            "a3",
            &format!("{base}/beta/user/9/post/3"),
            Some("作者A"),
            "2024-03-01",
        );
        write_creator_work(
            &dir,
            "b1",
            &format!("{base}/alpha/user/10/post/4"),
            Some("作者B"),
            "2024-01-15",
        );
        write_creator_work(&dir, "x1", &format!("{base}/posts/5"), None, "2024-01-20");
        let query = IndexQuery {
            source_host: Some("creators.example".into()),
            ..Default::default()
        };

        let by_creator = Grouping::CreatorPage("/*/user/*".into());
        let groups = list_groups_indexed(&dir, &query, &by_creator).unwrap();
        let summary: Vec<(&str, Option<&str>, usize)> = groups
            .iter()
            .map(|g| (g.key.as_str(), g.author.as_deref(), g.count))
            .collect();
        assert_eq!(
            summary,
            [
                ("", None, 1),
                ("/alpha/user/1", Some("作者A"), 2),
                ("/alpha/user/10", Some("作者B"), 1),
                ("/beta/user/9", Some("作者A"), 1),
            ],
            "1と10は別のクリエイター、作者名は最も新しい作品のもの"
        );
        assert_eq!(groups[1].latest, dir.join("a2.cbz"));
        assert_eq!(groups[1].latest_added_at, file_mtime_secs(&dir.join("a2.cbz")));
        assert_eq!(
            groups[1].latest_source_url.as_deref(),
            Some("https://creators.example/alpha/user/1/post/2")
        );

        let by_author = list_groups_indexed(&dir, &query, &Grouping::Author).unwrap();
        let summary: Vec<(&str, usize)> = by_author.iter().map(|g| (g.key.as_str(), g.count)).collect();
        assert_eq!(summary, [("", 1), ("作者A", 2), ("作者B", 1), ("旧名", 1)]);

        let in_group = |grouping: &Grouping, key: &str| {
            let (total, entries) = query_dir_indexed(
                &dir,
                &IndexQuery {
                    group: Some(GroupFilter {
                        grouping: grouping.clone(),
                        key: key.into(),
                    }),
                    limit: Some(1),
                    ..query.clone()
                },
            )
            .unwrap();
            (total, entries.into_iter().map(|e| e.title).collect::<Vec<_>>())
        };
        assert_eq!(in_group(&by_creator, "/alpha/user/1"), (2, vec!["a1".to_string()]));
        assert_eq!(in_group(&by_creator, "/alpha/user/10"), (1, vec!["b1".to_string()]));
        assert_eq!(in_group(&by_creator, ""), (1, vec!["x1".to_string()]));
        assert_eq!(in_group(&Grouping::Author, "作者A"), (2, vec!["a2".to_string()]));
        assert_eq!(in_group(&Grouping::Author, ""), (1, vec!["x1".to_string()]));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn paths_are_listed_in_order_and_entries_are_read_back_in_the_given_order() {
        let dir = temp_dir("paths-indexed");
        let base = "https://creators.example";
        write_creator_work(
            &dir,
            "c",
            &format!("{base}/alpha/user/1/post/3"),
            Some("作者A"),
            "2024-03-01",
        );
        write_creator_work(
            &dir,
            "a",
            &format!("{base}/alpha/user/1/post/1"),
            Some("作者A"),
            "2024-01-01",
        );
        write_creator_work(
            &dir,
            "b",
            &format!("{base}/alpha/user/2/post/2"),
            Some("作者B"),
            "2024-02-01",
        );

        let paths = query_paths_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(paths, ["a.cbz", "b.cbz", "c.cbz"].map(|n| dir.join(n)), "タイトル順");

        let in_creator = IndexQuery {
            group: Some(GroupFilter {
                grouping: Grouping::CreatorPage("/*/user/*".into()),
                key: "/alpha/user/1".into(),
            }),
            order: SortOrder::Desc,
            // パスの一覧はページングしない(呼び出し側で並び替えてから切り出すため)。
            limit: Some(1),
            ..Default::default()
        };
        let paths = query_paths_indexed(&dir, &in_creator).unwrap();
        assert_eq!(paths, ["c.cbz", "a.cbz"].map(|n| dir.join(n)));

        let picked = [dir.join("c.cbz"), dir.join("消えた.cbz"), dir.join("a.cbz")];
        let entries = entries_indexed(&dir, &picked).unwrap();
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["c", "a"],
            "渡した順のまま、索引に無いものは除く"
        );
        assert_eq!(entries[0].author.as_deref(), Some("作者A"));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn tags_and_source_groups_are_rebuilt_after_the_index_changes() {
        let dir = temp_dir("facets-cache");
        write_creator_work(
            &dir,
            "a",
            "https://creators.example/alpha/user/1/post/1",
            None,
            "2024-01-01",
        );
        scan_dir_indexed(&dir).unwrap();
        let hosts = |dir: &Path| {
            let facets = list_facets(dir).unwrap();
            facets.source_hosts
        };
        assert_eq!(hosts(&dir), ["creators.example"]);
        assert_eq!(hosts(&dir), ["creators.example"], "2回目は覚えておいた結果");

        let added = dir.join("b.cbz");
        write_creator_work(&dir, "b", "https://example.com/posts/2", None, "2024-01-02");
        index_work(&added).unwrap();
        assert_eq!(hosts(&dir).len(), 2, "索引に追記したら作り直す");

        std::fs::remove_file(&added).unwrap();
        scan_dir_indexed(&dir).unwrap();
        assert_eq!(hosts(&dir), ["creators.example"], "索引から消えたら作り直す");
        std::fs::remove_dir_all(&dir).ok();
    }

    fn sample_png(width: u32, height: u32) -> Vec<u8> {
        let mut png = Cursor::new(Vec::new());
        image::DynamicImage::new_rgb8(width, height)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        png.into_inner()
    }

    #[test]
    fn a_given_image_becomes_the_thumbnail_only_for_a_work_without_still_images() {
        let dir = temp_dir("given-video-thumbnail");
        let video_only = dir.join("video");
        let with_image = dir.join("mixed");
        for work in [&video_only, &with_image] {
            std::fs::create_dir_all(work).unwrap();
            std::fs::write(work.join("000.mp4"), b"video").unwrap();
        }
        std::fs::write(with_image.join("001.png"), sample_png(8, 8)).unwrap();

        for work in [&video_only, &with_image] {
            set_video_thumbnail(work, &sample_png(640, 320));
        }
        let thumbnail = image::load_from_memory(&read_thumbnail(&video_only).unwrap()).unwrap();
        assert_eq!((thumbnail.width(), thumbnail.height()), (320, 160));
        assert!(!thumbnail_cache_path(&with_image).unwrap().exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 本物のffmpegの代わりに、呼ばれた回数を記録して決まった画像を出力するスクリプトを使う。
    #[cfg(unix)]
    #[test]
    fn a_video_thumbnail_is_created_once_and_failures_are_not_retried() {
        use std::os::unix::fs::PermissionsExt;

        let dir = temp_dir("ffmpeg-video-thumbnail");
        let ffmpeg = dir.join("ffmpeg");
        std::fs::write(dir.join("frame.png"), sample_png(64, 32)).unwrap();
        let script = format!(
            "#!/bin/sh\ncd '{}'\necho x >> calls\ncase \"$*\" in\n  *bad*) exit 1 ;;\n  *'-ss 1 '*) ;;\n  *) cat frame.png ;;\nesac\n",
            dir.display()
        );
        std::fs::write(&ffmpeg, script).unwrap();
        std::fs::set_permissions(&ffmpeg, std::fs::Permissions::from_mode(0o755)).unwrap();
        let calls = || std::fs::read_to_string(dir.join("calls")).unwrap().lines().count();
        for name in ["good", "bad"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
            std::fs::write(dir.join(name).join("000.webm"), b"video").unwrap();
        }

        let created = create_video_thumbnail(&dir.join("good"), &ffmpeg).unwrap();
        assert_eq!(calls(), 2, "1秒より短い動画は先頭から取り直す");
        assert_eq!(read_thumbnail(&dir.join("good")).unwrap(), created);
        assert_eq!(create_video_thumbnail(&dir.join("good"), &ffmpeg).unwrap(), created);
        assert_eq!(calls(), 2, "作ったものを使い回す");

        assert!(create_video_thumbnail(&dir.join("bad"), &ffmpeg).is_err());
        assert!(create_video_thumbnail(&dir.join("bad"), &ffmpeg).is_err());
        assert_eq!(calls(), 3, "失敗した動画は繰り返し試さない");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn index_work_adds_a_new_work_to_existing_indexes_without_a_rescan() {
        let root = temp_dir("index-work");
        let site = root.join("example.com");
        std::fs::create_dir_all(&site).unwrap();
        write_cbz(&site.join("old.cbz"));
        scan_dir_indexed(&root).unwrap();

        let new = site.join("new.cbz");
        write_cbz(&new);
        assert_eq!(index_work(&new).unwrap(), 1, "索引DBがあるのはルートだけ");

        let (total, _) = query_dir_indexed(&root, &IndexQuery::default()).unwrap();
        assert_eq!(total, 2, "「更新」せずとも一覧に追加されている");
        assert!(
            !site.join(INDEX_DB_FILE_NAME).exists(),
            "索引DBの無いフォルダには作らない(初回の全件スキャンを飛ばさないため)"
        );
        std::fs::remove_dir_all(&root).ok();
    }

    /// 多数のタスクが同時に作品を保存しても、同じ索引DBへの追記が(開閉の
    /// 繰り返しによるロック競合で)失敗せず、一覧の問い合わせとも並行できること。
    #[test]
    fn index_work_from_many_threads_at_once_adds_every_work() {
        let root = temp_dir("index-work-concurrent");
        std::fs::create_dir_all(&root).unwrap();
        scan_dir_indexed(&root).unwrap();

        let works: Vec<PathBuf> = (0..32).map(|i| root.join(format!("{i:02}.cbz"))).collect();
        for work in &works {
            write_cbz(work);
        }
        std::thread::scope(|scope| {
            for work in &works {
                scope.spawn(|| assert_eq!(index_work(work).unwrap(), 1));
                scope.spawn(|| query_dir_indexed(&root, &IndexQuery::default()).unwrap());
            }
        });

        let (total, _) = query_dir_indexed(&root, &IndexQuery::default()).unwrap();
        assert_eq!(total, works.len());
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn index_written_work_replaces_a_thumbnail_left_by_an_earlier_work_with_the_same_name() {
        let root = temp_dir("index-written-work");
        std::fs::create_dir_all(&root).unwrap();
        scan_dir_indexed(&root).unwrap();

        let work = root.join("作品.cbz");
        let cache = thumbnail_cache_path(&work).unwrap();
        // 以前同じ名前で保存して消された作品のサムネイルが残っている。
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"old thumbnail").unwrap();
        write_cbz(&work);

        assert_eq!(index_written_work(&work).unwrap(), 1);
        let thumbnail = read_thumbnail(&work).unwrap();
        assert_ne!(thumbnail, b"old thumbnail", "今回の作品の先頭ページで作り直す");
        assert!(!thumbnail.is_empty());
        std::fs::remove_dir_all(&root).ok();
    }

    fn write_cbz(path: &Path) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file("001.png", options).unwrap();
        zip.write_all(TINY_PNG).unwrap();
        zip.finish().unwrap();
    }

    /// 指定したページ名(zipへの格納順は`names`の順、必ずしもソート済みで
    /// なくてよい)を持つcbzを書き出す。他ツール製cbz(`page1.jpg`,
    /// `page10.jpg`等)の自然順ソートを検証するために使う。
    fn write_cbz_with_pages(path: &Path, names: &[&str]) {
        let file = std::fs::File::create(path).unwrap();
        let mut zip = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default();
        for name in names {
            zip.start_file(*name, options).unwrap();
            zip.write_all(TINY_PNG).unwrap();
        }
        zip.finish().unwrap();
    }

    #[test]
    fn tag_similarity_is_the_jaccard_coefficient_of_the_two_tag_sets() {
        let a = vec!["恋愛".to_string(), "学園".to_string(), "コメディ".to_string()];
        let b = vec!["恋愛".to_string(), "学園".to_string(), "ファンタジー".to_string()];
        // 共通2件(恋愛, 学園) ÷ 和集合4件 = 0.5
        assert_eq!(tag_similarity(&a, &b), 0.5);
        assert_eq!(tag_similarity(&a, &a), 1.0, "完全一致は1.0");
        assert_eq!(tag_similarity(&a, &[]), 0.0, "片方が空なら0");
        assert_eq!(tag_similarity(&a, &["ホラー".to_string()]), 0.0, "共通タグが無ければ0");
    }

    #[test]
    fn tag_similarity_ignores_case() {
        let a = vec!["Fantasy".to_string()];
        let b = vec!["fantasy".to_string()];
        assert_eq!(tag_similarity(&a, &b), 1.0);
    }

    #[test]
    fn removes_orphaned_thumbnail_cache_when_file_disappears() {
        let dir = temp_dir("orphan-thumbnail");
        let cbz_path = dir.join("作品.cbz");
        write_cbz(&cbz_path);

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        let cache_path = dir.join(THUMBNAIL_CACHE_DIR).join("作品.cbz.jpg");
        assert!(cache_path.exists(), "初回スキャンでサムネイルキャッシュが作られること");

        std::fs::remove_file(&cbz_path).unwrap();
        let entries = scan_dir_indexed(&dir).unwrap();
        assert!(entries.is_empty());
        assert!(
            !cache_path.exists(),
            "cbz削除後の再スキャンで孤立サムネイルキャッシュも削除されること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 孤立サムネイルキャッシュの削除先([`thumbnail_cache_path`]が実際に
    /// 書き込む場所)は作品の実の親ディレクトリ配下なので、ドメインサブ
    /// フォルダ内の作品でも(`dir`直下に決め打ちせず)正しい場所から
    /// 削除できることを確認する回帰テスト。
    #[test]
    fn removes_orphaned_thumbnail_cache_for_a_work_inside_a_domain_subfolder() {
        let dir = temp_dir("orphan-thumbnail-nested");
        let domain_dir = dir.join("example.com");
        std::fs::create_dir_all(&domain_dir).unwrap();
        let cbz_path = domain_dir.join("作品.cbz");
        write_cbz(&cbz_path);

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        let cache_path = domain_dir.join(THUMBNAIL_CACHE_DIR).join("作品.cbz.jpg");
        assert!(
            cache_path.exists(),
            "ドメインサブフォルダ内でもサムネイルキャッシュが作られること"
        );

        std::fs::remove_file(&cbz_path).unwrap();
        let entries = scan_dir_indexed(&dir).unwrap();
        assert!(entries.is_empty());
        assert!(
            !cache_path.exists(),
            "ドメインサブフォルダ内の孤立サムネイルキャッシュも正しい場所から削除されること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// SQLite索引の中核となる不変条件: mtime/サイズが変わっていない
    /// ファイルはcbzを再度開かず、索引に入っている値をそのまま返す。
    /// 索引DBの行を直接「見張り役」の値に書き換えてから再スキャンし、
    /// その値がそのまま返ることを確認する(再読み込みされていればcbzの
    /// フォールバックタイトルに上書きされてしまうはず)。
    #[test]
    fn reuses_cached_metadata_on_unchanged_files_without_rescanning() {
        let dir = temp_dir("reuse-cache");
        let cbz_path = dir.join("作品.cbz");
        write_cbz(&cbz_path);

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1);

        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let db = rt.block_on(open_index_db(&dir)).unwrap();
        rt.block_on(async {
            let existing = Entries::find_by_id("作品.cbz".to_string())
                .one(&db)
                .await
                .unwrap()
                .unwrap();
            let mut am: EntryActiveModel = existing.into();
            am.title = Set("キャッシュ由来のタイトル".to_string());
            am.update(&db).await
        })
        .unwrap();
        drop(db);
        drop(rt);

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].title, "キャッシュ由来のタイトル",
            "mtime/サイズが変わっていないファイルは索引のキャッシュ値がそのまま使われ、cbzを再読み込みしないこと"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 旧v2(単一JSONファイル)索引が残っているフォルダを初めてスキャン
    /// した際、cbzを再読み込みせず旧索引の内容をそのままSQLiteへ取り込む
    /// ことを確認する(実データ約8000件を持つライブラリで索引ストレージを
    /// 作り替えた際に「想定外に時間のかかる全件再走査」が起きた実績が
    /// あるため、移行時にcbzへ触れないことが重要)。
    #[test]
    fn migrates_legacy_json_index_without_rescanning_cbz_files() {
        let dir = temp_dir("migrate-json-index");
        let cbz_path = dir.join("旧作品.cbz");
        write_cbz(&cbz_path);

        let metadata = std::fs::metadata(&cbz_path).unwrap();
        let mtime_secs = metadata
            .modified()
            .unwrap()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let size = metadata.len();

        let mut legacy_entries = HashMap::new();
        legacy_entries.insert(
            "旧作品.cbz".to_string(),
            IndexedEntry {
                entry: WorkEntry {
                    path: PathBuf::new(),
                    title: "移行済みタイトル".to_string(),
                    author: None,
                    tags: vec![],
                    page_count: 1,
                    added_at: 0,
                    source_url: None,
                    kind: WorkKind::Manga,
                    description: None,
                    external_links: None,
                    published_at: None,
                    has_video: false,
                    series: None,
                    series_number: None,
                    thumbnail: None,
                },
                mtime_secs,
                size,
            },
        );
        std::fs::write(
            dir.join(LEGACY_INDEX_JSON_FILE_NAME),
            serde_json::to_string(&LibraryIndex {
                entries: legacy_entries,
            })
            .unwrap(),
        )
        .unwrap();

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(
            entries[0].title, "移行済みタイトル",
            "旧v2 JSON索引の内容がそのままSQLiteへ移行され、cbzが再スキャンされていないこと"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 索引DBへのUPSERTが1回のSQL文に収まらないほど大量の行(数千件)を
    /// 一度に送っても失敗しないこと(回帰テスト)。SQLiteの1ステートメント
    /// あたりのバインド変数上限(ビルドにより999〜32766)を超えると
    /// 「too many SQL variables」でUPSERT自体が失敗していた
    /// ([`super::SQLITE_MAX_BIND_VARIABLES`]参照)。旧v2 JSON索引からの
    /// 移行はファイルの実在チェックをせず1回のUPSERTにまとめて送るため、
    /// この経路で再現できる。
    #[test]
    fn upserts_a_batch_larger_than_the_sqlite_bind_variable_limit() {
        let dir = temp_dir("large-upsert-batch");
        let mut legacy_entries = HashMap::new();
        for i in 0..5000 {
            legacy_entries.insert(
                format!("作品{i}.cbz"),
                IndexedEntry {
                    entry: WorkEntry {
                        path: PathBuf::new(),
                        title: format!("タイトル{i}"),
                        author: None,
                        tags: vec![],
                        page_count: 1,
                        added_at: 0,
                        source_url: None,
                        kind: WorkKind::Manga,
                        description: None,
                        external_links: None,
                        published_at: None,
                        has_video: false,
                        series: None,
                        series_number: None,
                        thumbnail: None,
                    },
                    mtime_secs: 0,
                    size: 0,
                },
            );
        }
        std::fs::write(
            dir.join(LEGACY_INDEX_JSON_FILE_NAME),
            serde_json::to_string(&LibraryIndex {
                entries: legacy_entries,
            })
            .unwrap(),
        )
        .unwrap();

        // `scan_dir_indexed`はファイルが実在するものしか返さない(このテストの
        // 5000件は実ファイルを伴わないダミー)ため、移行自体(=UPSERT)が
        // 成功したかどうかは、実在チェックをしない`query_dir_indexed`の
        // 総件数で確認する。
        let (total, _) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(total, 5000);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `query_dir_indexed`は一覧表示の通常パス(自動読み込み)向けの高速版。
    /// 外部でのファイル変更を検知する必要が無いという前提のもと、
    /// `stat`確認を一切せず索引の内容をそのまま返す。cbzを削除しても
    /// (`scan_dir_indexed`なら消えるはずの)エントリがそのまま残ることで、
    /// このトレードオフが意図通り機能していることを確認する。
    #[test]
    fn query_dir_indexed_returns_stale_data_without_detecting_external_changes() {
        let dir = temp_dir("query-indexed-stale");
        let cbz_path = dir.join("作品.cbz");
        write_cbz(&cbz_path);

        let entries = scan_dir_indexed(&dir).unwrap();
        assert_eq!(entries.len(), 1, "事前に一度だけ実スキャンして索引を作っておく");

        std::fs::remove_file(&cbz_path).unwrap();

        let (total, cached) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(
            (total, cached.len()),
            (1, 1),
            "query_dir_indexedはstat確認をしないため、削除済みファイルの索引もそのまま返ること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// フォルダを一度も実スキャンしていない(索引が空の)場合、
    /// `query_dir_indexed`は何も表示できないまま終わらせず、
    /// `scan_dir_indexed`にフォールバックして実データを返す。
    #[test]
    fn query_dir_indexed_falls_back_to_full_scan_when_index_is_empty() {
        let dir = temp_dir("query-indexed-empty-index");
        let cbz_path = dir.join("作品.cbz");
        write_cbz(&cbz_path);

        let (total, cached) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(
            (total, cached.len()),
            (1, 1),
            "索引が空でも実スキャンへフォールバックして結果が返ること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// タイトル検索・タグ絞り込み(AND)・並び替え・ページングがSQLへ
    /// 正しくpushdownされることを確認する。
    #[test]
    fn query_dir_indexed_applies_filters_sort_and_pagination() {
        let dir = temp_dir("query-indexed-filters");
        for (name, title, tags) in [
            ("a.cbz", "アルファ作品", vec!["冒険", "ファンタジー"]),
            ("b.cbz", "ベータ作品", vec!["冒険"]),
            ("c.cbz", "ガンマ作品", vec!["日常"]),
        ] {
            write_cbz(&dir.join(name));
            let _ = (title, tags);
        }
        // タイトル・タグは`write_cbz`が生成する既定値のままでは検証できない
        // ため、スキャン後に索引DBの行を直接書き換える(cbz自体はページ画像
        // 検証に不要な最小構成のまま)。
        scan_dir_indexed(&dir).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let db = rt.block_on(open_index_db(&dir)).unwrap();
        rt.block_on(async {
            for (name, title, tags) in [
                ("a.cbz", "アルファ作品", vec!["冒険", "ファンタジー"]),
                ("b.cbz", "ベータ作品", vec!["冒険"]),
                ("c.cbz", "ガンマ作品", vec!["日常"]),
            ] {
                let existing = Entries::find_by_id(name.to_string()).one(&db).await.unwrap().unwrap();
                let mut am: EntryActiveModel = existing.into();
                am.title = Set(title.to_string());
                am.tags = Set(serde_json::to_string(&tags).unwrap());
                am.update(&db).await.unwrap();
            }
        });
        drop(db);
        drop(rt);

        let (total, entries) = query_dir_indexed(
            &dir,
            &IndexQuery {
                tags: vec!["冒険".to_string()],
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(total, 2, "タグ絞り込みで「冒険」を含む2件だけがヒットすること");
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            vec!["アルファ作品", "ベータ作品"],
            "既定のtitle昇順で並ぶこと"
        );

        // `exclude_video_folders`は動画を含む作品フォルダだけを除き、画像だけの
        // 作品フォルダは残すこと。
        write_work_dir(&dir, "動画作品", "デルタ作品", &["001.jpg", "002.mp4"]);
        write_work_dir(&dir, "画像作品", "イプシロン作品", &["001.jpg"]);
        scan_dir_indexed(&dir).unwrap();
        let (total, _) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!(total, 5);
        let (_, entries) = query_dir_indexed(
            &dir,
            &IndexQuery {
                title: Some("has:video".to_string()),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            ["デルタ作品"],
            "has:videoは画像だけの作品フォルダを含まないこと"
        );
        let (total, entries) = query_dir_indexed(
            &dir,
            &IndexQuery {
                exclude_video_folders: true,
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(total, 4, "動画を含む作品フォルダだけを除くこと");
        assert!(entries.iter().all(|e| e.title != "デルタ作品"));
        std::fs::remove_dir_all(dir.join("動画作品")).unwrap();
        std::fs::remove_dir_all(dir.join("画像作品")).unwrap();
        scan_dir_indexed(&dir).unwrap();

        let (total, entries) = query_dir_indexed(
            &dir,
            &IndexQuery {
                order: SortOrder::Desc,
                offset: 1,
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(total, 3, "絞り込み無しなら総件数は3件");
        assert_eq!(
            entries.iter().map(|e| e.title.as_str()).collect::<Vec<_>>(),
            vec!["ガンマ作品"],
            "title降順(ベータ→ガンマ→アルファ)で2番目(offset=1, limit=1)が返ること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `has_video`列の無い索引を開くと、作品フォルダの行だけが動画ありになること。
    #[test]
    fn has_video_column_is_filled_from_the_names_of_existing_rows() {
        let dir = temp_dir("has-video-migration");
        write_cbz(&dir.join("漫画.cbz"));
        write_work_dir(&dir, "動画", "動画", &["001.mp4"]);
        scan_dir_indexed(&dir).unwrap();
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let rows = rt.block_on(async {
            let db = connect_index_db(&dir, 1).await.unwrap();
            db.execute_unprepared("ALTER TABLE entries DROP COLUMN has_video")
                .await
                .unwrap();
            db.close().await.unwrap();
            let db = open_index_db(&dir).await.unwrap();
            let rows = load_all_entries(&db).await.unwrap();
            db.close().await.unwrap();
            rows
        });
        assert!(!rows["漫画.cbz"].entry.has_video);
        assert!(rows["動画"].entry.has_video);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extract_host_drops_the_www_prefix() {
        assert_eq!(extract_host("https://example.com/gallery/1"), Some("example.com"));
        assert_eq!(extract_host("https://www.example.com/gallery/1"), Some("example.com"));
    }

    #[test]
    fn extract_host_returns_none_for_empty_input() {
        assert_eq!(extract_host(""), None);
    }

    /// 他ツール製cbz(`page1.jpg`, `page2.jpg`, ..., `page10.jpg`)は単純な
    /// 辞書順だと `page1, page10, page2, ...` の順に並んでしまうため、
    /// `read_page`が自然順ソートで正しい位置を返すことを確認する。
    #[test]
    fn read_page_sorts_page_names_naturally_not_lexicographically() {
        let dir = temp_dir("read-page-natural-sort");
        let cbz_path = dir.join("作品.cbz");
        // 格納順をわざとソート順と無関係にしておく(zip内の並びに依存
        // していないことも合わせて確認する)。
        write_cbz_with_pages(
            &cbz_path,
            &[
                "page10.jpg",
                "page1.jpg",
                "page9.jpg",
                "page2.jpg",
                "page3.jpg",
                "page4.jpg",
                "page5.jpg",
                "page6.jpg",
                "page7.jpg",
                "page8.jpg",
            ],
        );

        let page = read_page(&cbz_path, 9).unwrap();
        assert_eq!(page.file_name, "page10.jpg");
        let page = read_page(&cbz_path, 0).unwrap();
        assert_eq!(page.file_name, "page1.jpg");
        let page = read_page(&cbz_path, 8).unwrap();
        assert_eq!(page.file_name, "page9.jpg");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn video_page_entries_are_recognized_as_pages_but_skip_dimension_detection() {
        let dir = temp_dir("video-page");
        let cbz_path = dir.join("作品.cbz");
        // 中身は(テスト用に)実際には静止画(TINY_PNG)だが、拡張子で動画と
        // 判定されるため、寸法検出(is_wide)は試みられずfalseになることを確認する。
        write_cbz_with_pages(&cbz_path, &["1.jpg", "2.mp4"]);

        let page0 = read_page(&cbz_path, 0).unwrap();
        assert!(!page0.is_video);
        assert!(page0.dimensions.is_some(), "静止画は通常どおり寸法を検出する");

        let page1 = read_page(&cbz_path, 1).unwrap();
        assert!(page1.is_video, "mp4はページとして拾われ、動画と判定される");
        assert!(page1.dimensions.is_none(), "動画は寸法検出を試みない");

        let info = comic_info(&cbz_path).unwrap();
        assert_eq!(info.pages.len(), 2, "動画もページ数に含まれること");
        assert!(!info.pages[0].is_video);
        assert!(info.pages[1].is_video);
        assert!(!info.pages[1].is_wide, "動画ページは横長判定を試みずfalseになる");

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 作品フォルダ(`ComicInfo.xml` + ページファイル群をzipにせず置いたもの)を
    /// `dir`直下に作る。
    fn write_work_dir(dir: &Path, name: &str, title: &str, pages: &[&str]) -> PathBuf {
        let work = dir.join(name);
        std::fs::create_dir_all(&work).unwrap();
        std::fs::write(
            work.join("ComicInfo.xml"),
            format!(
                "<?xml version=\"1.0\"?><ComicInfo><Title>{title}</Title><Web>https://example.com/{name}</Web>\
                 <Format>Illustration</Format></ComicInfo>"
            ),
        )
        .unwrap();
        for page in pages {
            std::fs::write(work.join(page), TINY_PNG).unwrap();
        }
        work
    }

    #[test]
    fn work_directories_are_scanned_alongside_cbz_files() {
        let dir = temp_dir("work-dir-scan");
        write_cbz(&dir.join("画像作品.cbz"));
        let work = write_work_dir(&dir, "動画作品", "動画のタイトル", &["002.mp4", "001.jpg"]);
        // `ComicInfo.xml`を持たないフォルダ・隠しフォルダは作品として扱わない。
        std::fs::create_dir_all(dir.join("無関係なフォルダ")).unwrap();
        write_work_dir(&dir, ".書き出し途中", "途中", &["001.jpg"]);

        let mut entries = scan_dir_indexed(&dir).unwrap();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            entries.len(),
            2,
            "cbzと作品フォルダの2件だけが拾われること: {entries:?}"
        );
        let video = entries.iter().find(|e| e.path == work).unwrap();
        assert_eq!(video.title, "動画のタイトル");
        assert_eq!(video.page_count, 2);
        assert_eq!(video.kind, WorkKind::Illustration);
        assert_eq!(video.source_url.as_deref(), Some("https://example.com/動画作品"));

        let index = source_url_index(&dir).unwrap();
        assert_eq!(index.get("https://example.com/動画作品"), Some(&work));

        assert!(
            read_thumbnail(&work).is_ok(),
            "静止画ページからサムネイルが作られること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// `output_dir/<domain>/<作品>`という新しい保存構造([`crate::download`]
    /// 参照)と、旧バージョンの`output_dir`直下フラット配置が混在していても、
    /// 両方とも一覧に拾われること。
    #[test]
    fn works_inside_a_domain_subfolder_are_scanned_alongside_flat_top_level_works() {
        let dir = temp_dir("domain-subfolder-scan");
        write_cbz(&dir.join("トップレベル作品.cbz"));
        let domain_dir = dir.join("example.com");
        std::fs::create_dir_all(&domain_dir).unwrap();
        write_cbz(&domain_dir.join("ドメイン内作品.cbz"));

        let mut entries = scan_dir(&dir).unwrap();
        entries.sort_by(|a, b| a.path.cmp(&b.path));
        assert_eq!(
            entries.len(),
            2,
            "フラット配置とドメインサブフォルダ配置の両方が拾われること: {entries:?}"
        );
        assert!(entries.iter().any(|e| e.path == dir.join("トップレベル作品.cbz")));
        assert!(entries.iter().any(|e| e.path == domain_dir.join("ドメイン内作品.cbz")));

        std::fs::remove_dir_all(&dir).ok();
    }

    /// ユーザーが手動で作った整理用サブフォルダのように、ドメインサブ
    /// フォルダの1階層を超えてネストした場所にある作品も拾われること。
    #[test]
    fn works_inside_deeply_nested_subfolders_are_scanned() {
        let dir = temp_dir("deeply-nested-subfolder-scan");
        let nested_dir = dir.join("example.com").join("お気に入り").join("2024年");
        std::fs::create_dir_all(&nested_dir).unwrap();
        write_cbz(&nested_dir.join("ネスト内作品.cbz"));

        let entries = scan_dir(&dir).unwrap();
        assert_eq!(
            entries.len(),
            1,
            "深くネストしたサブフォルダ内の作品も拾われること: {entries:?}"
        );
        assert_eq!(entries[0].path, nested_dir.join("ネスト内作品.cbz"));

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn work_directory_pages_are_read_in_natural_order() {
        let dir = temp_dir("work-dir-pages");
        let work = write_work_dir(&dir, "作品", "作品", &["10.jpg", "2.mp4", "1.jpg"]);

        let info = comic_info(&work).unwrap();
        assert_eq!(info.title, "作品");
        assert_eq!(info.pages.len(), 3);
        let names: Vec<&str> = info.pages.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["1.jpg", "2.mp4", "10.jpg"]);
        assert!(info.pages[1].is_video, "自然順で2番目の2.mp4が動画と判定されること");

        let page0 = read_page(&work, 0).unwrap();
        assert_eq!(page0.file_name, "1.jpg");
        assert_eq!(page0.bytes, TINY_PNG);
        assert!(page0.dimensions.is_some());
        assert_eq!(read_page(&work, 2).unwrap().file_name, "10.jpg");
        assert!(read_page(&work, 3).is_err());

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn thumbnail_skips_leading_video_pages() {
        let dir = temp_dir("thumbnail-skip-video");
        let work = write_work_dir(&dir, "作品", "作品", &["001.mp4", "002.jpg"]);
        std::fs::write(work.join("001.mp4"), b"not an image").unwrap();

        let entry = read_entry(&work).unwrap();
        assert_eq!(
            entry.thumbnail.as_deref(),
            Some(TINY_PNG),
            "先頭の動画を飛ばして静止画を使うこと"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 作品フォルダ内の`ComicInfo.xml`をその場で書き換えても(フォルダ自体の
    /// mtimeは変わらない)、索引が古いメタデータのまま残らないこと。
    #[test]
    fn index_picks_up_in_place_edits_of_a_work_directory_comic_info() {
        let dir = temp_dir("work-dir-reindex");
        let work = write_work_dir(&dir, "作品", "旧タイトル", &["001.jpg"]);
        assert_eq!(scan_dir_indexed(&dir).unwrap()[0].title, "旧タイトル");

        std::fs::write(
            work.join("ComicInfo.xml"),
            "<?xml version=\"1.0\"?><ComicInfo><Title>新しいタイトル(長さも変わる)</Title></ComicInfo>",
        )
        .unwrap();
        assert_eq!(scan_dir_indexed(&dir).unwrap()[0].title, "新しいタイトル(長さも変わる)");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_page_locates_video_pages_instead_of_reading_them() {
        let dir = temp_dir("open-page");
        // 作品フォルダ: ページファイルそのものを指す。
        let work = write_work_dir(&dir, "作品", "作品", &["001.jpg", "002.mp4"]);
        std::fs::write(work.join("002.mp4"), b"0123456789").unwrap();
        match open_page(&work, 1).unwrap() {
            PageContent::Located(loc) => {
                assert_eq!(loc.file, work.join("002.mp4"));
                assert_eq!((loc.offset, loc.len), (0, 10));
            }
            other => panic!("動画ページは位置を返すはず: {other:?}"),
        }
        assert!(matches!(open_page(&work, 0).unwrap(), PageContent::Loaded(p) if p.bytes == TINY_PNG));

        // cbz: 無圧縮エントリのデータ部分を指し、その範囲がエントリの中身と一致する。
        let cbz_path = dir.join("作品.cbz");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&cbz_path).unwrap());
            let stored = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
            zip.start_file("001.jpg", stored).unwrap();
            zip.write_all(TINY_PNG).unwrap();
            zip.start_file("002.mp4", stored).unwrap();
            zip.write_all(b"video bytes").unwrap();
            zip.finish().unwrap();
        }
        let PageContent::Located(loc) = open_page(&cbz_path, 1).unwrap() else {
            panic!("無圧縮の動画エントリは位置を返すはず");
        };
        let raw = std::fs::read(&cbz_path).unwrap();
        assert_eq!(
            &raw[loc.offset as usize..(loc.offset + loc.len) as usize],
            b"video bytes"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn open_page_reads_compressed_video_entries_as_a_fallback() {
        let dir = temp_dir("open-page-deflated");
        let cbz_path = dir.join("作品.cbz");
        {
            let mut zip = zip::ZipWriter::new(std::fs::File::create(&cbz_path).unwrap());
            let deflated =
                zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
            zip.start_file("001.mp4", deflated).unwrap();
            zip.write_all(b"compressed video").unwrap();
            zip.finish().unwrap();
        }
        match open_page(&cbz_path, 0).unwrap() {
            PageContent::Loaded(page) => {
                assert!(page.is_video);
                assert_eq!(page.bytes, b"compressed video");
            }
            other => panic!("圧縮されたエントリは読み込んで返すはず: {other:?}"),
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn work_directory_entries_cannot_escape_the_folder() {
        let dir = Path::new("/lib/作品");
        assert!(WorkContainer::dir_entry_path(dir, "001.jpg").is_some());
        assert!(WorkContainer::dir_entry_path(dir, "../other.cbz").is_none());
        assert!(WorkContainer::dir_entry_path(dir, "..").is_none());
        assert!(WorkContainer::dir_entry_path(dir, "sub/001.jpg").is_none());
        assert!(WorkContainer::dir_entry_path(dir, "sub\\001.jpg").is_none());
        assert!(WorkContainer::dir_entry_path(dir, "").is_none());
    }

    /// 管理者向け一覧DB更新のプログレスバー表示の土台となるコールバックが、
    /// 時間のかかる工程(索引読み込み・一覧取得・stat・読み直し)を順に
    /// 報告することと、statの`total`が実際のcbz件数と一致することを検証する。
    #[test]
    fn scan_dir_indexed_with_progress_reports_each_phase() {
        let dir = temp_dir("scan-progress");
        for i in 0..3 {
            write_cbz(&dir.join(format!("作品{i}.cbz")));
        }

        let calls: std::sync::Mutex<Vec<ScanProgress>> = std::sync::Mutex::new(Vec::new());
        let entries = scan_dir_indexed_with_progress(&dir, |p| calls.lock().unwrap().push(p)).unwrap();
        assert_eq!(entries.len(), 3);

        let calls = calls.into_inner().unwrap();
        assert_eq!(calls[0], ScanProgress::LoadingIndex);
        assert_eq!(calls[1], ScanProgress::Listing);
        assert!(
            calls.contains(&ScanProgress::Checking { current: 3, total: 3 }),
            "statが全件分報告されること: {calls:?}"
        );
        // 並行して読むので、報告の届く順は件数の順とは限らない。
        let mut read: Vec<u64> = calls
            .iter()
            .filter_map(|p| match p {
                ScanProgress::Reading { current, total: 3 } => Some(*current),
                _ => None,
            })
            .collect();
        read.sort_unstable();
        assert_eq!(
            read,
            [0, 1, 2, 3],
            "初回は全件が読み直し対象で、1件ごとに全件完了まで報告されること: {calls:?}"
        );
        assert!(
            matches!(calls.last(), Some(ScanProgress::Reading { .. })),
            "読み直しが最後の工程であること: {calls:?}"
        );

        // 2回目は全件が索引にヒットするので、読み直し工程は報告されない。
        let calls: std::sync::Mutex<Vec<ScanProgress>> = std::sync::Mutex::new(Vec::new());
        scan_dir_indexed_with_progress(&dir, |p| calls.lock().unwrap().push(p)).unwrap();
        let calls = calls.into_inner().unwrap();
        assert!(
            !calls.iter().any(|p| matches!(p, ScanProgress::Reading { .. })),
            "{calls:?}"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 作者名・タグを持つ作品(cbz)を書き出す。
    fn write_tagged_work(dir: &Path, name: &str, title: &str, author: &str, tags: &[&str]) -> PathBuf {
        let work = crate::model::ScrapedWork {
            metadata: crate::model::WorkMetadata::new(title, format!("https://example.com/{name}"))
                .author(Some(author.to_string()))
                .tags(tags.iter().map(|t| String::from(*t)).collect()),
            pages: vec![crate::model::PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        let path = dir.join(format!("{name}.cbz"));
        crate::cbz::write_work(&path, work).unwrap();
        path
    }

    #[test]
    fn facets_count_works_per_tag_and_author_in_descending_order() {
        let dir = temp_dir("facets-counts");
        write_tagged_work(&dir, "a", "A", "作者X", &["b", "a"]);
        write_tagged_work(&dir, "b", "B", "作者Y", &["a"]);
        write_tagged_work(&dir, "c", "C", "作者Y", &["a", "c"]);
        scan_dir_indexed(&dir).unwrap();

        let facets = list_facets(&dir).unwrap();
        let pairs = |list: &[NameCount]| list.iter().map(|n| (n.name.clone(), n.count)).collect::<Vec<_>>();
        let owned = |list: &[(&str, u64)]| list.iter().map(|(n, c)| (String::from(*n), *c)).collect::<Vec<_>>();
        assert_eq!(
            pairs(&facets.tags),
            owned(&[("a", 3), ("b", 1), ("c", 1)]),
            "多い順、同数なら名前順"
        );
        assert_eq!(pairs(&facets.authors), owned(&[("作者Y", 2), ("作者X", 1)]));
        assert_eq!(facets.source_hosts.len(), 1);
        std::fs::remove_dir_all(&dir).ok();
    }

    fn titles_for(dir: &Path, query: IndexQuery) -> Vec<String> {
        query_dir_indexed(dir, &query)
            .unwrap()
            .1
            .into_iter()
            .map(|e| e.title)
            .collect()
    }

    fn search_titles(dir: &Path, text: &str) -> Vec<String> {
        titles_for(
            dir,
            IndexQuery {
                title: Some(text.to_string()),
                sort: IndexSortKey::Relevance,
                ..Default::default()
            },
        )
    }

    /// 全文検索の索引を用意し終えるまで待つ(初めての検索で裏で作り始める)。
    fn wait_search_ready(dir: &Path) {
        search_titles(dir, "x");
        assert!(
            search::wait_ready(&index_db(dir).unwrap()),
            "全文検索の索引を用意できること"
        );
    }

    #[test]
    fn full_text_search_finds_works_by_title_tags_and_author_and_follows_index_changes() {
        let dir = temp_dir("full-text-search");
        let root = temp_dir("full-text-search-root");
        search::set_test_root(Some(root.clone()));
        write_tagged_work(&dir, "a", "魔法少女まどか", "作者A", &["魔法", "アニメ"]);
        write_tagged_work(&dir, "b", "Magical Alpha", "Bob", &["fantasy"]);
        write_tagged_work(&dir, "c", "日常の話", "作者B", &["魔法少女"]);
        write_tagged_work(&dir, "d", "Other", "魔法使い", &[]);
        scan_dir_indexed(&dir).unwrap();
        wait_search_ready(&dir);

        assert_eq!(
            search_titles(&dir, "魔法少女"),
            vec!["魔法少女まどか", "日常の話"],
            "タイトルに一致した作品が、タグだけに一致した作品より先に並ぶこと"
        );
        assert_eq!(
            search_titles(&dir, "lpha"),
            vec!["Magical Alpha"],
            "英字も部分一致で探せること"
        );
        assert_eq!(
            search_titles(&dir, "ＡＬＰＨＡ"),
            vec!["Magical Alpha"],
            "全角・大文字でも探せること"
        );
        assert_eq!(
            search_titles(&dir, "magical　bob"),
            vec!["Magical Alpha"],
            "空白(全角も)で区切った語は、別々の項目に含まれていてもすべて含めば一致すること"
        );
        assert!(
            search_titles(&dir, "魔法 bob").is_empty(),
            "どれかの語を含まなければ一致しないこと"
        );
        let mut single = search_titles(&dir, "魔");
        single.sort();
        assert_eq!(
            single,
            vec!["Other", "日常の話", "魔法少女まどか"],
            "1文字でも探せること"
        );

        // 絞り込み・並び替え・ページングは全文検索の結果にも効くこと。
        assert_eq!(
            titles_for(
                &dir,
                IndexQuery {
                    title: Some("魔法".to_string()),
                    tags: vec!["アニメ".to_string()],
                    ..Default::default()
                }
            ),
            vec!["魔法少女まどか"]
        );
        let (total, entries) = query_dir_indexed(
            &dir,
            &IndexQuery {
                title: Some("魔".to_string()),
                order: SortOrder::Desc,
                offset: 1,
                limit: Some(1),
                ..Default::default()
            },
        )
        .unwrap();
        assert_eq!(total, 3);
        assert_eq!(entries[0].title, "日常の話", "タイトル降順の2件目");

        // フォルダ分けも全文検索の結果でまとめること。
        let groups = list_groups_indexed(
            &dir,
            &IndexQuery {
                title: Some("魔法少女".to_string()),
                ..Default::default()
            },
            &Grouping::Author,
        )
        .unwrap();
        assert_eq!(
            groups.iter().map(|g| g.key.as_str()).collect::<Vec<_>>(),
            vec!["作者A", "作者B"]
        );

        // 保存した作品・消した作品が、作り直さなくても検索結果に反映されること。
        let added = write_tagged_work(&dir, "e", "魔法の新作", "作者C", &[]);
        index_written_work(&added).unwrap();
        assert_eq!(search_titles(&dir, "の新作"), vec!["魔法の新作"]);
        std::fs::remove_file(dir.join("a.cbz")).unwrap();
        scan_dir_indexed(&dir).unwrap();
        assert_eq!(search_titles(&dir, "魔法少女"), vec!["日常の話"]);

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn a_work_trashed_during_a_scan_does_not_come_back() {
        let dir = temp_dir("trash-during-scan");
        let work = dir.join("a.cbz");
        write_cbz(&work);
        write_cbz(&dir.join("b.cbz"));
        let trash = dir.join(crate::trash::TRASH_DIR_NAME).join("id1");
        let entries = scan_dir_indexed_with_progress(&dir, |progress| {
            // 読み直しがすべて済み、まとめて索引に書く前。
            if let ScanProgress::Reading { current, total } = progress
                && current == total
            {
                crate::trash::move_to_trash(&work, &trash).unwrap();
                unindex_work(&work).unwrap();
            }
        })
        .unwrap();
        let names = |entries: Vec<WorkEntry>| -> Vec<PathBuf> { entries.into_iter().map(|e| e.path).collect() };
        assert_eq!(names(entries), [dir.join("b.cbz")]);
        let (total, listed) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert_eq!((total, names(listed)), (1, vec![dir.join("b.cbz")]));
        assert!(!thumbnail_cache_path(&work).unwrap().exists());
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn unindexed_works_disappear_from_every_index_and_full_text_search() {
        let dir = temp_dir("unindex");
        let root = temp_dir("unindex-root");
        search::set_test_root(Some(root.clone()));
        let sub = dir.join("site");
        std::fs::create_dir(&sub).unwrap();
        let work = write_tagged_work(&sub, "a", "魔法の本", "作者", &[]);
        write_tagged_work(&sub, "b", "日常の本", "作者", &[]);
        for dir in [&dir, &sub] {
            scan_dir_indexed(dir).unwrap();
            wait_search_ready(dir);
            assert_eq!(search_titles(dir, "魔法"), vec!["魔法の本"]);
        }
        let cache = thumbnail_cache_path(&work).unwrap();
        std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
        std::fs::write(&cache, b"thumb").unwrap();

        std::fs::remove_file(&work).unwrap();
        unindex_work(&work).unwrap();
        for dir in [&dir, &sub] {
            assert!(search_titles(dir, "魔法").is_empty());
            assert_eq!(titles_for(dir, IndexQuery::default()), vec!["日常の本"]);
        }
        assert!(!cache.exists());
        unindex_work(&work).unwrap();

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn full_text_search_follows_a_renamed_folder() {
        let dir = temp_dir("search-renamed-folder");
        let root = temp_dir("search-renamed-folder-root");
        search::set_test_root(Some(root.clone()));
        let (from, to) = (dir.join("F"), dir.join("G"));
        for sub in [&from, &dir.join("F2")] {
            std::fs::create_dir_all(sub).unwrap();
            write_tagged_work(sub, "a", "魔法の本", "作者", &[]);
        }
        scan_dir_indexed(&dir).unwrap();
        // 改名するフォルダ自体の索引も、一緒に動いて使い続けられること。
        scan_dir_indexed(&from).unwrap();
        wait_search_ready(&dir);
        let found = || {
            let query = IndexQuery {
                title: Some("魔法".to_string()),
                ..Default::default()
            };
            let (_, entries) = query_dir_indexed(&dir, &query).unwrap();
            let mut paths: Vec<PathBuf> = entries.into_iter().map(|entry| entry.path).collect();
            paths.sort();
            paths
        };
        for (from, to, added) in [(&from, &to, "b"), (&to, &from, "c"), (&from, &to, "d")] {
            crate::user_folder::rename_folder(from, to).unwrap();
            rename_indexed_folder(from, to).unwrap();
            let mut expected = vec![dir.join("F2").join("a.cbz"), to.join("a.cbz")];
            expected.sort();
            assert_eq!(found(), expected);
            write_tagged_work(to, added, "日常の本", "作者", &[]);
            assert_eq!(index_work(&to.join(format!("{added}.cbz"))).unwrap(), 2);
        }
        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn full_text_search_index_is_rebuilt_when_the_index_db_is_recreated() {
        let dir = temp_dir("full-text-search-rebuild");
        let root = temp_dir("full-text-search-rebuild-root");
        search::set_test_root(Some(root.clone()));
        write_tagged_work(&dir, "a", "最初の作品", "作者", &[]);
        scan_dir_indexed(&dir).unwrap();
        wait_search_ready(&dir);
        assert_eq!(search_titles(&dir, "最初"), vec!["最初の作品"]);

        // 索引DBを消して作り直すと変更番号が0から振り直される。全文検索の索引に
        // 残った古い作品が出続けないよう、作り直されること。
        std::fs::remove_file(dir.join("a.cbz")).unwrap();
        write_tagged_work(&dir, "b", "次の作品", "作者", &[]);
        for suffix in ["", "-wal", "-shm"] {
            std::fs::remove_file(dir.join(format!("{INDEX_DB_FILE_NAME}{suffix}"))).ok();
        }
        scan_dir_indexed(&dir).unwrap();
        wait_search_ready(&dir);
        assert!(search_titles(&dir, "最初").is_empty());
        assert_eq!(search_titles(&dir, "次の"), vec!["次の作品"]);

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// 検索語の書き方([`query_syntax`])の確認用の作品。
    fn write_syntax_works(dir: &Path) {
        write_tagged_work(dir, "a", "魔法少女まどか", "作者A", &["魔法", "アニメ"]);
        write_tagged_work(dir, "b", "Magical Alpha", "Bob", &["fantasy", "R-18"]);
        write_tagged_work(dir, "c", "日常の話", "作者B", &["魔法少女"]);
        write_tagged_work(dir, "d", "Other", "魔法使い", &[]);
        write_tagged_work(dir, "e", "Re:ゼロ", "作者C", &["フルカラー版"]);
        scan_dir_indexed(dir).unwrap();
    }

    /// 全文検索でもSQLの部分一致でも、同じ書き方で同じ作品が見つかること。
    fn assert_query_syntax(dir: &Path) {
        let sorted = |text: &str| {
            let mut titles = search_titles(dir, text);
            titles.sort();
            titles
        };
        assert_eq!(sorted("title:魔法"), vec!["魔法少女まどか"], "タイトルだけを探す");
        assert_eq!(sorted("tag:魔法"), vec!["日常の話", "魔法少女まどか"], "タグは部分一致");
        assert_eq!(sorted("タグ:=魔法"), vec!["魔法少女まどか"], "= はタグ全体と一致");
        assert_eq!(sorted("author:魔法"), vec!["Other"]);
        assert_eq!(sorted("creator：魔法"), vec!["Other"], "別名・全角のコロンも使える");
        assert_eq!(sorted("魔法 -tag:アニメ"), vec!["Other", "日常の話"], "- で除く");
        assert_eq!(
            sorted("-tag:r-18"),
            vec!["Other", "Re:ゼロ", "日常の話", "魔法少女まどか"],
            "除く語だけなら全作品から除く"
        );
        assert_eq!(sorted("-作者:作者"), vec!["Magical Alpha", "Other"]);
        assert_eq!(sorted("Re:ゼロ"), vec!["Re:ゼロ"], "知らない項目名は語の一部");
        assert_eq!(sorted(r#"tag:"フルカラー版""#), vec!["Re:ゼロ"]);
        assert_eq!(
            titles_for(
                dir,
                IndexQuery {
                    tags: vec!["アニメ".to_string()],
                    ..Default::default()
                }
            ),
            vec!["魔法少女まどか"],
            "以前のタグの絞り込み(API の tags)も tag: と同じに扱う"
        );
    }

    /// `has:`・`is:`の確認用の作品。どれもタイトルに「作品」を含む(全文検索の語と
    /// 組み合わせるため)。
    fn write_flag_works(dir: &Path) {
        let cbz = |name: &str, metadata: crate::model::WorkMetadata| {
            let work = crate::model::ScrapedWork {
                metadata,
                pages: vec![crate::model::PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
            };
            crate::cbz::write_work(&dir.join(format!("{name}.cbz")), work).unwrap();
        };
        let meta =
            |title: &str, name: &str| crate::model::WorkMetadata::new(title, format!("https://example.com/{name}"));
        cbz(
            "a",
            meta("概要とリンクの作品", "a")
                .description(Some("あらすじ".to_string()))
                .links(vec!["https://mega.nz/file/abc".to_string()]),
        );
        cbz(
            "b",
            meta("イラスト作品", "b")
                .kind(WorkKind::Illustration)
                .description(Some("  ".to_string())),
        );
        cbz("d", meta("動画種別の作品", "d").kind(WorkKind::Video));
        write_work_dir(dir, "c", "動画を含む作品", &["001.jpg", "002.mp4"]);
        scan_dir_indexed(dir).unwrap();
    }

    /// 全文検索でもSQLでも、`has:`・`is:`で同じ作品に絞れること。
    fn assert_query_flags(dir: &Path, prefix: &str) {
        let sorted = |text: &str| {
            let mut titles = search_titles(dir, &format!("{prefix}{text}"));
            titles.sort();
            titles
        };
        assert_eq!(sorted("has:video"), vec!["動画を含む作品"], "作品フォルダは動画を含む");
        assert_eq!(
            sorted("-has:動画"),
            vec!["イラスト作品", "動画種別の作品", "概要とリンクの作品"]
        );
        assert_eq!(
            sorted("has:概要"),
            vec!["概要とリンクの作品"],
            "空白だけの概要文は無いものとする"
        );
        assert_eq!(sorted("has:link"), vec!["概要とリンクの作品"]);
        assert_eq!(
            sorted("is:illustration"),
            vec!["イラスト作品", "動画を含む作品"],
            "種別で絞る"
        );
        assert_eq!(sorted("is:動画"), vec!["動画種別の作品"]);
        assert_eq!(
            sorted("is:イラスト -has:video"),
            vec!["イラスト作品"],
            "組み合わせられる"
        );
    }

    #[test]
    fn has_and_is_filter_by_the_state_of_works() {
        let dir = temp_dir("search-flags");
        write_flag_works(&dir);
        assert_query_flags(&dir, "");
        assert_query_flags(&dir, "作品 ");

        let root = temp_dir("search-flags-root");
        search::set_test_root(Some(root.clone()));
        wait_search_ready(&dir);
        assert_query_flags(&dir, "作品 ");

        // 外部リンクを読み取っていない行(列を足す前の索引)も、has:link で補って探せること。
        index_runtime()
            .block_on(
                index_db(&dir)
                    .unwrap()
                    .writer
                    .execute_unprepared("UPDATE entries SET external_links = NULL"),
            )
            .unwrap();
        index_db(&dir).unwrap().mark_changed();
        assert_eq!(search_titles(&dir, "作品 has:link"), vec!["概要とリンクの作品"]);
        assert_eq!(search_titles(&dir, "has:link"), vec!["概要とリンクの作品"]);

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// シリーズ`series`の作品を`dir`に保存する。
    fn write_volume(dir: &Path, title: &str, series: Option<&str>, number: Option<&str>) -> PathBuf {
        let work = crate::model::ScrapedWork {
            metadata: crate::model::WorkMetadata::new(title, "")
                .series(series.map(str::to_string), number.map(str::to_string)),
            pages: vec![crate::model::PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        let path = dir.join(format!("{title}.cbz"));
        crate::cbz::write_work(&path, work).unwrap();
        path
    }

    fn volume_titles(dir: &Path, series: &str) -> Vec<String> {
        let works = series_works_indexed(dir, series).unwrap();
        works.into_iter().map(|work| work.title).collect()
    }

    fn series_counts(dir: &Path) -> Vec<(String, usize)> {
        let series = list_series_indexed(dir).unwrap();
        series.into_iter().map(|s| (s.name, s.count)).collect()
    }

    fn execute(dir: &Path, sql: &str) {
        let index = index_db(dir).unwrap();
        index_runtime().block_on(index.writer.execute_unprepared(sql)).unwrap();
        index.mark_changed();
    }

    #[test]
    fn works_are_listed_by_series_in_volume_order() {
        let dir = temp_dir("series-order");
        for (title, number) in [
            ("a", None),
            ("b", Some("10")),
            ("c", Some("2")),
            ("d", Some("3.5")),
            ("e", Some("１")),
            ("f", Some("1001")),
        ] {
            write_volume(&dir, title, Some("連載10"), number);
        }
        for (title, number) in [("x", "下"), ("y", "中巻"), ("z", "上")] {
            write_volume(&dir, title, Some("連載2"), Some(number));
        }
        write_volume(&dir, "単発", None, None);

        let counts = [("連載2".to_string(), 3), ("連載10".to_string(), 6)];
        assert_eq!(series_counts(&dir), counts);
        assert_eq!(volume_titles(&dir, " 連載10 "), ["e", "c", "d", "b", "f", "a"]);
        assert_eq!(volume_titles(&dir, "連載2"), ["z", "y", "x"]);
        assert_eq!(
            volume_titles(&dir, ""),
            Vec::<String>::new(),
            "シリーズの無い作品は返さない"
        );
        let first = &list_series_indexed(&dir).unwrap()[1];
        assert_eq!((&first.cover, first.cover_page_count), (&dir.join("e.cbz"), 1));
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn rows_without_series_are_filled_on_demand() {
        let dir = temp_dir("series-fill");
        write_volume(&dir, "a", Some("連載"), Some("1"));
        write_volume(&dir, "単発", None, None);
        scan_dir_indexed(&dir).unwrap();
        execute(&dir, "UPDATE entries SET series = NULL, series_number = NULL");

        assert_eq!(series_counts(&dir), [("連載".to_string(), 1)]);
        let works = series_works_indexed(&dir, "連載").unwrap();
        assert_eq!(works[0].series_number.as_deref(), Some("1"));
        let (_, all) = query_dir_indexed(&dir, &IndexQuery::default()).unwrap();
        assert!(all.iter().all(|work| work.series.is_some()), "次からは読まない");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn an_index_without_the_series_columns_is_upgraded() {
        let dir = temp_dir("series-upgrade");
        write_volume(&dir, "a", Some("連載"), Some("1"));
        scan_dir_indexed(&dir).unwrap();
        for column in ["series", "series_number"] {
            execute(&dir, &format!("ALTER TABLE entries DROP COLUMN {column}"));
        }
        index_runtime().block_on(open_index_db(&dir)).unwrap();
        assert_eq!(series_counts(&dir), [("連載".to_string(), 1)]);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn setting_a_series_updates_the_index() {
        let dir = temp_dir("series-set");
        let staging = temp_dir("series-set-staging");
        let a = write_volume(&dir, "a", None, None);
        let b = write_volume(&dir, "b", Some("連載"), Some("1"));
        assert_eq!(series_counts(&dir), [("連載".to_string(), 1)]);

        // 大きさも更新日時も変わらない書き換えも、一覧に出る。
        let set = |work: &Path, number| {
            let series = Series::new("連載", Some(number));
            crate::series::set_series(work, series.as_ref(), &staging).unwrap();
        };
        set(&a, "1");
        set(&b, "2");
        assert_eq!(volume_titles(&dir, "連載"), ["a", "b"]);
        set(&a, "3");
        assert_eq!(volume_titles(&dir, "連載"), ["b", "a"]);

        crate::series::set_series(&a, None, &staging).unwrap();
        assert_eq!(volume_titles(&dir, "連載"), ["b"]);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&staging).ok();
    }

    /// `source:`は取得元URLの部分一致、`source:=`はホスト名との一致で、全文検索でも
    /// SQLでも同じ作品に絞れること。
    #[test]
    fn source_filters_by_the_source_url() {
        let dir = temp_dir("search-source");
        for (name, title, url) in [
            ("a", "作品A", "https://www.example.com/works/1"),
            ("b", "作品B", "https://creators.example/alpha/user/1"),
            ("c", "作品C", "https://sub.example.com:8080/x"),
        ] {
            let work = crate::model::ScrapedWork {
                metadata: crate::model::WorkMetadata::new(title, url),
                pages: vec![crate::model::PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
            };
            crate::cbz::write_work(&dir.join(format!("{name}.cbz")), work).unwrap();
        }
        scan_dir_indexed(&dir).unwrap();
        let check = |prefix: &str| {
            let sorted = |text: &str| {
                let mut titles = search_titles(&dir, &format!("{prefix}{text}"));
                titles.sort();
                titles
            };
            assert_eq!(sorted("source:example.com"), vec!["作品A", "作品C"]);
            assert_eq!(sorted("サイト:ALPHA/user"), vec!["作品B"], "URLのパスでも探せる");
            assert_eq!(
                sorted("source:=example.com"),
                vec!["作品A"],
                "= はホスト名と一致(www. は除く)"
            );
            assert_eq!(sorted("site:=sub.example.com"), vec!["作品C"], "ポート番号は除く");
            assert_eq!(sorted("-取得元:creators"), vec!["作品A", "作品C"]);
            assert_eq!(
                sorted("example"),
                Vec::<String>::new(),
                "何も付けない語では取得元を探さない"
            );
        };
        check("");
        check("作品 ");

        let root = temp_dir("search-source-root");
        search::set_test_root(Some(root.clone()));
        wait_search_ready(&dir);
        check("作品 ");
        check("");

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    /// 索引の形(フィールド)を変えた後でも、以前の形の索引を作り直して使えること。
    #[test]
    fn full_text_search_index_with_an_old_schema_is_recreated() {
        let dir = temp_dir("full-text-search-old-schema");
        let root = temp_dir("full-text-search-old-schema-root");
        search::set_test_root(Some(root.clone()));
        write_tagged_work(&dir, "a", "魔法少女まどか", "作者A", &[]);
        scan_dir_indexed(&dir).unwrap();
        let mut old = tantivy::schema::Schema::builder();
        old.add_text_field("file_name", tantivy::schema::STRING);
        old.add_text_field("title", tantivy::schema::TEXT);
        search::create_with_old_schema(&index_db(&dir).unwrap(), old.build());

        wait_search_ready(&dir);
        assert_eq!(search_titles(&dir, "作品 魔法"), Vec::<String>::new());
        assert_eq!(search_titles(&dir, "魔法 -has:video"), vec!["魔法少女まどか"]);

        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn full_text_search_understands_the_query_syntax() {
        let dir = temp_dir("full-text-search-syntax");
        let root = temp_dir("full-text-search-syntax-root");
        search::set_test_root(Some(root.clone()));
        write_syntax_works(&dir);
        wait_search_ready(&dir);
        assert_query_syntax(&dir);
        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }

    #[test]
    fn without_a_search_index_the_query_syntax_is_matched_by_substrings() {
        let dir = temp_dir("search-fallback");
        write_syntax_works(&dir);
        assert_query_syntax(&dir);
        assert_eq!(search_titles(&dir, "法少"), vec!["日常の話", "魔法少女まどか"]);
        assert_eq!(
            search_titles(&dir, "100%"),
            Vec::<String>::new(),
            "% は LIKE のワイルドカードとして扱わない"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 題名はすべて「作品N」(Nは1〜8)。
    fn write_folder_works(dir: &Path) {
        for (folder, author, n) in [
            ("自炊/作者A", "作者A", 1),
            ("自炊", "作者B", 2),
            ("自炊2", "作者A", 3),
            ("100%", "作者A", 4),
            ("100x", "作者A", 5),
            ("a_b", "作者A", 6),
            ("axb", "作者A", 7),
            ("", "作者A", 8),
        ] {
            let parent = folder
                .split('/')
                .filter(|s| !s.is_empty())
                .fold(dir.to_path_buf(), |p, s| p.join(s));
            std::fs::create_dir_all(&parent).unwrap();
            write_tagged_work(&parent, &n.to_string(), &format!("作品{n}"), author, &[]);
        }
        scan_dir_indexed(dir).unwrap();
    }

    fn assert_folders(dir: &Path, text: Option<&str>) {
        for (folder, expected) in [
            ("自炊", vec!["作品1", "作品2"]),
            ("自炊2", vec!["作品3"]),
            ("100%", vec!["作品4"]),
            ("a_b", vec!["作品6"]),
            ("自", vec![]),
            ("無い", vec![]),
        ] {
            let query = IndexQuery {
                title: text.map(str::to_string),
                folder: Some(folder.to_string()),
                ..Default::default()
            };
            assert_eq!(titles_for(dir, query.clone()), expected, "{folder}");
            assert_eq!(
                query_paths_indexed(dir, &query).unwrap().len(),
                expected.len(),
                "{folder}"
            );
            let groups = list_groups_indexed(dir, &query, &Grouping::Author).unwrap();
            assert_eq!(
                groups.iter().map(|g| g.count).sum::<usize>(),
                expected.len(),
                "{folder}"
            );
        }
        let in_folder = |group: Option<&str>, offset, limit| {
            let query = IndexQuery {
                title: text.map(str::to_string),
                folder: Some("自炊".to_string()),
                group: group.map(|key| GroupFilter {
                    grouping: Grouping::Author,
                    key: key.to_string(),
                }),
                offset,
                limit,
                ..Default::default()
            };
            let (total, entries) = query_dir_indexed(dir, &query).unwrap();
            (total, entries.into_iter().map(|e| e.title).collect::<Vec<_>>())
        };
        assert_eq!(in_folder(None, 1, Some(1)), (2, vec!["作品2".to_string()]));
        assert_eq!(in_folder(Some("作者A"), 0, None), (1, vec!["作品1".to_string()]));
    }

    #[test]
    fn a_folder_narrows_the_list() {
        let dir = temp_dir("folder-filter");
        write_folder_works(&dir);
        assert_folders(&dir, None);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_folder_narrows_a_search() {
        let dir = temp_dir("folder-filter-search");
        write_folder_works(&dir);
        // 全文検索の索引が無ければ、SQLの部分一致で探す。
        assert_folders(&dir, Some("作品"));
        let root = temp_dir("folder-filter-search-root");
        search::set_test_root(Some(root.clone()));
        wait_search_ready(&dir);
        assert_folders(&dir, Some("作品"));
        search::set_test_root(None);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&root).ok();
    }
}
