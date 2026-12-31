import type { DroppedFiles } from './fileDrop'
import type { WorkEntry } from './types'

// 手元のファイルを作品として登録する画面(`ImportWorkModal`)の、選んだファイルの扱い。

const IMAGE = /\.(jpe?g|png|gif|webp|bmp|avif)$/i
const VIDEO = /\.(mp4|webm)$/i
const ARCHIVE = /\.(cbz|zip)$/i

export const isPageFile = (name: string) => IMAGE.test(name) || VIDEO.test(name)
export const isArchiveFile = (name: string) => ARCHIVE.test(name)
/** 動画を含む作品は、ページ送りではなくギャラリーで表示するため、漫画にはできない。 */
export const hasVideo = (files: File[]) => files.some((file) => VIDEO.test(file.name))

/** 並び替えに使う、選んだフォルダからの相対パス(ファイルだけを選んだときは名前)。 */
const pathOf = (file: File) => file.webkitRelativePath || file.name

// ページ番号が0埋めされていなくても、番号どおりに並べる(2.jpg → 10.jpg)。
const naturalCollator = new Intl.Collator('ja', { numeric: true })

/** `.DS_Store`・`._001.jpg`・`Thumbs.db`のような、OSが勝手に作るファイル。 */
const isSystemFile = (name: string) => name.startsWith('.') || /^(thumbs\.db|desktop\.ini)$/i.test(name)

/** 選んであるファイルに追加し、名前順に並べる(同じファイルは重ねない)。 */
export function addFiles(current: File[], added: Iterable<File>): File[] {
  const byKey = new Map(current.map((file) => [`${pathOf(file)}\n${file.size}\n${file.lastModified}`, file]))
  for (const file of added) {
    if (isSystemFile(file.name)) continue
    byKey.set(`${pathOf(file)}\n${file.size}\n${file.lastModified}`, file)
  }
  return [...byKey.values()].sort((a, b) => naturalCollator.compare(pathOf(a), pathOf(b)))
}

const stemOf = (name: string) => name.replace(/\.[^.]+$/, '')

export type ImportPlan =
  /** 登録できない(まだ何も選んでいなければ`reason`は`null`)。 */
  | { type: 'none'; reason: string | null }
  /** 画像・動画をまとめて1つの作品にする。`attachments`はページにできないファイルの数。 */
  | { type: 'pages'; title: string; attachments: number }
  /** cbz・zipを1ファイルずつ別の作品にする。 */
  | { type: 'archives' }

/** 選んだファイルから、どう登録するかと、タイトルの初期値を決める。 */
export function planImport(files: File[]): ImportPlan {
  if (files.length === 0) return { type: 'none', reason: null }
  const archives = files.filter((file) => isArchiveFile(file.name)).length
  if (archives === files.length) return { type: 'archives' }
  if (archives > 0) {
    return { type: 'none', reason: 'cbz・zipと他のファイルは、分けて登録してください。' }
  }
  const pages = files.filter((file) => isPageFile(file.name))
  if (pages.length === 0) {
    return { type: 'none', reason: '画像(jpg・png・gif・webp・bmp・avif)か動画(mp4・webm)を選んでください。' }
  }
  const folder = files[0].webkitRelativePath.split('/')[0]
  return { type: 'pages', title: folder || stemOf(pages[0].name), attachments: files.length - pages.length }
}

/** ドロップされたものを新しい作品として登録できない理由(登録できるなら`null`)。 */
export function newWorkDropError({ files, folderCount }: DroppedFiles): string | null {
  const added = addFiles([], files)
  if (added.length === 0) return 'ファイルが見つかりませんでした。'
  // 画像・動画はまとめて1つの作品になるため、別々の作品のフォルダが混ざってしまう。
  if (folderCount > 1 && planImport(added).type === 'pages') return 'フォルダは1つずつドロップしてください。'
  return null
}

/** 保存済みの作品に足せないファイルのうち、代わりに新しい作品として登録できるもの。 */
export const canStartNewWork = (name: string) => ARCHIVE.test(name) || VIDEO.test(name)

/**
 * 保存済みの作品に足すファイルを、ページ・添付ファイル・受け付けないものに分ける
 * (サーバーの`fetchtrove::append`と同じ規則)。コミックは画像だけを受け付ける。
 */
export function classifyForWork(
  work: Pick<WorkEntry, 'kind' | 'path'>,
  files: File[],
): { pages: File[]; attachments: File[]; rejected: File[] } {
  // 動画はcbzの中では他のプレイヤーで再生できないため、cbzの作品では添付ファイルにする。
  const isFolder = !/\.cbz$/i.test(work.path)
  // 漫画でもフォルダなら、動画を含むためにcbzにしなかった作品なので、コミックではない。
  const isComic = work.kind === 'manga' && !isFolder
  const pages: File[] = []
  const others: File[] = []
  for (const file of addFiles([], files)) {
    const isPage = IMAGE.test(file.name) || (isFolder && VIDEO.test(file.name))
    ;(isPage ? pages : others).push(file)
  }
  return isComic
    ? { pages, attachments: [], rejected: others }
    : { pages, attachments: others, rejected: [] }
}

/** サムネイルの元にする動画。静止画があれば、それがサムネイルになるので`null`。 */
export function videoForThumbnail(files: File[]): File | null {
  if (files.some((file) => IMAGE.test(file.name))) return null
  return files.find((file) => VIDEO.test(file.name)) ?? null
}

/** カンマ・読点・改行区切りのタグを配列にする。 */
export function parseTagInput(text: string): string[] {
  return [...new Set(text.split(/[,、\n]/).map((tag) => tag.trim()).filter(Boolean))]
}
