//! 収集済みのページとメタデータを書き出す。漫画は cbz (画像入り zip)、
//! イラスト・動画と、動画を含む作品は同じ構成をzipにしない作品フォルダにする
//! (選び方は[`ScrapedWork::saves_as_folder`]、形式の違いは[`crate::library`]の
//! モジュールドキュメント参照)。
//! ページ以外の添付ファイル(rar・zip・mp3等)はどちらにも入れず、作品の隣の
//! `<作品名>.files/`([`files_dir_for`])へ置く。

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use crate::model::{PageData, PageImage, ScrapedWork};
use crate::series::Series;
use anyhow::Context;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

/// `stem`(拡張子を含まない名前)の作品を書き出す際のファイル名/フォルダ名。
/// 作品フォルダにするもの([`ScrapedWork::saves_as_folder`])は`stem`そのまま、
/// それ以外は`stem.cbz`。
///
/// ライブラリの索引はファイル名が`.cbz`で終わるかでcbzと作品フォルダを
/// 区別することがある([`crate::library::IndexQuery::exclude_video_folders`])ため、フォルダ名が
/// `.cbz`で終わる場合は末尾に`_`を足す。
pub fn output_name(stem: &str, work: &ScrapedWork) -> String {
    output_name_for(stem, work.saves_as_folder())
}

/// [`output_name`]の、作品フォルダにするか(`folder`)を直接指定する版。
pub(crate) fn output_name_for(stem: &str, folder: bool) -> String {
    if folder {
        if stem.to_ascii_lowercase().ends_with(".cbz") {
            format!("{stem}_")
        } else {
            stem.to_string()
        }
    } else {
        format!("{stem}.cbz")
    }
}

/// 作品(`作品名.cbz`・作品フォルダ`作品名/`)に付随するファイルの置き場所
/// (`作品名.files/`)。作品のページ以外の添付ファイルと、外部リンクから
/// ダウンロードしたファイルを置く。`ComicInfo.xml`を持たないフォルダなので、
/// ライブラリの走査では作品として扱われない。
pub fn files_dir_for(work_path: &Path) -> PathBuf {
    files_dir_of(work_path, work_path.is_dir())
}

/// [`files_dir_for`]の、作品フォルダか(`is_folder`)を直接指定する版(作品がまだ・もう
/// そこに無いとき用)。
pub fn files_dir_of(work_path: &Path, is_folder: bool) -> PathBuf {
    let parent = work_path.parent().unwrap_or(Path::new("."));
    let name = work_path.file_name().and_then(|n| n.to_str()).unwrap_or("work");
    let stem = if is_folder {
        name
    } else {
        name.strip_suffix(".cbz").unwrap_or(name)
    };
    parent.join(format!("{stem}.files"))
}

/// 作品を`output_path`へ書き出す。作品フォルダにするもの
/// ([`ScrapedWork::saves_as_folder`])は[`write_work_dir`]、それ以外は[`write_cbz`]。`output_path`は[`output_name`]で決めたもの。
///
/// ページ以外の添付ファイル([`ScrapedWork::take_attachments`])は、先に
/// [`files_dir_for`]へ移しておき、作品の書き出しに失敗したら取り除く(作品が
/// あれば添付ファイルも揃っている状態にするため)。
pub fn write_work(output_path: &Path, work: ScrapedWork) -> anyhow::Result<()> {
    write_work_in(output_path, work, None)
}

/// [`write_work`]の、書き出し途中の一時ファイル/フォルダを`staging_dir`
/// ([`crate::staging::StagingDir`]の作業フォルダ)に作る版(`None`なら
/// `output_path`の隣に作る)。異常終了で書き出し途中のものが残っても、作品の
/// 保存先フォルダには散らばらない。
///
/// `output_path`か、同じ名前のもう一方の形式の作品が既にあれば、上書きせずに失敗する。名前を決めてから書き終わるまでの
/// 間に、同じ名前の作品がゴミ箱から復元されることがあるため。
pub fn write_work_in(output_path: &Path, work: ScrapedWork, staging_dir: Option<&Path>) -> anyhow::Result<()> {
    write_work_with(output_path, work, staging_dir, &place_new)
}

/// [`write_work_in`]の、置く直前に`is_rejected`を確かめる版。`true`なら何も置かず、先に
/// 置いた添付ファイルと書きかけを消して`false`を返す。`is_rejected`は作品の書き換えの
/// ロック([`lock_works`](crate::page_edit::lock_works))を取ったまま呼ぶので、確かめた後に
/// 作品がゴミ箱へ移されることはない(移す側も同じロックを取る)。
pub(crate) fn write_work_unless(
    output_path: &Path,
    work: ScrapedWork,
    staging_dir: Option<&Path>,
    is_rejected: &dyn Fn() -> bool,
) -> anyhow::Result<bool> {
    let place = |from: &Path, to: &Path| {
        let _lock = crate::page_edit::lock_works();
        if is_rejected() {
            return Err(std::io::Error::other(Rejected));
        }
        place_vacant(from, to)
    };
    match write_work_with(output_path, work, staging_dir, &place) {
        Ok(()) => Ok(true),
        Err(e) if e.downcast_ref::<std::io::Error>().is_some_and(is_rejection) => Ok(false),
        Err(e) => Err(e),
    }
}

/// [`write_work_unless`]が置くのをやめたことを表すエラー。
#[derive(Debug)]
struct Rejected;

impl std::fmt::Display for Rejected {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("作品を置くのをやめました")
    }
}

impl std::error::Error for Rejected {}

fn is_rejection(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|inner| inner.is::<Rejected>())
}

/// [`write_work_in`]の、既にあるcbzを上書きする版。保存先のファイルを直接指定するCLI
/// (`-o`と`--force`)用。作品フォルダは上書きせずに失敗する。
pub fn overwrite_work_in(output_path: &Path, work: ScrapedWork, staging_dir: Option<&Path>) -> anyhow::Result<()> {
    write_work_with(output_path, work, staging_dir, &replace_existing)
}

fn write_work_with(
    output_path: &Path,
    mut work: ScrapedWork,
    staging_dir: Option<&Path>,
    place: Place,
) -> anyhow::Result<()> {
    let files_dir = files_dir_for(output_path);
    let placed = place_attachments(&files_dir, work.take_attachments())?;
    let written = if work.saves_as_folder() {
        write_work_dir_in(output_path, work, staging_dir, place)
    } else {
        write_cbz_in(output_path, &work, staging_dir, place)
    };
    if written.is_err() {
        remove_placed(&files_dir, &placed);
    }
    written
}

/// 添付ファイルを`dir`へ元のファイル名で置き、置いたパスを返す(同じ名前が既に
/// あれば`name (2).ext`のように番号を付ける)。途中で失敗したら、置いた分を
/// 取り除いてから失敗を返す。
pub(crate) fn place_attachments(dir: &Path, attachments: Vec<PageImage>) -> anyhow::Result<Vec<PathBuf>> {
    let mut placed = Vec::with_capacity(attachments.len());
    for attachment in attachments {
        let result = std::fs::create_dir_all(dir)
            .map_err(anyhow::Error::from)
            .and_then(|()| {
                let path = crate::debrid::unique_path(dir, &crate::download::sanitize_filename(&attachment.file_name));
                place_file(attachment.data, &path)?;
                Ok(path)
            });
        match result {
            Ok(path) => placed.push(path),
            Err(e) => {
                remove_placed(dir, &placed);
                return Err(e.context(format!("添付ファイルを保存できません: {}", attachment.file_name)));
            }
        }
    }
    Ok(placed)
}

/// `data`を`dest`に置く。一時ファイル上のものは、可能ならコピーせず移動する。
/// 書きかけのファイルを`dest`に残さないよう、同じフォルダの一時ファイル
/// (`.`始まり)に書き切ってから名前を変える。
///
/// `dest`は呼び出し側が[`crate::debrid::unique_path`]で空いている名前に決めて
/// いるので、`persist_noclobber`ではなく`persist`(`rename`)で置く。
/// `persist_noclobber`は`renameat2(RENAME_NOREPLACE)`かハードリンクを使い、
/// WSLのWindowsドライブ(9p/drvfs)等ではどちらも使えず必ず失敗するため。
fn place_file(data: PageData, dest: &Path) -> anyhow::Result<()> {
    let dir = dest.parent().unwrap_or(Path::new("."));
    let tmp = match data {
        PageData::File(tmp) => match tmp.persist(dest) {
            Ok(()) => return Ok(()),
            // 別ファイルシステム間などで移動できなければコピーする
            // (`e.path`は破棄時に削除される)。
            Err(e) => {
                let copy = tempfile::NamedTempFile::new_in(dir)?;
                std::fs::copy(&e.path, copy.path())?;
                copy
            }
        },
        PageData::Memory(bytes) => {
            let mut copy = tempfile::NamedTempFile::new_in(dir)?;
            copy.write_all(&bytes)?;
            copy
        }
    };
    tmp.persist(dest).map_err(|e| e.error)?;
    Ok(())
}

/// [`place_attachments`]で置いたファイルを取り除く(空になった`dir`も消す。外部
/// リンクからダウンロードしたファイル等が残っていれば`dir`はそのまま)。
pub(crate) fn remove_placed(dir: &Path, placed: &[PathBuf]) {
    for path in placed {
        let _ = std::fs::remove_file(path);
    }
    let _ = std::fs::remove_dir(dir);
}

/// 作品フォルダとして書き出す。[`write_cbz`]と同じく、同じ親フォルダ内の
/// 一時フォルダ(`.`始まりなのでライブラリの走査では無視される)に書き切って
/// から`rename`するため、途中で失敗しても`output_path`には何も残らない。
///
/// 一時ファイル上のページ(動画)は、可能ならコピーせず移動する(数GBの
/// 動画を複製しないため)。一時ファイルが別のファイルシステムにあり移動
/// できない場合だけコピーする。
pub fn write_work_dir(output_path: &Path, work: ScrapedWork) -> anyhow::Result<()> {
    write_work_dir_in(output_path, work, None, &place_new)
}

fn write_work_dir_in(
    output_path: &Path,
    work: ScrapedWork,
    staging_dir: Option<&Path>,
    place: Place,
) -> anyhow::Result<()> {
    let parent = output_path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(parent)?;
    if output_path.exists() {
        anyhow::bail!("書き出し先が既に存在します: {}", output_path.display());
    }

    let tmp_dir = staging_dir.map_or_else(|| tmp_dir_for(output_path), staged_path);
    if let Err(e) = write_work_dir_into(&tmp_dir, work) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }
    if let Err(e) = move_into_place(&tmp_dir, output_path, staging_dir.is_some(), place) {
        let _ = std::fs::remove_dir_all(&tmp_dir);
        return Err(e);
    }
    Ok(())
}

fn write_work_dir_into(tmp_dir: &Path, work: ScrapedWork) -> anyhow::Result<()> {
    std::fs::create_dir(tmp_dir)?;
    std::fs::write(tmp_dir.join("ComicInfo.xml"), comic_info_xml(&work)?)?;

    let index_width = page_index_width(&work);
    for page in work.pages {
        let dest = tmp_dir.join(page_entry_name(page.index, &page.file_name, index_width));
        match page.data {
            PageData::Memory(bytes) => std::fs::write(&dest, bytes)?,
            PageData::File(tmp) => {
                if let Err(e) = tmp.persist(&dest) {
                    // 別ファイルシステム間などで移動できなければコピーする
                    // (`e.path`は破棄時に削除される)。
                    std::fs::copy(&e.path, &dest)?;
                }
            }
        }
    }
    Ok(())
}

/// 作品フォルダ用の一時フォルダ名(`output_path`と同じ親に置く。`rename`を
/// 同じファイルシステム内で完結させるため)。
fn tmp_dir_for(output_path: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = output_path.file_name().and_then(|s| s.to_str()).unwrap_or("output");
    output_path.with_file_name(format!(".{file_name}.{}.{n}.tmp", std::process::id()))
}

/// 作業フォルダ`staging_dir`内の、この呼び出し専用の一時パス。
fn staged_path(staging_dir: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    staging_dir.join(format!("write-{n}.tmp"))
}

/// 書き切ったものの名前を、最終的な名前に変える処理([`move_into_place`]に渡す)。
type Place<'a> = &'a dyn Fn(&Path, &Path) -> std::io::Result<()>;

/// 既にあるcbzを差し替える。
fn replace_existing(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::rename(from, to)
}

/// 新しい作品を置く。確認と名前の変更の間に復元などが割り込んで上書きしないよう、
/// [`lock_works`](crate::page_edit::lock_works)を取って行う。
fn place_new(from: &Path, to: &Path) -> std::io::Result<()> {
    let _lock = crate::page_edit::lock_works();
    place_vacant(from, to)
}

/// [`place_new`]のうち、ロックを取った後の処理。
fn place_vacant(from: &Path, to: &Path) -> std::io::Result<()> {
    ensure_name_free(to, from.is_dir())?;
    std::fs::rename(from, to)
}

/// 作品`path`(作品フォルダなら`is_folder`)を新しく置けなければエラー。`作品.cbz`と
/// フォルダ`作品`が並ぶと付随するファイル([`files_dir_for`])を共有してしまうため、同じ名前の
/// もう一方の形式があるときも置かない。
///
/// `作品.files`は、これから置く作品の添付ファイルが先に入っていることがあるため見ない。
pub(crate) fn ensure_name_free(path: &Path, is_folder: bool) -> std::io::Result<()> {
    ensure_vacant(path)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
    let other_form = if is_folder {
        Some(format!("{name}.cbz"))
    } else {
        name.strip_suffix(".cbz").map(str::to_string)
    };
    match other_form {
        Some(name) if !name.is_empty() => ensure_vacant(&path.with_file_name(name)),
        _ => Ok(()),
    }
}

/// 書き切った一時ファイル/一時フォルダ`tmp`を、`place`で`output_path`へ移す。
///
/// `staged`(`tmp`が作業フォルダにある)で、作業フォルダが`output_path`と
/// 別のファイルシステムにあり移動できない場合は、`output_path`の隣の一時名へ
/// コピーしてから移す(コピー途中で失敗しても`output_path`には何も残らない)。
/// 一時フォルダは作品フォルダ(直下にファイルだけを持つ)であること。
fn move_into_place(tmp: &Path, output_path: &Path, staged: bool, place: Place) -> anyhow::Result<()> {
    let Err(e) = place(tmp, output_path) else {
        return Ok(());
    };
    if !staged || e.kind() == std::io::ErrorKind::AlreadyExists || is_rejection(&e) {
        return Err(e.into());
    }
    let is_dir = tmp.is_dir();
    let sibling = if is_dir {
        tmp_dir_for(output_path)
    } else {
        tmp_path_for(output_path)
    };
    let copied = if is_dir {
        copy_flat_dir(tmp, &sibling)
    } else {
        copy_synced(tmp, &sibling)
    }
    .and_then(|()| place(&sibling, output_path));
    if let Err(e) = copied {
        let _ = if is_dir {
            std::fs::remove_dir_all(&sibling)
        } else {
            std::fs::remove_file(&sibling)
        };
        return Err(e.into());
    }
    let _ = if is_dir {
        std::fs::remove_dir_all(tmp)
    } else {
        std::fs::remove_file(tmp)
    };
    Ok(())
}

/// 直下にファイルだけを持つフォルダ`from`を、新しいフォルダ`to`へコピーする。
fn copy_flat_dir(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::create_dir(to)?;
    for entry in std::fs::read_dir(from)? {
        let entry = entry?;
        copy_synced(&entry.path(), &to.join(entry.file_name()))?;
    }
    crate::trash::sync_dir(to);
    Ok(())
}

/// ファイルをコピーし、ディスクへ書き切る。この後に元の作品を差し替え、コピー元も消すので、
/// 書き切る前に電源が落ちると、どちらも失われるため。
fn copy_synced(from: &Path, to: &Path) -> std::io::Result<()> {
    std::fs::copy(from, to)?;
    File::options().write(true).open(to)?.sync_all()
}

fn page_index_width(work: &ScrapedWork) -> usize {
    work.pages.len().to_string().len().max(3)
}

/// ページの保存名(`NNN.ext`)。ゼロ埋めの連番にして、辞書順でも自然順でも
/// 並びが崩れないようにする。
///
/// 拡張子はプラグインが返した`file_name`から取るため、ファイル名に使えない
/// 文字を含みうる(`a.jpg:large`等)。短い英数字だけのものに限り、それ以外は
/// 拡張子が無い場合と同じく`jpg`にする。
fn page_entry_name(index: u32, file_name: &str, width: usize) -> String {
    let ext = Path::new(file_name)
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or("jpg");
    format!("{index:0width$}.{ext}")
}

/// 作品フォルダの中身(直下のファイル)を、無圧縮のzipとして`writer`へ書き出す
/// (作品フォルダを1ファイルでダウンロードさせる用途)。中身はcbzと同じ構成に
/// なるので、動画を含まなければcbzとしても読める。書き出したバイト数を返す。
pub fn archive_work_dir<W: Write + std::io::Seek>(dir: &Path, writer: W) -> anyhow::Result<u64> {
    let mut names: Vec<(String, PathBuf)> = std::fs::read_dir(dir)?
        .filter_map(|e| {
            let e = e.ok()?;
            e.file_type().ok()?.is_file().then_some(())?;
            Some((e.file_name().into_string().ok()?, e.path()))
        })
        .collect();
    names.sort();

    let mut zip = ZipWriter::new(writer);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for (name, path) in names {
        zip.start_file(name, options)?;
        std::io::copy(&mut File::open(path)?, &mut zip)?;
    }
    let mut writer = zip.finish()?;
    Ok(writer.stream_position()?)
}

/// `output_path`に対応する、この呼び出し専用の一時ファイルパスを作る。
/// プロセスID + プロセス内カウンタで一意にすることで、複数ワーカー
/// スレッドが同時に(同名タイトルの)cbzを書き出そうとしても、互いの
/// 一時ファイルを踏まずに済む(最終的な`output_path`への rename 時の競合は、
/// [`place_new`]が防ぐ)。
fn tmp_path_for(output_path: &Path) -> PathBuf {
    static COUNTER: AtomicU32 = AtomicU32::new(0);
    let n = COUNTER.fetch_add(1, Ordering::Relaxed);
    let file_name = output_path.file_name().and_then(|s| s.to_str()).unwrap_or("output");
    output_path.with_file_name(format!("{file_name}.{}.{n}.tmp", std::process::id()))
}

/// 最終パスへ直接書き込むと、書き込み途中でプロセスが落ちた/panicした
/// 場合に壊れたcbzがそのパスに残ってしまう(ライブラリ走査側は
/// `ZipArchive::new`の失敗を無言でスキップするため、ユーザーには
/// 「消えた本」に見える)。一時ファイルに書き切ってから`rename`することで、
/// rename前に失敗しても最終パスには何も残らない(既存ファイルがあれば
/// そのまま)ようにする。
pub fn write_cbz(output_path: &Path, work: &ScrapedWork) -> anyhow::Result<()> {
    write_cbz_in(output_path, work, None, &place_new)
}

fn write_cbz_in(
    output_path: &Path,
    work: &ScrapedWork,
    staging_dir: Option<&Path>,
    place: Place,
) -> anyhow::Result<()> {
    if let Some(parent) = output_path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let tmp_path = staging_dir.map_or_else(|| tmp_path_for(output_path), staged_path);
    if let Err(e) = write_cbz_into(&tmp_path, work) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    if let Err(e) = move_into_place(&tmp_path, output_path, staging_dir.is_some(), place) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(e);
    }
    Ok(())
}

fn write_cbz_into(tmp_path: &Path, work: &ScrapedWork) -> anyhow::Result<()> {
    let file = File::create(tmp_path)?;
    let mut zip = ZipWriter::new(file);
    // ページ画像はJPEG/PNG/WebP等、既に圧縮済みのフォーマットなので
    // Deflateをかけても削減率はほぼ0%のままCPUだけ消費する(cbzの慣習も
    // 元々無圧縮)。`Stored`にする。
    //
    // このモジュールは端末を持たないWebサーバー(`worker.rs`経由の
    // `BatchDownloader`)からも呼ばれる。以前はここに`indicatif::ProgressBar`
    // を直接生成していたが、CLI専用のUI関心事をライブラリの共通経路に
    // 持ち込んでいた(ページはこの時点で既に全て取得済みで、この
    // ステップ自体はディスクへの書き出しだけなので、CLI側の進捗表示は
    // 実際のダウンロード中(`progress.rs::IndicatifProgress`)で十分)。
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);

    let index_width = page_index_width(work);
    for page in &work.pages {
        // 4GiB以上のページ(動画等)だけZip64にする(全エントリをZip64にすると、
        // 画像ページにも不要な拡張フィールドが付くため)。
        zip.start_file(
            page_entry_name(page.index, &page.file_name, index_width),
            options.large_file(page.data.len()? >= u64::from(u32::MAX)),
        )?;
        std::io::copy(&mut page.data.reader()?, &mut zip)?;
    }

    zip.start_file("ComicInfo.xml", options)?;
    zip.write_all(comic_info_xml(work)?.as_bytes())?;

    zip.finish()?;
    Ok(())
}

/// `quick-xml`のイベントAPIで`ComicInfo.xml`を組み立てる。以前は
/// `format!`によるタグの手組み+独自のエスケープ関数だった(妥当な
/// XMLを書く分には動くが、読み込み側で同様の手書きパーサ
/// (`library.rs::extract_tag`)を使うと属性付きタグ・自己終了タグ・
/// コメント内の出現などで容易に誤動作する — 書き込み側もパーサーの
/// 標準的な実装に揃えておく)。
fn comic_info_xml(work: &ScrapedWork) -> anyhow::Result<String> {
    use quick_xml::Writer;
    use quick_xml::events::{BytesDecl, BytesEnd, BytesStart, Event};

    let mut buf = Vec::new();
    let mut writer = Writer::new_with_indent(&mut buf, b' ', 2);

    writer.write_event(Event::Decl(BytesDecl::new("1.0", Some("utf-8"), None)))?;

    let mut root = BytesStart::new("ComicInfo");
    root.push_attribute(("xmlns:xsi", "http://www.w3.org/2001/XMLSchema-instance"));
    root.push_attribute(("xmlns:xsd", "http://www.w3.org/2001/XMLSchema"));
    writer.write_event(Event::Start(root))?;

    write_text_element(&mut writer, "Title", &work.metadata.title)?;
    let series = work.metadata.series.as_deref();
    if let Some(series) = series.and_then(|name| Series::new(name, work.metadata.number.as_deref())) {
        write_text_element(&mut writer, "Series", &series.name)?;
        if let Some(number) = &series.number {
            write_text_element(&mut writer, "Number", number)?;
        }
    }
    if let Some(author) = work.metadata.author.as_ref() {
        write_text_element(&mut writer, "Writer", author)?;
    }
    write_text_element(&mut writer, "Web", &work.metadata.source_url)?;
    write_text_element(&mut writer, "Format", work.metadata.kind.as_format())?;
    if let Some(description) = work.metadata.description.as_ref() {
        write_text_element(&mut writer, "Summary", description)?;
    }
    // 取得元での掲載日時。標準の`<Year>`/`<Month>`/`<Day>`(他の閲覧アプリも
    // 発行日として読む。取得元のタイムゾーンでの日付)に加え、時刻と
    // タイムゾーンまで残すため独自の要素にも全体を書く。
    if let Some(published) = work
        .metadata
        .published_at
        .as_deref()
        .and_then(scraper_plugin_protocol::date::PublishedAt::parse)
    {
        let (year, month, day) = published.date();
        write_text_element(&mut writer, "Year", &year.to_string())?;
        write_text_element(&mut writer, "Month", &month.to_string())?;
        write_text_element(&mut writer, "Day", &day.to_string())?;
        write_text_element(&mut writer, PUBLISHED_AT_ELEMENT, &published.to_string())?;
    }
    if !work.metadata.tags.is_empty() {
        let tags = work
            .metadata
            .tags
            .iter()
            .map(String::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        write_text_element(&mut writer, "Tags", &tags)?;
    }
    write_text_element(&mut writer, "PageCount", &work.pages.len().to_string())?;
    // 外部のファイル共有サービスへのリンク(ComicInfoの標準には無い独自の要素。
    // 他の閲覧アプリは知らない要素を無視する)。後からデブリッドサービス経由で
    // ダウンロードできるよう、作品と一緒に持っておく。
    let links = crate::debrid::hoster_links(
        work.metadata.links.iter().map(String::as_str),
        work.metadata.description.as_deref(),
    );
    if !links.is_empty() {
        writer.write_event(Event::Start(BytesStart::new(EXTERNAL_LINKS_ELEMENT)))?;
        for link in &links {
            write_text_element(&mut writer, EXTERNAL_LINK_ELEMENT, link)?;
        }
        writer.write_event(Event::End(BytesEnd::new(EXTERNAL_LINKS_ELEMENT)))?;
    }

    writer.write_event(Event::End(BytesEnd::new("ComicInfo")))?;

    Ok(String::from_utf8(buf)?)
}

/// 保存済みの作品の`ComicInfo.xml`に`elements`を入れ、`removed`の要素を除く
/// ([`replace_elements`])。ページは圧縮されたまま写し、更新日時は元に戻す。失敗したら、
/// 作品は変わらない。cbzに`ComicInfo.xml`が無ければ作り、読めない内容ならエラーにする。
pub(crate) fn rewrite_comic_info(
    path: &Path,
    elements: &[(&str, String)],
    removed: &[&str],
    staging_dir: &Path,
) -> anyhow::Result<()> {
    let modified = std::fs::metadata(path)?.modified()?;
    if !path.is_dir() {
        return replace_cbz(path, modified, staging_dir, |tmp_path| {
            rewrite_comic_info_into(tmp_path, path, elements, removed)
        });
    }

    let info_path = path.join(crate::library::COMIC_INFO_FILE_NAME);
    let info_modified = std::fs::metadata(&info_path)?.modified()?;
    let xml = std::fs::read_to_string(&info_path).context(UNREADABLE_COMIC_INFO)?;
    let xml = replace_elements(&xml, elements, removed).context(UNREADABLE_COMIC_INFO)?;
    let tmp_path = tmp_path_for(&info_path);
    let write = || -> std::io::Result<()> {
        let mut file = File::create_new(&tmp_path)?;
        file.write_all(xml.as_bytes())?;
        file.set_modified(info_modified)?;
        file.sync_all()?;
        std::fs::rename(&tmp_path, &info_path)
    };
    let written = write();
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    // 更新日時を戻せなくても失敗にはしない(並び順がずれるだけ)。
    let _ = set_dir_modified(path, modified);
    Ok(written?)
}

const UNREADABLE_COMIC_INFO: &str = "ComicInfo.xmlを読めないため、変更できません";

fn rewrite_comic_info_into(
    tmp_path: &Path,
    src: &Path,
    elements: &[(&str, String)],
    removed: &[&str],
) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(src)?)?;
    ensure_not_encrypted(&mut archive)?;
    let xml = match archive.by_name(crate::library::COMIC_INFO_FILE_NAME) {
        Ok(info) => std::io::read_to_string(info).context(UNREADABLE_COMIC_INFO)?,
        Err(zip::result::ZipError::FileNotFound) => EMPTY_COMIC_INFO.to_string(),
        Err(e) => return Err(e.into()),
    };
    let xml = replace_elements(&xml, elements, removed).context(UNREADABLE_COMIC_INFO)?;

    let mut zip = ZipWriter::new(File::create_new(tmp_path)?);
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        if entry.name() != crate::library::COMIC_INFO_FILE_NAME {
            zip.raw_copy_file(entry)?;
        }
    }
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file(crate::library::COMIC_INFO_FILE_NAME, options)?;
    zip.write_all(xml.as_bytes())?;
    // 差し替えると元のcbzは無くなるため、先にディスクへ書き切る。
    zip.finish()?.sync_all()?;
    Ok(())
}

/// 暗号化されたエントリをそのまま写すと、暗号化の印が落ちて読めなくなるため、断る。
fn ensure_not_encrypted(archive: &mut zip::ZipArchive<File>) -> anyhow::Result<()> {
    for i in 0..archive.len() {
        if archive.by_index_raw(i)?.encrypted() {
            anyhow::bail!("暗号化されたcbzは編集できません");
        }
    }
    Ok(())
}

/// `ComicInfo.xml`の内容に`elements`(要素名と中身)を入れる。既にある同名の要素は
/// 取り除いてから、`</ComicInfo>`の直前に足す。`removed`の要素は取り除くだけにする。
/// それ以外の要素はそのまま残す。
fn replace_elements(xml: &str, elements: &[(&str, String)], removed: &[&str]) -> anyhow::Result<String> {
    use quick_xml::events::Event;

    let is_replaced = |name: quick_xml::name::LocalName<'_>| {
        let mut names = elements.iter().map(|(name, _)| name).chain(removed);
        names.any(|r| r.as_bytes() == name.as_ref())
    };

    let mut reader = quick_xml::Reader::from_str(xml);
    reader.config_mut().trim_text(true);
    let mut buf = Vec::new();
    let mut writer = quick_xml::Writer::new_with_indent(&mut buf, b' ', 2);
    let mut found_root = false;
    // 取り除いている要素の中での深さ(0なら取り除いていない)。
    let mut skipping = 0usize;
    loop {
        let event = reader.read_event()?;
        if skipping > 0 {
            match event {
                Event::Start(_) => skipping += 1,
                Event::End(_) => skipping -= 1,
                Event::Eof => break,
                _ => {}
            }
            continue;
        }
        match &event {
            Event::Eof => break,
            Event::Start(e) if is_replaced(e.local_name()) => {
                skipping = 1;
                continue;
            }
            Event::Empty(e) if is_replaced(e.local_name()) => continue,
            Event::End(e) if e.local_name().as_ref() == b"ComicInfo" => {
                for (name, text) in elements {
                    write_text_element(&mut writer, name, text)?;
                }
                found_root = true;
            }
            _ => {}
        }
        writer.write_event(event)?;
    }
    if !found_root {
        anyhow::bail!("ComicInfo.xmlに<ComicInfo>要素がありません");
    }
    Ok(String::from_utf8(buf)?)
}

/// 保存済みのcbzに`pages`(cbz内の名前と中身のファイル)を足す。既にあるエントリは
/// 圧縮されたまま写す。`staging_dir`の一時ファイルに書き切ってから差し替えるため、
/// 失敗しても元のcbzは変わらない。更新日時は元に戻す。
pub(crate) fn append_to_cbz(
    path: &Path,
    pages: &[(String, tempfile::TempPath)],
    page_count: usize,
    staging_dir: &Path,
) -> anyhow::Result<()> {
    let modified = std::fs::metadata(path)?.modified()?;
    replace_cbz(path, modified, staging_dir, |tmp_path| {
        append_to_cbz_into(tmp_path, path, pages, page_count)
    })
}

/// `write`で一時ファイルに書き切ったcbzで`path`を差し替え、更新日時を`modified`にする。
/// 失敗したら、元のcbzは変わらない。
fn replace_cbz(
    path: &Path,
    modified: std::time::SystemTime,
    staging_dir: &Path,
    write: impl FnOnce(&Path) -> anyhow::Result<()>,
) -> anyhow::Result<()> {
    let tmp_path = staged_path(staging_dir);
    let written = write(&tmp_path)
        .and_then(|()| Ok(File::options().write(true).open(&tmp_path)?.set_modified(modified)?))
        .and_then(|()| move_into_place(&tmp_path, path, true, &replace_existing));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
        return written;
    }
    // 別のファイルシステムからコピーして置いた場合は、日時が引き継がれない。
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_modified(modified);
    }
    Ok(())
}

fn append_to_cbz_into(
    tmp_path: &Path,
    src: &Path,
    pages: &[(String, tempfile::TempPath)],
    page_count: usize,
) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(src)?)?;
    let info = comic_info_with_page_count(&mut archive, page_count, &[]);

    let mut zip = ZipWriter::new(File::create_new(tmp_path)?);
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        if info.is_none() || entry.name() != crate::library::COMIC_INFO_FILE_NAME {
            zip.raw_copy_file(entry)?;
        }
    }
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for (name, page) in pages {
        zip.start_file(name.as_str(), options)?;
        std::io::copy(&mut File::open(page)?, &mut zip)?;
    }
    if let Some(info) = info {
        zip.start_file(crate::library::COMIC_INFO_FILE_NAME, options.large_file(false))?;
        zip.write_all(info.as_bytes())?;
    }
    zip.finish()?;
    Ok(())
}

/// cbzの`ComicInfo.xml`の、ページ数を`page_count`にして`removed`の要素を除いた内容。
/// 無い・読めない場合は`None`(作らない・元のまま写す)。
fn comic_info_with_page_count(
    archive: &mut zip::ZipArchive<File>,
    page_count: usize,
    removed: &[&str],
) -> Option<String> {
    use std::io::Read;

    let mut xml = String::new();
    archive
        .by_name(crate::library::COMIC_INFO_FILE_NAME)
        .ok()?
        .read_to_string(&mut xml)
        .ok()?;
    replace_elements(&xml, &[("PageCount", page_count.to_string())], removed).ok()
}

/// フォルダの更新日時を変える。Windowsではフォルダを`File::open`で開けない
/// (アクセス拒否になる)ため、`FILE_FLAG_BACKUP_SEMANTICS`を付け、属性の書き込み
/// (`FILE_WRITE_ATTRIBUTES`)の権限で開く。
pub(crate) fn set_dir_modified(dir: &Path, modified: std::time::SystemTime) -> std::io::Result<()> {
    #[cfg(windows)]
    let dir = {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_WRITE_ATTRIBUTES: u32 = 0x0100;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        File::options()
            .access_mode(FILE_WRITE_ATTRIBUTES)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
            .open(dir)?
    };
    #[cfg(not(windows))]
    let dir = File::open(dir)?;
    dir.set_modified(modified)
}

/// 保存済みの作品フォルダに`pages`(ファイル名と中身のファイル)を足す。途中で失敗したら、
/// 置いたページを取り除く。更新日時は元に戻す。
pub(crate) fn append_to_dir(
    dir: &Path,
    pages: Vec<(String, tempfile::TempPath)>,
    page_count: usize,
) -> anyhow::Result<()> {
    let info_path = dir.join(crate::library::COMIC_INFO_FILE_NAME);
    let modified = std::fs::metadata(dir)?.modified()?;
    let info_modified = std::fs::metadata(&info_path)?.modified()?;

    let mut placed = Vec::with_capacity(pages.len());
    let write = || -> anyhow::Result<()> {
        for (name, page) in pages {
            let dest = dir.join(name);
            place_file(PageData::File(page), &dest)?;
            placed.push(dest);
        }
        Ok(replace_page_count(&info_path, page_count, &[], info_modified)?)
    };
    let written = write();
    if written.is_err() {
        for path in &placed {
            let _ = std::fs::remove_file(path);
        }
    }
    // 更新日時を戻せなくても失敗にはしない(並び順がずれるだけ)。
    let _ = set_dir_modified(dir, modified);
    written
}

/// 作品フォルダの`ComicInfo.xml`の、ページ数を`page_count`にして`removed`の要素を除き、
/// 更新日時を`modified`にする。読めない内容は元のまま残す。
fn replace_page_count(
    info_path: &Path,
    page_count: usize,
    removed: &[&str],
    modified: std::time::SystemTime,
) -> std::io::Result<()> {
    let info = std::fs::read_to_string(info_path)
        .ok()
        .and_then(|xml| replace_elements(&xml, &[("PageCount", page_count.to_string())], removed).ok());
    let Some(info) = info else {
        return Ok(());
    };
    let tmp_path = tmp_path_for(info_path);
    let replaced = std::fs::write(&tmp_path, info)
        .and_then(|()| File::options().write(true).open(&tmp_path)?.set_modified(modified))
        .and_then(|()| std::fs::rename(&tmp_path, info_path));
    if replaced.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    replaced
}

/// 書き換えた後のページの中身。
pub(crate) enum PageSource {
    /// 作品に今ある、この名前のページ。
    Existing(String),
    /// 新しく入れるファイル。元のファイルは消さない。
    File(PathBuf),
}

/// ページを編集した作品の更新日時を、元の日時からどれだけ進めるか。「最近追加」の並びを
/// ほぼ保ちながら、画像のキャッシュに変更と分かるようにする。日時の精度が粗い(2秒)
/// ファイルシステムでも区別できる長さにしている。
const EDITED_TIME_STEP: std::time::Duration = std::time::Duration::from_secs(2);

/// ページ番号に紐づくため、ページを編集すると合わなくなる`ComicInfo.xml`の要素。
const PAGE_DETAILS_ELEMENT: &str = "Pages";

/// cbzのページを`pages`(新しい名前と中身)に置き換える。`pages`に無い既存のページは消え、
/// ページ以外のエントリは残る。失敗したら元のcbzは変わらない。更新日時は
/// [`EDITED_TIME_STEP`]だけ進める。
pub(crate) fn rewrite_cbz_pages(path: &Path, pages: &[(String, PageSource)], staging_dir: &Path) -> anyhow::Result<()> {
    let modified = std::fs::metadata(path)?.modified()? + EDITED_TIME_STEP;
    replace_cbz(path, modified, staging_dir, |tmp_path| {
        rewrite_cbz_pages_into(tmp_path, path, pages)
    })
}

fn rewrite_cbz_pages_into(tmp_path: &Path, src: &Path, pages: &[(String, PageSource)]) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(src)?)?;
    ensure_not_encrypted(&mut archive)?;
    let info = comic_info_with_page_count(&mut archive, pages.len(), &[PAGE_DETAILS_ELEMENT]);

    let mut zip = ZipWriter::new(File::create_new(tmp_path)?);
    let options = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Stored)
        .large_file(true);
    for (name, source) in pages {
        match source {
            PageSource::Existing(current) => {
                let index = archive
                    .index_for_name(current)
                    .ok_or_else(|| anyhow::anyhow!("ページがありません: {current}"))?;
                zip.raw_copy_file_rename(archive.by_index_raw(index)?, name)?;
            }
            PageSource::File(file) => {
                zip.start_file(name.as_str(), options)?;
                std::io::copy(&mut File::open(file)?, &mut zip)?;
            }
        }
    }
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let replaced = info.is_some() && entry.name() == crate::library::COMIC_INFO_FILE_NAME;
        if !replaced && !crate::library::is_page_name(entry.name()) {
            zip.raw_copy_file(entry)?;
        }
    }
    if let Some(info) = info {
        zip.start_file(crate::library::COMIC_INFO_FILE_NAME, options.large_file(false))?;
        zip.write_all(info.as_bytes())?;
    }
    // 差し替えると元のcbzは無くなるため、先にディスクへ書き切る。
    zip.finish()?.sync_all()?;
    Ok(())
}

/// cbzのページ`pages`(cbz内の名前と書き出し先)をファイルに書き出す。書き出し先が既に
/// あれば上書きせずに失敗する。失敗したら、書き出した分を消す。
pub(crate) fn extract_cbz_pages(path: &Path, pages: &[(String, PathBuf)]) -> anyhow::Result<()> {
    let mut archive = zip::ZipArchive::new(File::open(path)?)?;
    let mut created = Vec::with_capacity(pages.len());
    let mut extract = || -> anyhow::Result<()> {
        for (name, dest) in pages {
            ensure_vacant(dest)?;
            let mut file = File::create_new(dest)?;
            created.push(dest);
            archive
                .by_name(name)
                .map_err(anyhow::Error::from)
                .and_then(|mut page| Ok(std::io::copy(&mut page, &mut file)?))
                // この後cbzからは無くなるため、ディスクへ書き切る。
                .and_then(|_| Ok(file.sync_all()?))
                .with_context(|| format!("ページを取り出せませんでした({name})"))?;
        }
        Ok(())
    };
    let extracted = extract();
    if extracted.is_err() {
        for dest in created {
            let _ = std::fs::remove_file(dest);
        }
    }
    extracted
}

/// 作品フォルダのページを`pages`(新しい名前と中身)に置き換える。`pages`に無い既存の
/// ページは、`removed_dir`へ[`removed_page_name`](crate::page_edit::removed_page_name)の
/// 名前で移す。更新日時は[`EDITED_TIME_STEP`]だけ進める。
///
/// 途中で失敗したら、行った移動を逆順に戻す。戻せなかったページがあれば、今の場所を
/// エラーに含める。
pub(crate) fn rewrite_dir_pages(
    dir: &Path,
    pages: &[(String, PageSource)],
    removed_dir: Option<&Path>,
) -> anyhow::Result<()> {
    let info_path = dir.join(crate::library::COMIC_INFO_FILE_NAME);
    let modified = std::fs::metadata(dir)?.modified()?;
    let info_modified = std::fs::metadata(&info_path)?.modified()? + EDITED_TIME_STEP;

    let mut steps = Vec::new();
    let written = rewrite_dir_pages_in(dir, pages, removed_dir, &mut steps).and_then(|()| {
        Ok(replace_page_count(
            &info_path,
            pages.len(),
            &[PAGE_DETAILS_ELEMENT],
            info_modified,
        )?)
    });
    if let Err(e) = written {
        let stuck = undo_steps(steps);
        let _ = set_dir_modified(dir, modified);
        return Err(if stuck.is_empty() {
            e
        } else {
            e.context(format!("元に戻せなかったページがあります({})", stuck.join("、")))
        });
    }
    // 更新日時を変えられなくても失敗にはしない(並び順がずれるだけ)。
    if let Ok(info) = File::options().write(true).open(&info_path) {
        let _ = info.set_modified(info_modified);
    }
    let _ = set_dir_modified(dir, modified + EDITED_TIME_STEP);
    Ok(())
}

/// 作品フォルダの書き換えで行った、1つの操作。
enum DirStep {
    Moved { from: PathBuf, to: PathBuf },
    Created(PathBuf),
}

/// [`rewrite_dir_pages`]の、ページの移動。行った操作を`steps`に足す。
fn rewrite_dir_pages_in(
    dir: &Path,
    pages: &[(String, PageSource)],
    removed_dir: Option<&Path>,
    steps: &mut Vec<DirStep>,
) -> anyhow::Result<()> {
    let mut move_page = |from: PathBuf, to: PathBuf| -> anyhow::Result<()> {
        move_file(&from, &to).map_err(|e| anyhow::anyhow!("{}を移動できません: {e}", from.display()))?;
        steps.push(DirStep::Moved { from, to });
        Ok(())
    };

    let kept: std::collections::HashSet<&str> = pages
        .iter()
        .filter_map(|(_, source)| match source {
            PageSource::Existing(current) => Some(current.as_str()),
            PageSource::File(_) => None,
        })
        .collect();
    for (position, name) in crate::library::page_listing(dir)?.names.iter().enumerate() {
        if !kept.contains(name.as_str()) {
            let removed_dir = removed_dir.ok_or_else(|| anyhow::anyhow!("外すページの移動先がありません: {name}"))?;
            let removed_name = crate::page_edit::removed_page_name(position, name);
            move_page(dir.join(name), removed_dir.join(removed_name))?;
        }
    }

    // 新しい名前を他のページがまだ使っていることがあるため、一時名を経て付け直す。
    let temporary = temporary_page_paths(dir, pages);
    for ((name, source), temporary) in pages.iter().zip(&temporary) {
        if let PageSource::Existing(current) = source
            && current != name
        {
            move_page(dir.join(current), temporary.clone())?;
        }
    }
    for ((name, source), temporary) in pages.iter().zip(&temporary) {
        if let PageSource::Existing(current) = source
            && current != name
        {
            move_page(temporary.clone(), dir.join(name))?;
        }
    }
    for (name, source) in pages {
        if let PageSource::File(file) = source {
            let dest = dir.join(name);
            copy_file(file, &dest)?;
            steps.push(DirStep::Created(dest));
        }
    }
    Ok(())
}

/// `pages`の順の一時名(`edit-<pid>-<番号>.<拡張子>`)。異常終了で残っても作品から
/// 消えないよう、`.`で始めず、拡張子も残してページとして見える名前にする。前に残った
/// 一時名とは重ならない番号にする。
fn temporary_page_paths(dir: &Path, pages: &[(String, PageSource)]) -> Vec<PathBuf> {
    let pid = std::process::id();
    let mut start = 0;
    loop {
        let paths: Vec<_> = pages
            .iter()
            .enumerate()
            .map(|(i, (name, _))| {
                let ext = crate::page_edit::page_extension(name);
                dir.join(format!("edit-{pid}-{:05}.{ext}", start + i))
            })
            .collect();
        if !paths.iter().any(|path| is_occupied(path)) {
            return paths;
        }
        start += pages.len();
    }
}

/// `steps`を逆順に戻す。戻せなかったページの、今の場所を返す。
fn undo_steps(steps: Vec<DirStep>) -> Vec<String> {
    let mut stuck = Vec::new();
    for step in steps.into_iter().rev() {
        match step {
            DirStep::Moved { from, to } => {
                if move_file(&to, &from).is_err() {
                    stuck.push(to.display().to_string());
                }
            }
            // 元のファイルは残っているので、消せなくてもページは失われない。
            DirStep::Created(path) => {
                let _ = std::fs::remove_file(path);
            }
        }
    }
    stuck
}

/// `path`に何かあるか(リンク先の無いシンボリックリンクも含む)。
pub(crate) fn is_occupied(path: &Path) -> bool {
    std::fs::symlink_metadata(path).is_ok()
}

/// `path`に何かあればエラー。`rename`は既にあるファイルを黙って上書きするため、先に確かめる。
pub(crate) fn ensure_vacant(path: &Path) -> std::io::Result<()> {
    if is_occupied(path) {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("同じ名前のファイルがあります: {}", path.display()),
        ));
    }
    Ok(())
}

/// ファイルを移す(上書きはしない)。別のファイルシステムへは、コピーし終えてから元を消す。
fn move_file(from: &Path, to: &Path) -> std::io::Result<()> {
    ensure_vacant(to)?;
    match std::fs::rename(from, to) {
        Err(e) if e.kind() == std::io::ErrorKind::CrossesDevices => move_file_by_copy(from, to),
        result => result,
    }
}

fn move_file_by_copy(from: &Path, to: &Path) -> std::io::Result<()> {
    copy_file(from, to)?;
    if let Err(e) = std::fs::remove_file(from)
        && is_occupied(from)
    {
        let _ = std::fs::remove_file(to);
        return Err(e);
    }
    Ok(())
}

/// ファイルをコピーする(上書きはしない)。書きかけのものを`to`に残さないよう、隣の一時名に
/// 書き切ってから名前を変える。
fn copy_file(from: &Path, to: &Path) -> std::io::Result<()> {
    ensure_vacant(to)?;
    let tmp_path = tmp_path_for(to);
    let copied = copy_contents(from, &tmp_path).and_then(|()| std::fs::rename(&tmp_path, to));
    if copied.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    copied
}

/// `from`の中身と更新日時を、新しいファイル`to`に書き切る。失敗すると、書きかけの`to`が残る。
pub(crate) fn copy_contents(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut src = File::open(from)?;
    let mut dest = File::create_new(to)?;
    std::io::copy(&mut src, &mut dest)?;
    dest.set_modified(src.metadata()?.modified()?)?;
    dest.sync_all()
}

/// 他のツールで作ったcbz(画像入りのzip)`src`を、`ComicInfo.xml`の`elements`だけを
/// 書き換えて`output_path`へ保存する。ページは圧縮されたまま写し、`ComicInfo.xml`の
/// 他の要素も残す。`ComicInfo.xml`が無い・読めない場合は新しく作る。
///
/// macOSが圧縮時に足す`__MACOSX/`は、中の`._001.jpg`がページとして数えられて
/// しまうため写さない。
pub(crate) fn write_imported_cbz(
    output_path: &Path,
    src: &Path,
    elements: &[(&str, String)],
    staging_dir: &Path,
) -> anyhow::Result<()> {
    let tmp_path = staged_path(staging_dir);
    let written = write_imported_cbz_into(&tmp_path, src, elements)
        .and_then(|()| move_into_place(&tmp_path, output_path, true, &place_new));
    if written.is_err() {
        let _ = std::fs::remove_file(&tmp_path);
    }
    written
}

fn write_imported_cbz_into(tmp_path: &Path, src: &Path, elements: &[(&str, String)]) -> anyhow::Result<()> {
    use std::io::Read;

    let mut archive = zip::ZipArchive::new(File::open(src)?)?;
    let mut xml = String::new();
    if let Ok(mut info) = archive.by_name(crate::library::COMIC_INFO_FILE_NAME) {
        // 読めない(UTF-8でない等)なら、無いものとして扱う。
        if info.read_to_string(&mut xml).is_err() {
            xml.clear();
        }
    }
    let xml = replace_elements(&xml, elements, &[]).or_else(|_| replace_elements(EMPTY_COMIC_INFO, elements, &[]))?;

    let mut zip = ZipWriter::new(File::create_new(tmp_path)?);
    for i in 0..archive.len() {
        let entry = archive.by_index_raw(i)?;
        let name = entry.name();
        if name != crate::library::COMIC_INFO_FILE_NAME && !name.starts_with(MACOS_METADATA_PREFIX) {
            zip.raw_copy_file(entry)?;
        }
    }
    let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
    zip.start_file(crate::library::COMIC_INFO_FILE_NAME, options)?;
    zip.write_all(xml.as_bytes())?;
    zip.finish()?;
    Ok(())
}

const EMPTY_COMIC_INFO: &str = r#"<?xml version="1.0" encoding="utf-8"?><ComicInfo></ComicInfo>"#;

/// macOSが圧縮時に足す、拡張属性を入れたフォルダ。
pub(crate) const MACOS_METADATA_PREFIX: &str = "__MACOSX/";

/// `ComicInfo.xml`で外部リンク([`crate::debrid::hoster_links`])を入れる要素。
pub(crate) const EXTERNAL_LINKS_ELEMENT: &str = "ExternalLinks";
pub(crate) const EXTERNAL_LINK_ELEMENT: &str = "Link";
/// `ComicInfo.xml`で掲載日時の全体([`scraper_plugin_protocol::date`]の正規形)を
/// 入れる独自の要素。
pub(crate) const PUBLISHED_AT_ELEMENT: &str = "PublishedAt";

fn write_text_element<W: std::io::Write>(
    writer: &mut quick_xml::Writer<W>,
    name: &str,
    text: &str,
) -> quick_xml::Result<()> {
    use quick_xml::events::{BytesEnd, BytesStart, BytesText, Event};
    writer.write_event(Event::Start(BytesStart::new(name)))?;
    // `BytesText::new`は未エスケープの文字列を受け取り、書き込み時に
    // `&`/`<`/`>`等を自動でエスケープする。
    writer.write_event(Event::Text(BytesText::new(text)))?;
    writer.write_event(Event::End(BytesEnd::new(name)))?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 別のファイルシステムへの移動は、テストの一時フォルダでは起こせないため直接確かめる。
    #[test]
    fn moving_by_copy_never_overwrites_and_removes_the_original_last() {
        let dir = tempfile::tempdir().unwrap();
        let (from, to) = (dir.path().join("a.png"), dir.path().join("b.png"));
        std::fs::write(&from, b"a").unwrap();
        std::fs::write(&to, b"b").unwrap();
        assert!(move_file_by_copy(&from, &to).is_err());
        assert_eq!(std::fs::read(&from).unwrap(), b"a");
        assert_eq!(std::fs::read(&to).unwrap(), b"b");

        std::fs::remove_file(&to).unwrap();
        move_file_by_copy(&from, &to).unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"a");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    /// 名前の変更だけでは移せないとき(別のファイルシステム)は、隣へコピーしてから置く。
    #[test]
    fn staged_works_are_copied_when_they_cannot_be_moved() {
        let dir = tempfile::tempdir().unwrap();
        let (staging, library) = (dir.path().join("staging"), dir.path().join("library"));
        std::fs::create_dir_all(staging.join("folder")).unwrap();
        std::fs::create_dir(&library).unwrap();
        std::fs::write(staging.join("folder/000.png"), b"page").unwrap();
        std::fs::write(staging.join("file"), b"new").unwrap();
        std::fs::write(library.join("a.cbz"), b"old").unwrap();
        let place = |from: &Path, to: &Path| {
            if from.starts_with(&staging) {
                return Err(std::io::ErrorKind::CrossesDevices.into());
            }
            std::fs::rename(from, to)
        };
        move_into_place(&staging.join("file"), &library.join("a.cbz"), true, &place).unwrap();
        move_into_place(&staging.join("folder"), &library.join("b"), true, &place).unwrap();
        assert_eq!(std::fs::read(library.join("a.cbz")).unwrap(), b"new");
        assert_eq!(std::fs::read(library.join("b/000.png")).unwrap(), b"page");
        assert_eq!(std::fs::read_dir(&library).unwrap().count(), 2);
        assert_eq!(std::fs::read_dir(&staging).unwrap().count(), 0);
    }

    use crate::library;
    use crate::model::{PageImage, WorkMetadata};
    use std::path::PathBuf;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-cbz-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    const TINY_PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 4, 0, 0, 0, 181, 28,
        12, 2, 0, 0, 0, 11, 73, 68, 65, 84, 120, 218, 99, 100, 248, 15, 0, 1, 5, 1, 1, 39, 24, 227, 102, 0, 0, 0, 0,
        73, 69, 78, 68, 174, 66, 96, 130,
    ];

    /// XMLの特殊文字・絵文字を含むタイトル/著者/タグが、書き出し→読み込みの
    /// 往復で元通りになることを確認する(`comic_info_xml`のエスケープと
    /// `library::parse_comic_info`のデコードが噛み合っていることの回帰テスト)。
    #[test]
    fn write_cbz_round_trips_special_characters_through_comic_info_xml() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("test.cbz");

        let work = ScrapedWork {
            metadata: WorkMetadata {
                title: "AT&T <\"Test\"> 'たいとる' 😀".to_string(),
                author: Some("作者&名前".to_string()),
                source_url: "https://example.com/?a=1&b=2".to_string(),
                tags: vec!["タグ1".to_string(), "tag,with,comma".to_string()],
                ..Default::default()
            },
            pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };

        write_cbz(&path, &work).unwrap();
        let entry = library::read_entry(&path).unwrap();

        assert_eq!(entry.title, "AT&T <\"Test\"> 'たいとる' 😀");
        assert_eq!(entry.author.as_deref(), Some("作者&名前"));
        assert_eq!(
            entry.tags,
            vec![
                "タグ1".to_string(),
                "tag".to_string(),
                "with".to_string(),
                "comma".to_string()
            ]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn comic_info_xml_writes_format_from_work_kind() {
        use crate::model::WorkKind;

        let work_of = |kind| ScrapedWork {
            metadata: WorkMetadata::new("作品", "https://example.com/").kind(kind),
            pages: vec![],
        };

        let manga = comic_info_xml(&work_of(WorkKind::Manga)).unwrap();
        assert!(manga.contains("<Format>Manga</Format>"));
        let illustration = comic_info_xml(&work_of(WorkKind::Illustration)).unwrap();
        assert!(illustration.contains("<Format>Illustration</Format>"));
    }

    #[test]
    fn write_cbz_round_trips_work_kind_through_the_library_index() {
        use crate::model::WorkKind;

        let dir = temp_dir("kind-roundtrip");
        for (name, kind) in [("m.cbz", WorkKind::Manga), ("i.cbz", WorkKind::Illustration)] {
            let work = ScrapedWork {
                metadata: WorkMetadata::new(name, format!("https://example.com/{name}")).kind(kind),
                pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
            };
            write_cbz(&dir.join(name), &work).unwrap();
            assert_eq!(library::read_entry(&dir.join(name)).unwrap().kind, kind);
        }

        let query = library::IndexQuery {
            kind: Some(WorkKind::Illustration),
            ..Default::default()
        };
        let (total, entries) = library::query_dir_indexed(&dir, &query).unwrap();
        assert_eq!(total, 1);
        assert_eq!(entries[0].title, "i.cbz");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn published_at_is_written_as_year_month_day_and_sorts_by_instant_in_the_index() {
        use crate::library::{IndexSortKey, SortOrder};

        let dir = temp_dir("published-at");
        // `b`は文字列としては`a`より後だが、時点としては先(00:00Z < 05:00Z)。
        for (name, published) in [
            ("a.cbz", Some("2024-01-01T00:00:00-05:00")),
            ("b.cbz", Some("2024-01-01T09:00:00+09:00")),
            ("c.cbz", None),
        ] {
            let work = ScrapedWork {
                metadata: WorkMetadata::new(name, format!("https://example.com/{name}"))
                    .published_at(published.map(str::to_string)),
                pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
            };
            if name == "a.cbz" {
                let xml = comic_info_xml(&work).unwrap();
                assert!(xml.contains("<Year>2024</Year>"), "{xml}");
                assert!(xml.contains("<Month>1</Month>"), "{xml}");
                assert!(xml.contains("<Day>1</Day>"), "取得元のタイムゾーンでの日付: {xml}");
                assert!(
                    xml.contains("<PublishedAt>2024-01-01T00:00:00-05:00</PublishedAt>"),
                    "{xml}"
                );
            }
            write_cbz(&dir.join(name), &work).unwrap();
            assert_eq!(
                library::read_entry(&dir.join(name)).unwrap().published_at.as_deref(),
                published
            );
        }

        for (order, expected) in [
            (SortOrder::Asc, ["b.cbz", "a.cbz", "c.cbz"]),
            // 日付の無い作品は、降順でも末尾。
            (SortOrder::Desc, ["a.cbz", "b.cbz", "c.cbz"]),
        ] {
            let query = library::IndexQuery {
                sort: IndexSortKey::PublishedAt,
                order,
                ..Default::default()
            };
            let (_, entries) = library::query_dir_indexed(&dir, &query).unwrap();
            let titles: Vec<_> = entries.iter().map(|e| e.title.as_str()).collect();
            assert_eq!(titles, expected, "{order:?}");
        }
        assert_eq!(
            library::comic_info(&dir.join("b.cbz")).unwrap().published_at.as_deref(),
            Some("2024-01-01T09:00:00+09:00")
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hoster_links_round_trip_through_comic_info_xml() {
        let dir = temp_dir("external-links");
        let path = dir.join("作品.cbz");
        let work = ScrapedWork {
            metadata: WorkMetadata::new("作品", "https://example.com/post/1")
                .description(Some("予備→https://rapidgator.net/file/abc".into()))
                .links(vec![
                    "https://example.com/other".into(),
                    "https://mega.nz/file/AAA#k&ey".into(),
                ]),
            pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        write_cbz(&path, &work).unwrap();
        assert_eq!(
            library::external_links(&path).unwrap(),
            vec!["https://mega.nz/file/AAA#k&ey", "https://rapidgator.net/file/abc"]
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn external_links_indexed_lists_works_with_links_and_fills_in_unread_rows() {
        let dir = temp_dir("external-links-indexed");
        let with_links = ScrapedWork {
            metadata: WorkMetadata::new("リンクあり", "https://example.com/post/1")
                .links(vec!["https://mega.nz/file/AAA#k".into()]),
            pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        let without_links = ScrapedWork {
            metadata: WorkMetadata::new("リンクなし", "https://example.com/post/2"),
            pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };
        write_cbz(&dir.join("a.cbz"), &with_links).unwrap();
        write_cbz(&dir.join("b.cbz"), &without_links).unwrap();

        let expected = vec![library::WorkExternalLinks {
            path: dir.join("a.cbz"),
            title: "リンクあり".into(),
            links: vec!["https://mega.nz/file/AAA#k".into()],
        }];
        assert_eq!(library::external_links_indexed(&dir).unwrap(), expected);

        // 列を足す前に作った索引(リンクが`NULL`)でも、読み取って補う。
        let db = format!("sqlite://{}", dir.join(library::INDEX_DB_FILE_NAME).display());
        tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap()
            .block_on(async {
                use sea_orm::ConnectionTrait;
                let db = sea_orm::Database::connect(db).await.unwrap();
                db.execute_unprepared("UPDATE entries SET external_links = NULL")
                    .await
                    .unwrap();
            });
        assert_eq!(library::external_links_indexed(&dir).unwrap(), expected);
        let (_, entries) = library::query_dir_indexed(&dir, &library::IndexQuery::default()).unwrap();
        assert!(
            entries.iter().all(|e| e.external_links.is_some()),
            "補った結果は索引に書き戻される"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 一時ファイル上の動画ページを持つ作品を作る(`tmp_path`は呼び出し側で
    /// 移動されたかどうかの確認に使う)。
    fn video_work(dir: &Path) -> (ScrapedWork, PathBuf) {
        let tmp = tempfile::NamedTempFile::new_in(dir).unwrap();
        std::fs::write(tmp.path(), b"fake mp4 body").unwrap();
        let tmp_path = tmp.path().to_path_buf();
        let work = ScrapedWork {
            metadata: WorkMetadata::new("動画作品", "https://example.com/video/1"),
            pages: vec![
                PageImage::in_memory(0, "thumb.png", TINY_PNG.to_vec()),
                PageImage {
                    index: 1,
                    file_name: "video.mp4".to_string(),
                    data: PageData::File(tmp.into_temp_path()),
                },
            ],
        };
        (work, tmp_path)
    }

    #[test]
    fn works_with_video_are_written_as_a_folder_moving_the_downloaded_file() {
        let dir = temp_dir("work-dir");
        let (work, tmp_path) = video_work(&dir);

        let name = output_name("動画作品", &work);
        assert_eq!(name, "動画作品", "動画を含む作品はフォルダ(拡張子なし)");
        let path = dir.join(&name);
        write_work(&path, work).unwrap();

        assert!(path.join("ComicInfo.xml").is_file());
        assert_eq!(std::fs::read(path.join("000.png")).unwrap(), TINY_PNG);
        assert_eq!(std::fs::read(path.join("001.mp4")).unwrap(), b"fake mp4 body");
        assert!(!tmp_path.exists(), "一時ファイルはコピーではなく移動されること");

        let info = library::comic_info(&path).unwrap();
        assert_eq!(info.title, "動画作品");
        assert_eq!(info.pages.len(), 2);
        assert!(info.pages[1].is_video);
        let leftovers: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().starts_with('.'))
            .collect();
        assert!(leftovers.is_empty(), "一時フォルダが残らないこと: {leftovers:?}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn staged_writes_leave_nothing_in_the_destination_folder() {
        let dir = temp_dir("staged");
        let staging = crate::staging::StagingDir::create_in(&dir).unwrap();
        let site = dir.join("example.com");
        let (video, _) = video_work(staging.path());
        let image = ScrapedWork {
            metadata: WorkMetadata::new("画像作品", "https://example.com/image/1"),
            pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
        };

        write_work_in(&site.join("動画作品"), video, Some(staging.path())).unwrap();
        write_work_in(&site.join("画像作品.cbz"), image, Some(staging.path())).unwrap();

        let mut names: Vec<_> = std::fs::read_dir(&site)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            ["動画作品", "画像作品.cbz"],
            "保存先に一時ファイルが残らないこと"
        );
        assert_eq!(std::fs::read(site.join("動画作品/001.mp4")).unwrap(), b"fake mp4 body");
        let staged: Vec<_> = std::fs::read_dir(staging.path())
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n != ".lock")
            .collect();
        assert!(
            staged.is_empty(),
            "作業フォルダの一時ファイルは移されること: {staged:?}"
        );

        drop(staging);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn files_dir_sits_next_to_the_work_without_the_cbz_extension() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(
            files_dir_for(&dir.path().join("作品.cbz")),
            dir.path().join("作品.files")
        );
        let folder = dir.path().join("動画作品");
        std::fs::create_dir(&folder).unwrap();
        assert_eq!(files_dir_for(&folder), dir.path().join("動画作品.files"));
    }

    /// 一時ファイル上の添付ファイル(`file_name`)を作る(`tmp_path`は呼び出し側で
    /// 移動されたかどうかの確認に使う)。
    fn attachment_on_disk(dir: &Path, index: u32, file_name: &str, body: &[u8]) -> (PageImage, PathBuf) {
        let tmp = tempfile::NamedTempFile::new_in(dir).unwrap();
        std::fs::write(tmp.path(), body).unwrap();
        let tmp_path = tmp.path().to_path_buf();
        let page = PageImage {
            index,
            file_name: file_name.to_string(),
            data: PageData::File(tmp.into_temp_path()),
        };
        (page, tmp_path)
    }

    fn cbz_entry_names(path: &Path) -> Vec<String> {
        let archive = zip::ZipArchive::new(File::open(path).unwrap()).unwrap();
        let mut names: Vec<String> = archive.file_names().map(str::to_string).collect();
        names.sort();
        names
    }

    #[test]
    fn attachments_are_moved_next_to_the_cbz_instead_of_into_it() {
        let dir = temp_dir("attachments");
        let (rar, rar_tmp) = attachment_on_disk(&dir, 1, "a.rar", b"rar body");
        let work = ScrapedWork {
            metadata: WorkMetadata::new("添付付き", "https://example.com/post/1"),
            pages: vec![
                PageImage::in_memory(0, "001.png", TINY_PNG.to_vec()),
                rar,
                PageImage::in_memory(2, "song.mp3", b"mp3 body".to_vec()),
                // 拡張子が画像でなくても、中身が画像ならページ。
                PageImage::in_memory(3, "get.php", TINY_PNG.to_vec()),
            ],
        };

        let path = dir.join(output_name("添付付き", &work));
        write_work(&path, work).unwrap();

        assert_eq!(cbz_entry_names(&path), ["000.png", "001.png", "ComicInfo.xml"]);
        assert_eq!(library::comic_info(&path).unwrap().pages.len(), 2);
        let files = dir.join("添付付き.files");
        assert_eq!(std::fs::read(files.join("a.rar")).unwrap(), b"rar body");
        assert_eq!(std::fs::read(files.join("song.mp3")).unwrap(), b"mp3 body");
        assert!(!rar_tmp.exists(), "一時ファイルはコピーではなく移動されること");
        let hidden: Vec<_> = std::fs::read_dir(&files)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .filter(|n| n.to_string_lossy().starts_with('.'))
            .collect();
        assert!(hidden.is_empty(), "一時ファイルが残らないこと: {hidden:?}");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn attachments_do_not_overwrite_files_already_in_the_files_folder() {
        let dir = temp_dir("attachments-existing");
        let files = dir.join("作品.files");
        std::fs::create_dir_all(&files).unwrap();
        std::fs::write(files.join("a.rar"), b"downloaded earlier").unwrap();
        let work = ScrapedWork {
            metadata: WorkMetadata::new("作品", "https://example.com/post/2"),
            pages: vec![
                PageImage::in_memory(0, "001.png", TINY_PNG.to_vec()),
                PageImage::in_memory(1, "a.rar", b"new".to_vec()),
            ],
        };

        write_work(&dir.join("作品.cbz"), work).unwrap();

        assert_eq!(std::fs::read(files.join("a.rar")).unwrap(), b"downloaded earlier");
        assert_eq!(std::fs::read(files.join("a (2).rar")).unwrap(), b"new");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_failed_write_removes_the_attachments_it_placed() {
        let dir = temp_dir("attachments-failed");
        let path = dir.join("動画作品");
        std::fs::create_dir_all(&path).unwrap();
        let (mut work, _) = video_work(&dir);
        let (rar, _) = attachment_on_disk(&dir, 2, "a.rar", b"rar body");
        work.pages.push(rar);

        assert!(write_work(&path, work).is_err());
        assert!(
            !dir.join("動画作品.files").exists(),
            "置いた添付ファイルとフォルダは取り除かれること"
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_rejected_write_places_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let (mut video, _) = video_work(dir.path());
        video.pages.push(attachment_on_disk(dir.path(), 2, "a.rar", b"rar").0);
        let comic = ScrapedWork {
            metadata: WorkMetadata::new("漫画", "https://example.com/1"),
            pages: vec![
                PageImage::in_memory(0, "001.png", TINY_PNG.to_vec()),
                PageImage::in_memory(1, "a.rar", b"rar".to_vec()),
            ],
        };

        for (name, work) in [("漫画.cbz", comic), ("動画", video)] {
            let path = dir.path().join(name);
            let placed = write_work_unless(&path, work, Some(staging.path()), &|| true).unwrap();
            assert!(!placed, "{name}");
            assert!(!path.exists() && !files_dir_for(&path).exists(), "{name}");
        }
        assert_eq!(std::fs::read_dir(staging.path()).unwrap().count(), 0);
    }

    /// `write`が作業フォルダに書き切ってから置くまでの間に、`path`に別の作品を置く。
    fn occupy_while_writing(
        path: &Path,
        staging: &Path,
        occupy: impl FnOnce(),
        write: impl FnOnce() -> anyhow::Result<()> + Send,
    ) -> anyhow::Result<()> {
        std::thread::scope(|scope| {
            let lock = crate::page_edit::lock_works();
            let writer = scope.spawn(write);
            while std::fs::read_dir(staging).unwrap().next().is_none() && !writer.is_finished() {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            assert!(!path.exists(), "ロックを取っている間は置かれない");
            occupy();
            drop(lock);
            writer.join().unwrap()
        })
    }

    #[test]
    fn a_new_work_never_replaces_one_that_appeared_while_writing() {
        use crate::model::WorkKind;

        for (kind, name) in [(WorkKind::Manga, "作品.cbz"), (WorkKind::Illustration, "作品")] {
            let dir = tempfile::tempdir().unwrap();
            let staging = tempfile::tempdir().unwrap();
            let path = dir.path().join(name);
            let (attachment, _) = attachment_on_disk(staging.path(), 1, "a.zip", b"zip");
            let work = |bytes: &[u8]| ScrapedWork {
                metadata: WorkMetadata::new("作品", "").kind(kind),
                pages: vec![PageImage::in_memory(0, "a.png", bytes.to_vec())],
            };
            let mut new = work(b"new");
            new.pages.push(attachment);
            // 書き終わりを見張れるよう、添付ファイルの一時ファイルとは別のフォルダにする。
            let writing = tempfile::tempdir().unwrap();

            let result = occupy_while_writing(
                &path,
                writing.path(),
                || match kind {
                    WorkKind::Manga => write_cbz_into(&path, &work(b"existing")).unwrap(),
                    _ => write_work_dir_into(&path, work(b"existing")).unwrap(),
                },
                || write_work_in(&path, new, Some(writing.path())),
            );
            assert!(result.is_err());
            assert_eq!(library::read_page(&path, 0).unwrap().bytes, b"existing");
            assert_eq!(
                std::fs::read_dir(dir.path()).unwrap().count(),
                1,
                "添付ファイルも残さない"
            );
            assert_eq!(std::fs::read_dir(writing.path()).unwrap().count(), 0);
        }
    }

    /// `作品.cbz`とフォルダ`作品`が並ぶと、`作品.files`を共有してしまう。
    #[test]
    fn a_new_work_never_lands_next_to_the_other_form_of_the_same_name() {
        use crate::model::WorkKind;

        for (kind, name, other_kind, other_name) in [
            (WorkKind::Manga, "作品.cbz", WorkKind::Illustration, "作品"),
            (WorkKind::Illustration, "作品", WorkKind::Manga, "作品.cbz"),
        ] {
            let dir = tempfile::tempdir().unwrap();
            let staging = tempfile::tempdir().unwrap();
            let writing = tempfile::tempdir().unwrap();
            let (path, other) = (dir.path().join(name), dir.path().join(other_name));
            let work = |kind: WorkKind, bytes: &[u8]| ScrapedWork {
                metadata: WorkMetadata::new("作品", "").kind(kind),
                pages: vec![PageImage::in_memory(0, "a.png", bytes.to_vec())],
            };
            let mut new = work(kind, b"new");
            new.pages.push(attachment_on_disk(staging.path(), 1, "a.zip", b"new").0);
            let files = dir.path().join("作品.files");
            let result = occupy_while_writing(
                &path,
                writing.path(),
                || {
                    match other_kind {
                        WorkKind::Manga => write_cbz_into(&other, &work(other_kind, b"existing")).unwrap(),
                        _ => write_work_dir_into(&other, work(other_kind, b"existing")).unwrap(),
                    }
                    std::fs::write(files.join("other.zip"), b"existing").unwrap();
                },
                || write_work_in(&path, new, Some(writing.path())),
            );
            assert!(result.is_err());
            assert!(!path.exists());
            assert_eq!(library::read_page(&other, 0).unwrap().bytes, b"existing");
            let left: Vec<_> = std::fs::read_dir(&files)
                .unwrap()
                .map(|e| e.unwrap().file_name())
                .collect();
            assert_eq!(left, ["other.zip"], "置いた添付ファイルだけを片付ける");
            assert_eq!(std::fs::read_dir(writing.path()).unwrap().count(), 0);
        }
    }

    /// 添付ファイルは作品より先に置くため、`作品.files`があっても衝突ではない。
    #[test]
    fn an_existing_files_dir_is_not_a_conflict() {
        let dir = tempfile::tempdir().unwrap();
        let files = dir.path().join("作品.files");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join("a.zip"), b"old").unwrap();
        let work = ScrapedWork {
            metadata: WorkMetadata::new("作品", ""),
            pages: vec![PageImage::in_memory(0, "a.png", b"p".to_vec())],
        };
        write_work(&dir.path().join("作品.cbz"), work).unwrap();
        assert_eq!(std::fs::read(files.join("a.zip")).unwrap(), b"old");
    }

    #[test]
    fn overwriting_is_explicit() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output.cbz");
        let work = |bytes: &[u8]| ScrapedWork {
            metadata: WorkMetadata::new("作品", ""),
            pages: vec![PageImage::in_memory(0, "a.png", bytes.to_vec())],
        };
        write_work(&path, work(b"old")).unwrap();
        assert!(write_work(&path, work(b"new")).is_err());
        assert_eq!(library::read_page(&path, 0).unwrap().bytes, b"old");
        overwrite_work_in(&path, work(b"new"), None).unwrap();
        assert_eq!(library::read_page(&path, 0).unwrap().bytes, b"new");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);

        let mut gallery = work(b"gallery");
        gallery.metadata.kind = crate::model::WorkKind::Illustration;
        overwrite_work_in(&dir.path().join("output"), gallery, None).unwrap();
        assert!(path.is_file() && dir.path().join("output").is_dir());
    }

    #[test]
    fn an_imported_cbz_never_replaces_one_that_appeared_while_writing() {
        let dir = tempfile::tempdir().unwrap();
        let staging = tempfile::tempdir().unwrap();
        let (src, path) = (staging.path().join("src.cbz"), dir.path().join("作品.cbz"));
        let writing = tempfile::tempdir().unwrap();
        let work = |bytes: &[u8]| ScrapedWork {
            metadata: WorkMetadata::new("作品", ""),
            pages: vec![PageImage::in_memory(0, "a.png", bytes.to_vec())],
        };
        write_cbz(&src, &work(b"new")).unwrap();
        let result = occupy_while_writing(
            &path,
            writing.path(),
            || write_cbz_into(&path, &work(b"existing")).unwrap(),
            || write_imported_cbz(&path, &src, &[], writing.path()),
        );
        assert!(result.is_err());
        assert_eq!(library::read_page(&path, 0).unwrap().bytes, b"existing");
        assert_eq!(std::fs::read_dir(writing.path()).unwrap().count(), 0);
    }

    #[test]
    fn write_work_dir_refuses_to_overwrite_an_existing_work() {
        let dir = temp_dir("work-dir-exists");
        let path = dir.join("動画作品");
        std::fs::create_dir_all(&path).unwrap();
        let (work, tmp_path) = video_work(&dir);

        assert!(write_work(&path, work).is_err());
        assert!(!tmp_path.exists(), "失敗時も一時ファイルは片付けられること");

        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn archive_work_dir_packs_the_folder_into_a_readable_zip() {
        let dir = temp_dir("archive-work-dir");
        let (work, _) = video_work(&dir);
        let path = dir.join("動画作品");
        write_work(&path, work).unwrap();

        let archive = dir.join("out.zip");
        let written = archive_work_dir(&path, File::create(&archive).unwrap()).unwrap();
        assert_eq!(written, std::fs::metadata(&archive).unwrap().len());

        // 中身はcbzと同じ構成なので、ライブラリの読み込みでそのまま開ける。
        let info = library::comic_info(&archive).unwrap();
        assert_eq!(info.title, "動画作品");
        assert_eq!(info.pages.len(), 2);
        assert!(info.pages[1].is_video);

        std::fs::remove_dir_all(&dir).ok();
    }

    /// 画像だけの作品は、漫画ならcbz、それ以外の種別ならフォルダにすること。
    #[test]
    fn image_works_are_saved_by_kind() {
        use crate::model::WorkKind;
        let dir = temp_dir("saved-by-kind");
        for (kind, name) in [
            (WorkKind::Manga, "作品.cbz"),
            (WorkKind::Illustration, "作品"),
            (WorkKind::Video, "作品"),
        ] {
            let work = ScrapedWork {
                metadata: WorkMetadata::new("作品", "https://example.com/").kind(kind),
                pages: vec![PageImage::in_memory(0, "001.png", TINY_PNG.to_vec())],
            };
            assert_eq!(output_name("作品", &work), name, "{kind:?}");

            let path = dir.join(format!("{kind:?}")).join(name);
            write_work(&path, work).unwrap();
            assert_eq!(path.is_dir(), kind != WorkKind::Manga, "{kind:?}");
            let entry = library::read_entry(&path).unwrap();
            assert_eq!((entry.kind, entry.page_count, entry.has_video), (kind, 1, false));
            assert!(entry.thumbnail.is_some());
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn page_entry_name_falls_back_to_jpg_for_unusable_extensions() {
        assert_eq!(page_entry_name(1, "a.PNG", 3), "001.PNG");
        assert_eq!(page_entry_name(12, "video.webm", 3), "012.webm");
        assert_eq!(page_entry_name(1, "a.jpg:large", 3), "001.jpg");
        assert_eq!(page_entry_name(1, "a.j?g", 3), "001.jpg");
        assert_eq!(page_entry_name(1, "noext", 3), "001.jpg");
    }

    #[test]
    fn work_folder_names_never_end_with_cbz() {
        let dir = temp_dir("work-dir-name");
        let (work, _) = video_work(&dir);
        assert_eq!(output_name("旧作品.CBZ", &work), "旧作品.CBZ_");
        assert_eq!(output_name("動画作品", &work), "動画作品");
        std::fs::remove_dir_all(&dir).ok();
    }

    /// 他ツール製cbzを想定し、ゼロ埋めなしの連番ファイル名
    /// (`page1.jpg`...`page10.jpg`)が辞書順ではなく自然順で並ぶことを
    /// 確認する(単純な辞書順だと `page1, page10, page11, page2, ...` の
    /// 順になってしまう)。
    #[test]
    fn pages_are_sorted_in_natural_order_not_lexical_order() {
        let dir = temp_dir("natural-order");
        let path = dir.join("test.cbz");

        let file = std::fs::File::create(&path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        for n in 1..=11 {
            zip.start_file(format!("page{n}.jpg"), options).unwrap();
            zip.write_all(TINY_PNG).unwrap();
        }
        zip.finish().unwrap();

        let (_title, pages) = library::open_work(&path).unwrap();
        let names: Vec<&str> = pages.iter().map(|p| p.file_name.as_str()).collect();
        assert_eq!(
            names,
            vec![
                "page1.jpg",
                "page2.jpg",
                "page3.jpg",
                "page4.jpg",
                "page5.jpg",
                "page6.jpg",
                "page7.jpg",
                "page8.jpg",
                "page9.jpg",
                "page10.jpg",
                "page11.jpg",
            ]
        );

        std::fs::remove_dir_all(&dir).ok();
    }

    /// ディレクトリエントリやページ以外の同梱ファイル(`Thumbs.db`等)が
    /// ページとして数えられないことを確認する。
    #[test]
    fn non_image_entries_are_not_counted_as_pages() {
        let dir = temp_dir("non-image-entries");
        let path = dir.join("test.cbz");

        let file = std::fs::File::create(&path).unwrap();
        let mut zip = ZipWriter::new(file);
        let options = SimpleFileOptions::default();
        zip.start_file("001.jpg", options).unwrap();
        zip.write_all(TINY_PNG).unwrap();
        zip.add_directory("images/", options).unwrap();
        zip.start_file("Thumbs.db", options).unwrap();
        zip.write_all(b"not an image").unwrap();
        zip.start_file("credits.txt", options).unwrap();
        zip.write_all(b"credits").unwrap();
        zip.finish().unwrap();

        let entry = library::read_entry(&path).unwrap();
        assert_eq!(entry.page_count, 1);

        std::fs::remove_dir_all(&dir).ok();
    }
}
