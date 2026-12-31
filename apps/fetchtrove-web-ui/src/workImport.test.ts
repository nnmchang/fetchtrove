import { describe, expect, it } from 'vitest'
import type { WorkKind } from './types'
import { addFiles, canStartNewWork, classifyForWork, newWorkDropError, parseTagInput, planImport, videoForThumbnail } from './workImport'

function file(name: string, folder?: string): File {
  const f = new File(['x'], name, { lastModified: 1 })
  Object.defineProperty(f, 'webkitRelativePath', { value: folder ? `${folder}/${name}` : '' })
  return f
}

describe('addFiles', () => {
  it('番号順に並べ、OSが作るファイルと同じファイルを除く', () => {
    const files = addFiles([file('10.jpg')], [file('2.jpg'), file('.DS_Store'), file('Thumbs.db'), file('10.jpg')])
    expect(files.map((f) => f.name)).toEqual(['2.jpg', '10.jpg'])
  })
})

describe('planImport', () => {
  it('画像・動画は1つの作品にまとめ、タイトルの初期値を決める', () => {
    expect(planImport([file('1.jpg', '作品'), file('2.jpg', '作品')])).toEqual({
      type: 'pages',
      title: '作品',
      attachments: 0,
    })
    expect(planImport([file('絵.v2.png')])).toMatchObject({ title: '絵.v2' })
    expect(planImport([file('a.jpg'), file('b.mp4'), file('c.mp3')])).toMatchObject({ attachments: 1 })
  })

  it('cbz・zipは1ファイルずつ登録し、他のファイルとは混ぜない', () => {
    expect(planImport([file('a.cbz'), file('b.ZIP')])).toEqual({ type: 'archives' })
    expect(planImport([file('a.cbz'), file('b.jpg')]).type).toBe('none')
    expect(planImport([file('a.txt')]).type).toBe('none')
    expect(planImport([])).toEqual({ type: 'none', reason: null })
  })
})

it('videoForThumbnail は静止画が無いときだけ、最初の動画を選ぶ', () => {
  expect(videoForThumbnail([file('a.txt'), file('b.mp4'), file('c.webm')])?.name).toBe('b.mp4')
  expect(videoForThumbnail([file('b.mp4'), file('c.jpg')])).toBeNull()
  expect(videoForThumbnail([file('a.cbz')])).toBeNull()
})

it('parseTagInput は区切りをそろえ、重複と空を除く', () => {
  expect(parseTagInput('a, b、a,\n c ,')).toEqual(['a', 'b', 'c'])
})

describe('classifyForWork', () => {
  const all = ['2.jpg', '1.jpg', 'a.mp4', 'b.cbz', 'c.mp3', '.DS_Store'].map((n) => file(n))
  const names = (kind: WorkKind, path: string) => {
    const r = classifyForWork({ kind, path }, all)
    return [r.pages, r.attachments, r.rejected].map((fs) => fs.map((f) => f.name))
  }

  it('コミックは画像だけを受け付ける', () => {
    expect(names('manga', '/a.cbz')).toEqual([['1.jpg', '2.jpg'], [], ['a.mp4', 'b.cbz', 'c.mp3']])
  })

  it('フォルダで保存された作品は、種別が漫画でもギャラリーとして扱う', () => {
    expect(names('manga', '/動画入り')).toEqual([['1.jpg', '2.jpg', 'a.mp4'], ['b.cbz', 'c.mp3'], []])
  })

  it('ギャラリーは動画もページにし、残りを添付する', () => {
    expect(names('illustration', '/a')).toEqual([['1.jpg', '2.jpg', 'a.mp4'], ['b.cbz', 'c.mp3'], []])
  })

  it('cbzのギャラリーでは動画を添付する', () => {
    expect(names('video', '/a.cbz')).toEqual([['1.jpg', '2.jpg'], ['a.mp4', 'b.cbz', 'c.mp3'], []])
  })
})

it('canStartNewWork は、それだけで新しい作品にできるcbz・zip・動画を選ぶ', () => {
  expect(['a.cbz', 'a.ZIP', 'a.mp4', 'a.mp3', 'a.txt'].filter(canStartNewWork)).toEqual(['a.cbz', 'a.ZIP', 'a.mp4'])
})

it('newWorkDropError は、複数の作品が混ざるフォルダと空のドロップを断る', () => {
  const two = [file('1.jpg', 'A'), file('1.jpg', 'B')]
  expect(newWorkDropError({ files: two, folderCount: 2 })).toBe('フォルダは1つずつドロップしてください。')
  expect(newWorkDropError({ files: [file('a.cbz', 'A'), file('b.cbz', 'B')], folderCount: 2 })).toBeNull()
  expect(newWorkDropError({ files: two, folderCount: 1 })).toBeNull()
  expect(newWorkDropError({ files: [], folderCount: 0 })).toBe('ファイルが見つかりませんでした。')
  expect(newWorkDropError({ files: [file('.DS_Store', 'A')], folderCount: 1 })).toBe('ファイルが見つかりませんでした。')
})
