/** 外部コンテンツのテキストとして画面に出す最大バイト数(これより後ろは読まない)。 */
export const EXTERNAL_TEXT_MAX_BYTES = 256 * 1024

/**
 * 外部リンクから保存したテキストファイルの中身を文字列にする。サーバーは文字コードを
 * 付けずに返すため、ここで判別する(BOMがあればそれに従い、無ければUTF-8として
 * 読めるか試し、読めなければ日本語のファイルに多いShift_JISとみなす)。
 * 先頭だけを取得した場合に末尾で文字が途中で切れていても、UTF-8の判定を誤らない
 * よう`stream`で読む。
 */
export function decodeText(bytes: Uint8Array): string {
  if (bytes[0] === 0xff && bytes[1] === 0xfe) return new TextDecoder('utf-16le').decode(bytes)
  if (bytes[0] === 0xfe && bytes[1] === 0xff) return new TextDecoder('utf-16be').decode(bytes)
  try {
    // UTF-8のBOMは`TextDecoder`が取り除く。
    return new TextDecoder('utf-8', { fatal: true }).decode(bytes, { stream: true })
  } catch {
    return new TextDecoder('shift_jis').decode(bytes)
  }
}
