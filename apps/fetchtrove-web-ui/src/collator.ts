// 日本語ロケールでの文字列比較器を使い回すための共有インスタンス。
// `String.prototype.localeCompare(str, 'ja')`は呼び出しのたびに内部で
// ICUのCollatorを構築し直すため、数千件規模の一覧をソートするたびに
// 呼ぶと無視できないコスト(数百ms〜秒オーダー)になる。`Intl.Collator`
// インスタンス自体を1つ作って使い回すことで、比較のたびの構築コストを
// 避ける(挙動は`localeCompare(str, 'ja')`と同じ)。
export const jaCollator = new Intl.Collator('ja')
