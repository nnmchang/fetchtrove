// @vitest-environment jsdom
import { afterEach, describe, expect, it } from 'vitest'
import { installFileDropGuard, isExternalFileDrag, readDroppedFiles } from './fileDrop'

type FakeEntry = Partial<FileSystemFileEntry & FileSystemDirectoryEntry>

const fileEntry = (name: string): FakeEntry => ({
  name,
  isFile: true,
  isDirectory: false,
  file: (resolve: FileCallback) => resolve(new File(['x'], name)),
})

/** 本物と同じく、1回の`readEntries`で最大100件だけ返すフォルダ。 */
const folderEntry = (name: string, children: FakeEntry[]): FakeEntry => ({
  name,
  isFile: false,
  isDirectory: true,
  createReader: () => {
    let read = 0
    return {
      readEntries: (resolve: FileSystemEntriesCallback) => {
        const chunk = children.slice(read, read + 100)
        read += chunk.length
        setTimeout(() => resolve(chunk as FileSystemEntry[]))
      },
    }
  },
})

/** 本物と同じく、ドロップの処理が終わる(最初の`await`)と中身を読めなくなる。 */
function dataTransfer(items: { entry: FakeEntry | null; file?: File }[]): DataTransfer {
  let live = true
  queueMicrotask(() => {
    live = false
  })
  return {
    types: ['Files'],
    items: items.map(({ entry, file }) => ({
      kind: 'file',
      webkitGetAsEntry: () => (live ? entry : null),
      getAsFile: () => (live ? (file ?? null) : null),
    })),
  } as unknown as DataTransfer
}

// jsdomの`File`には`webkitRelativePath`が無い(ブラウザでは空文字)。
const paths = (files: File[]) => files.map((f) => f.webkitRelativePath ?? '')

describe('readDroppedFiles', () => {
  it('100件を超えるフォルダも全件読む', async () => {
    const children = Array.from({ length: 250 }, (_, i) => fileEntry(`${i}.jpg`))
    const dropped = await readDroppedFiles(dataTransfer([{ entry: folderEntry('作品', children) }]))
    expect(dropped.files).toHaveLength(250)
  })

  it('中のフォルダも読み、フォルダからの相対パスを付ける', async () => {
    const entry = folderEntry('作品', [folderEntry('sub', [fileEntry('1.jpg')]), fileEntry('0.jpg')])
    const dropped = await readDroppedFiles(dataTransfer([{ entry }]))
    expect(paths(dropped.files).sort()).toEqual(['作品/0.jpg', '作品/sub/1.jpg'])
    expect(dropped.folderCount).toBe(1)
  })

  it('ファイルだけなら相対パスを付けない', async () => {
    const dropped = await readDroppedFiles(dataTransfer([{ entry: fileEntry('a.jpg') }, { entry: fileEntry('b.jpg') }]))
    expect(dropped.files.map((f) => f.name)).toEqual(['a.jpg', 'b.jpg'])
    expect(paths(dropped.files)).toEqual(['', ''])
    expect(dropped.folderCount).toBe(0)
  })

  it('エントリを取れなければ、ファイルとして読む', async () => {
    const dropped = await readDroppedFiles(dataTransfer([{ entry: null, file: new File(['x'], 'a.jpg') }]))
    expect(dropped.files.map((f) => f.name)).toEqual(['a.jpg'])
  })
})

describe('installFileDropGuard', () => {
  let uninstall = () => {}
  afterEach(() => uninstall())
  const files = { types: ['Files'] } as unknown as DataTransfer
  const dragEvent = (type: string, data: DataTransfer) =>
    Object.assign(new Event(type, { bubbles: true, cancelable: true }), { dataTransfer: data })

  it('ページ内の画像のドラッグは、ファイルのドラッグとして扱わない', () => {
    uninstall = installFileDropGuard()
    expect(isExternalFileDrag(files)).toBe(true)
    window.dispatchEvent(new Event('dragstart'))
    expect(isExternalFileDrag(files)).toBe(false)
    window.dispatchEvent(new Event('dragend'))
    expect(isExternalFileDrag(files)).toBe(true)
    expect(isExternalFileDrag({ types: ['text/plain'] } as unknown as DataTransfer)).toBe(false)
  })

  it('ドラッグ中に元の画像が消えて dragend が届かなくても、次のポインター操作で戻る', () => {
    uninstall = installFileDropGuard()
    for (const type of ['pointermove', 'pointerdown']) {
      window.dispatchEvent(new Event('dragstart'))
      expect(isExternalFileDrag(files)).toBe(false)
      window.dispatchEvent(new Event(type))
      expect(isExternalFileDrag(files)).toBe(true)
    }
  })

  it('落とす場所を外したファイルを、ブラウザに開かせない', () => {
    uninstall = installFileDropGuard()
    for (const type of ['dragover', 'drop']) {
      const event = dragEvent(type, files)
      document.body.dispatchEvent(event)
      expect(event.defaultPrevented).toBe(true)
      const text = dragEvent(type, { types: ['text/plain'] } as unknown as DataTransfer)
      document.body.dispatchEvent(text)
      expect(text.defaultPrevented).toBe(false)
    }
  })
})
