//! PDFの各ページに描画されている画像を、ページ画像として取り出す。
//!
//! プラグインは「PDFのURLを返す」だけで([`scraper_plugin_protocol::Outcome::Pdf`])、
//! PDFの取得と画像の取り出しはホストが行う。
//!
//! 想定しているのは、各ページの内容ストリームが1個の画像XObjectを等倍に配置して
//! 描画するだけ(`... /I<n> Do`)の構成のPDFで、画像自体が `DCTDecode`(JPEG)のまま
//! 埋め込まれているもの。その場合、該当XObjectの生ストリームバイト列がそのまま
//! 有効なJPEGファイルになるため、PDFのレンダリング(ラスタライズ)は行わず、
//! ページごとに描画されている画像XObjectのバイト列を直接取り出すだけで済む。

use lopdf::content::Content;
use lopdf::{Dictionary, Document, ObjectId};

use crate::model::{PageImage, ScraperError};

/// PDFをページ順に走査し、各ページに描画されている画像XObjectの生バイト列を
/// そのままページ画像として取り出す。1ページ抽出できなくても作品全体は失敗に
/// せず、該当ページだけ欠ける(連番は詰める)。
pub fn extract_page_images(pdf_bytes: &[u8]) -> Result<Vec<PageImage>, ScraperError> {
    let doc =
        Document::load_mem(pdf_bytes).map_err(|e| ScraperError::Parse(format!("PDFの解析に失敗しました: {e}")))?;

    let mut pages = Vec::new();
    for (_page_num, page_id) in doc.get_pages() {
        let Some(image_name) = last_drawn_image_name(&doc, page_id) else {
            continue;
        };
        if let Ok(bytes) = extract_image_bytes(&doc, page_id, &image_name) {
            let index = pages.len() as u32;
            let file_name = format!("{index}.{}", detect_image_ext(&bytes));
            pages.push(PageImage::in_memory(index, file_name, bytes));
        }
    }
    Ok(pages)
}

/// ページの内容ストリームを解釈し、`Do` 演算子で描画されている画像
/// XObjectの名前を返す。複数回描画されている場合は、最後(最前面)に
/// 描画されたものを採用する。
fn last_drawn_image_name(doc: &Document, page_id: ObjectId) -> Option<Vec<u8>> {
    let content_bytes = doc.get_page_content(page_id).ok()?;
    let content = Content::decode(&content_bytes).ok()?;

    content
        .operations
        .iter()
        .filter(|op| op.operator == "Do")
        .filter_map(|op| op.operands.first()?.as_name().ok().map(<[u8]>::to_vec))
        .next_back()
}

/// ページのリソース辞書から、指定した名前の画像XObjectの生ストリーム
/// バイト列を取り出す(`DCTDecode`のJPEGのままなら、そのまま有効なJPEGファイル)。
fn extract_image_bytes(doc: &Document, page_id: ObjectId, image_name: &[u8]) -> Result<Vec<u8>, ScraperError> {
    // `/Resources` はページに直接埋め込まれた辞書のこともあれば、間接参照のことも
    // あり、後者は `get_page_resources` が返す最初の要素には含まれず、2番目の
    // `resource_ids`(ページ自身と継承元 `/Parent` チェーン双方の間接参照先)経由で
    // のみ辿れるため、両方から候補の辞書を集めて探す。
    let (direct_resources, resource_ids) = doc
        .get_page_resources(page_id)
        .map_err(|e| ScraperError::Parse(e.to_string()))?;

    let mut resource_dicts: Vec<&Dictionary> = direct_resources.into_iter().collect();
    for id in &resource_ids {
        if let Ok(dict) = doc.get_dictionary(*id) {
            resource_dicts.push(dict);
        }
    }

    let image_ref = resource_dicts
        .iter()
        .find_map(|dict| {
            let xobjects = dict.get(b"XObject").and_then(|o| o.as_dict()).ok()?;
            xobjects.get(image_name).and_then(|o| o.as_reference()).ok()
        })
        .ok_or_else(|| {
            ScraperError::Parse(format!(
                "画像XObject '{}' が見つかりません",
                String::from_utf8_lossy(image_name)
            ))
        })?;

    let stream = doc
        .get_object(image_ref)
        .and_then(|o| o.as_stream())
        .map_err(|e| ScraperError::Parse(e.to_string()))?;
    Ok(stream.content.clone())
}

fn detect_image_ext(bytes: &[u8]) -> &'static str {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        "png"
    } else {
        // JPEG(DCTDecode)を既定とする。
        "jpg"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_image_ext_recognizes_png_signature_and_defaults_to_jpg() {
        assert_eq!(detect_image_ext(&[0x89, b'P', b'N', b'G', 0, 0, 0, 0]), "png");
        assert_eq!(detect_image_ext(&[0xFF, 0xD8, 0xFF, 0xE0]), "jpg");
        assert_eq!(detect_image_ext(&[]), "jpg");
    }

    #[test]
    fn a_body_that_is_not_a_pdf_is_a_parse_error() {
        assert!(matches!(extract_page_images(b"not a pdf"), Err(ScraperError::Parse(_))));
    }
}
