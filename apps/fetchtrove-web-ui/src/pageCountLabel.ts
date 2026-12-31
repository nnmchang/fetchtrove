/** 一覧・詳細に出すページ数の表示。画像の無い作品(音声・本文だけの投稿等)は
 * 「0ページ」だと取得に失敗したように見えるため「画像なし」と出す。 */
export function pageCountLabel(pageCount: number): string {
  return pageCount > 0 ? `${pageCount}ページ` : '画像なし'
}
