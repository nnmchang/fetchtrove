import { useState, type DragEvent, type HTMLAttributes } from 'react'

// 画面へドロップされたファイル・フォルダの読み取り。一覧・作品詳細・登録ダイアログで共有する。

export interface DroppedFiles {
  /** フォルダの中のファイルには、`<input webkitdirectory>`と同じ`webkitRelativePath`を付ける。 */
  files: File[]
  /** 直接ドロップされたフォルダの数。 */
  folderCount: number
}

function readAllEntries(folder: FileSystemDirectoryEntry): Promise<FileSystemEntry[]> {
  const reader = folder.createReader()
  const all: FileSystemEntry[] = []
  return new Promise((resolve, reject) => {
    // 1回では最大100件しか返らないため、空になるまで繰り返す。
    const next = () =>
      reader.readEntries((entries) => {
        if (entries.length === 0) resolve(all)
        else {
          all.push(...entries)
          next()
        }
      }, reject)
    next()
  })
}

/** `folder`は、`entry`があるフォルダのパス(直接ドロップされたものは空)。 */
async function readEntry(entry: FileSystemEntry, folder: string): Promise<File[]> {
  const path = folder + entry.name
  if (entry.isDirectory) {
    const files: File[] = []
    for (const child of await readAllEntries(entry as FileSystemDirectoryEntry)) {
      files.push(...(await readEntry(child, `${path}/`)))
    }
    return files
  }
  const file = await new Promise<File>((resolve, reject) => (entry as FileSystemFileEntry).file(resolve, reject))
  if (folder) Object.defineProperty(file, 'webkitRelativePath', { value: path })
  return [file]
}

export async function readDroppedFiles(data: DataTransfer): Promise<DroppedFiles> {
  // `await`した後は`DataTransfer`の中身が消えるため、先に全件分を取り出す。
  const items = [...data.items]
    .filter((item) => item.kind === 'file')
    .map((item) => ({ entry: item.webkitGetAsEntry(), file: item.getAsFile() }))
  const files: File[] = []
  for (const { entry, file } of items) {
    if (entry) files.push(...(await readEntry(entry, '')))
    else if (file) files.push(file)
  }
  return { files, folderCount: items.filter(({ entry }) => entry?.isDirectory).length }
}

let draggingInPage = false
const END_EVENTS = ['dragend', 'pointerdown', 'pointermove']

/**
 * パソコンからのファイルのドラッグか。ブラウザは、ページ内の画像(サムネイル)の
 * ドラッグにも`Files`を付けることがあるため、それは除く。
 */
export function isExternalFileDrag(data: DataTransfer): boolean {
  return !draggingInPage && data.types.includes('Files')
}

/**
 * ページ内のドラッグを見分けられるようにし、落とす場所を外したファイルをブラウザが
 * 開いて画面が移動するのを防ぐ。戻り値を呼ぶと外す。
 */
export function installFileDropGuard(): () => void {
  const start = () => {
    draggingInPage = true
  }
  const end = () => {
    draggingInPage = false
  }
  const block = (e: globalThis.DragEvent) => {
    if (e.defaultPrevented || !e.dataTransfer || !isExternalFileDrag(e.dataTransfer)) return
    e.preventDefault()
    e.dataTransfer.dropEffect = 'none'
  }
  window.addEventListener('dragstart', start, true)
  // ドラッグ中に元の画像が消える(一覧のスクロール等)と`dragend`が届かない。ポインターの
  // イベントはドラッグ中には起きないので、起きたら終わったとみなす。
  for (const type of END_EVENTS) window.addEventListener(type, end, true)
  window.addEventListener('dragover', block)
  window.addEventListener('drop', block)
  return () => {
    end()
    window.removeEventListener('dragstart', start, true)
    for (const type of END_EVENTS) window.removeEventListener(type, end, true)
    window.removeEventListener('dragover', block)
    window.removeEventListener('drop', block)
  }
}

/** ファイルを落とせる場所にする。`handlers`を要素に付ける。 */
export function useFileDrop(
  enabled: boolean,
  onDrop: (dropped: DroppedFiles) => void,
): {
  dragging: boolean
  handlers: Pick<HTMLAttributes<HTMLElement>, 'onDragOver' | 'onDragLeave' | 'onDrop'>
} {
  const [dragging, setDragging] = useState(false)
  /** 自分が受けるドラッグなら、`preventDefault`して`true`を返す。 */
  const accept = (e: DragEvent): boolean => {
    // 中にある別の落とす場所(一覧の中の作品詳細など)が受けたものは、そちらに任せる。
    // 伝播を止めると、外側が案内を消すきっかけを失うため、印(`defaultPrevented`)で見分ける。
    if (!enabled || e.isDefaultPrevented() || !isExternalFileDrag(e.dataTransfer)) return false
    e.preventDefault()
    return true
  }
  return {
    dragging: enabled && dragging,
    handlers: {
      onDragOver: (e) => setDragging(accept(e)),
      onDragLeave: (e) => {
        // 中の要素へ移っただけのときは、まだ外に出ていない。
        if (!(e.relatedTarget instanceof Node && e.currentTarget.contains(e.relatedTarget))) setDragging(false)
      },
      onDrop: (e) => {
        setDragging(false)
        if (!accept(e)) return
        readDroppedFiles(e.dataTransfer).then(onDrop, () => onDrop({ files: [], folderCount: 0 }))
      },
    },
  }
}
