// @vitest-environment jsdom
import { beforeEach, describe, expect, it, vi } from 'vitest'
import * as api from './api'
import { applyAppendedFiles } from './libraryManager'
import {
  cancelSave,
  confirmLeave,
  discardStaged,
  getWorkAppendState,
  hasStagedFiles,
  hasUnsaved,
  saveStaged,
  setPageEditDirty,
  stageFiles,
  unstageFile,
} from './workAppendManager'

vi.mock('./api', () => ({ appendToWork: vi.fn() }))
vi.mock('./libraryManager', () => ({ applyAppendedFiles: vi.fn() }))

const comic = { path: '/lib/a.cbz', title: 'A', kind: 'manga' as const }
const gallery = { path: '/lib/g', title: 'G', kind: 'illustration' as const }
const file = (name: string) => new File(['x'], name, { lastModified: 1 })
const names = (files: File[]) => files.map((f) => f.name)
const result = { pageCount: 3, addedPages: 1, addedAttachments: 0, thumbnailChanged: false }
const appendToWork = vi.mocked(api.appendToWork)

/** 送信を、中止されるか`finish`を呼ぶまで終わらせない。 */
function pendingSave() {
  let finish = () => {}
  let sent = () => {}
  appendToWork.mockImplementation(
    (_path, _files, _requestId, onProgress, signal) =>
      new Promise((resolve, reject) => {
        sent = () => onProgress(1)
        finish = () => resolve(result)
        signal.addEventListener('abort', () => reject(new Error('中止しました')))
      }),
  )
  return { finish: () => finish(), sent: () => sent() }
}

/** 今ページを閉じようとしたら、確認が出るか。 */
const prevented = () => {
  const event = new Event('beforeunload', { cancelable: true })
  window.dispatchEvent(event)
  return event.defaultPrevented
}

beforeEach(() => {
  discardStaged()
  setPageEditDirty(false)
  vi.resetAllMocks()
})

describe('stageFiles', () => {
  it('続けて足すと番号順にまとめ、同じファイルは重ねない', () => {
    stageFiles(comic, [file('10.png')])
    stageFiles(comic, [file('2.png'), file('10.png')])
    expect(names(getWorkAppendState().pages)).toEqual(['2.png', '10.png'])
  })

  it('受け付けないファイルは、直近のドロップの分だけを残す', () => {
    stageFiles(comic, [file('a.zip')])
    expect(hasUnsaved()).toBe(false)
    stageFiles(comic, [file('1.png'), file('b.mp3')])
    expect(names(getWorkAppendState().rejected)).toEqual(['b.mp3'])
    expect(hasUnsaved()).toBe(true)
  })

  it('空のドロップでは理由を出し、仮登録は変えない', () => {
    stageFiles(comic, [file('1.png')])
    stageFiles(comic, [])
    expect(getWorkAppendState().error).toBe('ファイルが見つかりませんでした。')
    expect(names(getWorkAppendState().pages)).toEqual(['1.png'])
  })

  it('別の作品の仮登録は、確認してから置き換える', () => {
    stageFiles(comic, [file('1.png')])
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    stageFiles(gallery, [file('2.png')])
    expect(getWorkAppendState().work?.path).toBe(comic.path)
    confirm.mockReturnValue(true)
    stageFiles(gallery, [file('2.png')])
    expect(getWorkAppendState().work?.path).toBe(gallery.path)
    expect(names(getWorkAppendState().pages)).toEqual(['2.png'])
  })
})

describe('saveStaged', () => {
  it('ページ、添付ファイルの順に送り、成功したら空にして一覧へ反映する', async () => {
    appendToWork.mockResolvedValue(result)
    const { savedRevision } = getWorkAppendState()
    stageFiles(gallery, [file('a.zip'), file('b.png')])
    await saveStaged()
    expect(appendToWork.mock.calls[0][0]).toBe(gallery.path)
    expect(names(appendToWork.mock.calls[0][1])).toEqual(['b.png', 'a.zip'])
    expect(applyAppendedFiles).toHaveBeenCalledWith(gallery.path, result)
    expect(getWorkAppendState()).toMatchObject({ pages: [], attachments: [], progress: null, savedRevision: savedRevision + 1 })
    expect(hasUnsaved()).toBe(false)
  })

  it('失敗したら理由を出し、そのままやり直せる', async () => {
    appendToWork.mockRejectedValueOnce(new Error('作品が見つかりません')).mockResolvedValueOnce(result)
    stageFiles(comic, [file('1.png')])
    await saveStaged()
    expect(getWorkAppendState()).toMatchObject({ error: '作品が見つかりません', progress: null })
    expect(names(getWorkAppendState().pages)).toEqual(['1.png'])
    await saveStaged()
    expect(hasUnsaved()).toBe(false)
  })

  it('保存中は、仮登録を変えず、重ねて送らない', async () => {
    const pending = pendingSave()
    stageFiles(comic, [file('1.png')])
    const saving = saveStaged()
    stageFiles(comic, [file('2.png')])
    unstageFile(getWorkAppendState().pages[0])
    void saveStaged()
    expect(names(getWorkAppendState().pages)).toEqual(['1.png'])
    expect(appendToWork).toHaveBeenCalledTimes(1)
    pending.finish()
    await saving
  })

  it('中止すると、仮登録を残して送信だけを止める', async () => {
    pendingSave()
    stageFiles(comic, [file('1.png')])
    const saving = saveStaged()
    cancelSave()
    await saving
    expect(getWorkAppendState()).toMatchObject({ error: null, progress: null })
    expect(names(getWorkAppendState().pages)).toEqual(['1.png'])
  })

  it('送信が終わった後は中止できず、移動しても保存を続ける', async () => {
    const confirm = vi.spyOn(window, 'confirm')
    const pending = pendingSave()
    stageFiles(comic, [file('1.png')])
    const saving = saveStaged()
    pending.sent()
    cancelSave()
    expect(confirmLeave(gallery.path)).toBe(true)
    expect(confirm).not.toHaveBeenCalled()
    expect(appendToWork.mock.calls[0][4].aborted).toBe(false)
    expect(getWorkAppendState().progress).toBe(1)
    pending.finish()
    await saving
    expect(applyAppendedFiles).toHaveBeenCalledWith(comic.path, result)
    expect(hasUnsaved()).toBe(false)
  })

  it('同じ内容のやり直しは同じIDで、内容を変えたら別のIDで送る', async () => {
    appendToWork.mockRejectedValue(new Error('サーバーに送信できませんでした'))
    stageFiles(comic, [file('1.png')])
    await saveStaged()
    await saveStaged()
    stageFiles(comic, [file('2.png')])
    await saveStaged()
    const ids = appendToWork.mock.calls.map((call) => call[2])
    expect(ids[0]).toBeTruthy()
    expect(ids[1]).toBe(ids[0])
    expect(ids[2]).not.toBe(ids[0])
  })

  it('保存中に破棄した後の仮登録を、前の送信の結果で変えない', async () => {
    pendingSave()
    stageFiles(comic, [file('1.png')])
    const saving = saveStaged()
    discardStaged()
    stageFiles(gallery, [file('2.png')])
    await saving
    expect(getWorkAppendState()).toMatchObject({ error: null, work: { path: gallery.path } })
    expect(names(getWorkAppendState().pages)).toEqual(['2.png'])
  })
})

it('confirmLeave は、別の作品へ移るときだけ確認し、OKなら破棄する', () => {
  const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
  expect(confirmLeave(null)).toBe(true)
  stageFiles(comic, [file('1.png')])
  expect(confirmLeave(comic.path)).toBe(true)
  expect(confirm).not.toHaveBeenCalled()

  expect(confirmLeave(gallery.path)).toBe(false)
  expect(confirm).toHaveBeenCalledWith('保存していないファイルがあります。破棄しますか?')
  expect(hasUnsaved()).toBe(true)
  confirm.mockReturnValue(true)
  expect(confirmLeave(null)).toBe(true)
  expect(hasUnsaved()).toBe(false)
})

it('仮登録がある間だけ、ページを閉じる前に確認する', () => {
  expect(prevented()).toBe(false)
  stageFiles(comic, [file('1.png')])
  expect(prevented()).toBe(true)
  discardStaged()
  expect(prevented()).toBe(false)
})

describe('ページの編集', () => {
  it('保存していない間だけ、移動・再読み込みの前に確認する', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    setPageEditDirty(true)
    expect(hasUnsaved()).toBe(true)
    expect(hasStagedFiles()).toBe(false)
    expect(prevented()).toBe(true)
    expect(confirmLeave(null)).toBe(false)
    expect(confirm).toHaveBeenCalledWith('保存していないページの変更があります。破棄しますか?')
    confirm.mockReturnValue(true)
    expect(confirmLeave(null)).toBe(true)

    confirm.mockClear()
    setPageEditDirty(false)
    expect(hasUnsaved()).toBe(false)
    expect(prevented()).toBe(false)
    expect(confirmLeave(null)).toBe(true)
    expect(confirm).not.toHaveBeenCalled()
  })

  it('保存中は、保存が続くことを示して確認する', () => {
    const confirm = vi.spyOn(window, 'confirm').mockReturnValue(false)
    setPageEditDirty(true, true)
    expect(confirmLeave(null)).toBe(false)
    expect(confirm).toHaveBeenCalledWith('ページの変更を保存しています。結果を待たずに移動しますか?')
  })

  it('仮登録したファイルの有無は、ページの編集と別に分かる', () => {
    stageFiles(comic, [file('1.png')])
    expect(hasStagedFiles()).toBe(true)
  })
})
