//! ホストが集めた1作品分の成果物。cbzの書き出し([`crate::cbz`])が受け取る。

use std::io::Read;

pub use scraper_plugin_protocol::{ScraperError, WorkKind, WorkMetadata, WorkSummary};

/// 収集した1ページ分のデータ。
#[derive(Debug)]
pub struct PageImage {
    /// 0始まりのページ番号(cbz内でのファイル名の並び順に使用)。
    pub index: u32,
    /// 元のファイル名(拡張子の判定などに使用)。
    pub file_name: String,
    pub data: PageData,
}

/// ページの中身の置き場所。
///
/// 画像はメモリ上に持つが、動画は数百MB〜数GBになりうるため、ダウンロード中から
/// 一時ファイルへ書き出し、メモリには載せない。一時ファイルは値が破棄されると
/// 削除される(作品の書き出しで出力先へ移動した場合を除く)。
#[derive(Debug)]
pub enum PageData {
    Memory(Vec<u8>),
    File(tempfile::TempPath),
}

impl PageImage {
    /// メモリ上のバイト列から作る。
    pub fn in_memory(index: u32, file_name: impl Into<String>, bytes: Vec<u8>) -> Self {
        Self {
            index,
            file_name: file_name.into(),
            data: PageData::Memory(bytes),
        }
    }

    /// 動画ページ(拡張子で判定。[`crate::library::is_page_video_entry`]参照)か。
    pub fn is_video(&self) -> bool {
        crate::library::is_page_video_entry(&self.file_name)
    }

    /// 画像・動画のページとして作品に入れるものか(`false`ならrar・zip・mp3等の
    /// 添付ファイル)。拡張子で判断できなければ中身の先頭が画像かを調べ、画像なら
    /// 拡張子を中身に合わせる(`get.php`のようなURL由来の名前の画像を添付ファイルと
    /// 取り違えたり、ライブラリがページとして数えない拡張子で保存したりしないため)。
    fn settle_as_page(&mut self) -> bool {
        if crate::library::is_page_image_entry(&self.file_name) || self.is_video() {
            return true;
        }
        let Some(ext) = self.data.sniff_image_extension() else {
            return false;
        };
        self.file_name = std::path::Path::new(&self.file_name)
            .with_extension(ext)
            .to_string_lossy()
            .into_owned();
        true
    }
}

impl PageData {
    /// メモリ上にある場合のバイト列。
    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Memory(bytes) => Some(bytes),
            Self::File(_) => None,
        }
    }

    /// 中身のバイト数。
    pub fn len(&self) -> std::io::Result<u64> {
        match self {
            Self::Memory(bytes) => Ok(bytes.len() as u64),
            Self::File(path) => Ok(std::fs::metadata(path)?.len()),
        }
    }

    /// 中身が空か。
    pub fn is_empty(&self) -> std::io::Result<bool> {
        Ok(self.len()? == 0)
    }

    /// 中身の先頭から判断できる画像形式の拡張子(ライブラリがページとして扱う形式のみ)。
    fn sniff_image_extension(&self) -> Option<&'static str> {
        let mut head = Vec::with_capacity(64);
        self.reader().ok()?.take(64).read_to_end(&mut head).ok()?;
        let ext = image::guess_format(&head).ok()?.extensions_str().first().copied()?;
        crate::library::is_page_image_entry(&format!("page.{ext}")).then_some(ext)
    }

    /// 中身を先頭から読む。
    pub fn reader(&self) -> std::io::Result<Box<dyn Read + '_>> {
        match self {
            Self::Memory(bytes) => Ok(Box::new(bytes.as_slice())),
            Self::File(path) => Ok(Box::new(std::fs::File::open(path)?)),
        }
    }
}

/// 1回のスクレイピングで得られる成果物。
#[derive(Debug)]
pub struct ScrapedWork {
    pub metadata: WorkMetadata,
    pub pages: Vec<PageImage>,
}

impl ScrapedWork {
    /// 動画ページを含むか。
    pub fn has_video(&self) -> bool {
        self.pages.iter().any(PageImage::is_video)
    }

    /// 作品フォルダ(zipにまとめない素のフォルダ)として保存するか。`false`ならcbz。
    ///
    /// 本として読む作品([`WorkKind::Manga`])はcbz、画像・動画のサイトの作品
    /// (それ以外の種別)はフォルダにする。動画はcbzでは他のプレイヤーで再生
    /// できないため、動画を含む作品は種別によらずフォルダにする。
    pub fn saves_as_folder(&self) -> bool {
        self.metadata.kind != WorkKind::Manga || self.has_video()
    }

    /// ページ(画像・動画)以外の添付ファイル(rar・zip・mp3等)を取り出し、残った
    /// ページに連番を振り直す。添付ファイルはcbz・作品フォルダには入れず、作品の
    /// 隣の`<作品名>.files/`へ置く([`crate::cbz::write_work`]参照)。
    pub fn take_attachments(&mut self) -> Vec<PageImage> {
        let (mut pages, mut attachments) = (Vec::new(), Vec::new());
        for mut page in std::mem::take(&mut self.pages) {
            if page.settle_as_page() {
                pages.push(page);
            } else {
                attachments.push(page);
            }
        }
        for (index, page) in pages.iter_mut().enumerate() {
            page.index = index as u32;
        }
        for (index, attachment) in attachments.iter_mut().enumerate() {
            attachment.index = index as u32;
        }
        self.pages = pages;
        attachments
    }
}
