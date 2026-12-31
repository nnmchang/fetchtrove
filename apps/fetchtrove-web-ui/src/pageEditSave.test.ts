import { beforeEach, expect, it, vi } from 'vitest'
import * as api from './api'
import { applyAppendedFiles } from './libraryManager'
import {
  dismissPageEditFailure,
  getPageEditFailures,
  leavePageEdit,
  resetPageEditFailures,
  runningPageEdit,
  savePageEdit,
  trackSettingsSave,
} from './pageEditSave'

vi.mock('./api', async (original) => ({
  ApiError: (await original<typeof import('./api')>()).ApiError,
  editWorkPages: vi.fn(),
}))
vi.mock('./libraryManager', () => ({ applyAppendedFiles: vi.fn() }))

const editWorkPages = vi.mocked(api.editWorkPages)
const edit = { path: '/lib/a.cbz', title: 'A', version: 'v1', expected: ['1', '2'], order: ['2'] }
const result = { pageCount: 1, thumbnailChanged: true }

beforeEach(() => {
  vi.resetAllMocks()
  for (const { id } of getPageEditFailures()) dismissPageEditFailure(id)
})

it('保存している間だけ、その作品の保存を待てる', async () => {
  let finish = () => {}
  editWorkPages.mockReturnValue(new Promise((resolve) => (finish = () => resolve(result))))
  const saving = savePageEdit(edit)
  const waiting = runningPageEdit(edit.path)
  expect(waiting).toBeDefined()
  expect(runningPageEdit('/lib/b.cbz')).toBeUndefined()
  await vi.waitFor(() => expect(editWorkPages).toHaveBeenCalled())
  finish()
  await saving
  await waiting
  expect(runningPageEdit(edit.path)).toBeUndefined()
  expect(applyAppendedFiles).toHaveBeenCalledWith(edit.path, result)
})

it('編集画面が開いていれば、失敗は呼び出し元にだけ伝える', async () => {
  editWorkPages.mockRejectedValue(new Error('空き容量がありません'))
  await expect(savePageEdit(edit)).rejects.toThrow('空き容量がありません')
  expect(runningPageEdit(edit.path)).toBeUndefined()
  expect(getPageEditFailures()).toEqual([])
})

it('離れた後の失敗は、作品ごとに閉じるまで残す', async () => {
  editWorkPages
    .mockRejectedValueOnce(new Error('空き容量がありません'))
    .mockRejectedValueOnce(new api.ApiError('読み込み直してください', 409))
  const first = savePageEdit(edit)
  leavePageEdit()
  const waiting = runningPageEdit(edit.path)
  await expect(first).rejects.toThrow()
  // 失敗しても、待っている側は続けられる。
  await waiting
  const second = savePageEdit({ ...edit, path: '/lib/b.cbz', title: 'B' })
  leavePageEdit()
  await expect(second).rejects.toThrow()
  expect(getPageEditFailures()).toMatchObject([
    { title: 'A', message: '空き容量がありません' },
    { title: 'B', message: '作品の内容が変わっています。開き直してから、もう一度編集してください。' },
  ])
  dismissPageEditFailure(getPageEditFailures()[0].id)
  expect(getPageEditFailures()).toMatchObject([{ title: 'B' }])
})

it('読書位置の保存がすべて終わってから送り、その失敗では止まらない', async () => {
  editWorkPages.mockResolvedValue(result)
  let fail = () => {}
  let finish = () => {}
  trackSettingsSave(edit.path, new Promise((_, reject) => (fail = () => reject(new Error('失敗')))))
  trackSettingsSave(edit.path, new Promise((resolve) => (finish = () => resolve())))
  const saving = savePageEdit(edit)
  finish()
  await new Promise((resolve) => setTimeout(resolve))
  expect(editWorkPages).not.toHaveBeenCalled()
  fail()
  await saving
  expect(editWorkPages).toHaveBeenCalledWith(edit.path, 'v1', ['1', '2'], ['2'])
})

it('ユーザーが替わったら失敗の案内を消し、前のユーザーの保存が後で失敗しても出さない', async () => {
  let fail = () => {}
  editWorkPages
    .mockRejectedValueOnce(new Error('前の失敗'))
    .mockReturnValueOnce(new Promise((_, reject) => (fail = () => reject(new Error('後の失敗')))))
  const first = savePageEdit(edit)
  leavePageEdit()
  await expect(first).rejects.toThrow()
  expect(getPageEditFailures()).toHaveLength(1)

  const second = savePageEdit(edit)
  resetPageEditFailures()
  expect(getPageEditFailures()).toEqual([])
  // 画面は、ユーザーが替わった後に閉じる。
  leavePageEdit()
  await vi.waitFor(() => expect(editWorkPages).toHaveBeenCalledTimes(2))
  fail()
  await expect(second).rejects.toThrow('後の失敗')
  expect(getPageEditFailures()).toEqual([])
})

it('読書位置の保存が返らなくても、10秒待ったら送る', async () => {
  vi.useFakeTimers()
  try {
    editWorkPages.mockResolvedValue(result)
    trackSettingsSave('/lib/hung.cbz', new Promise(() => {}))
    const saving = savePageEdit({ ...edit, path: '/lib/hung.cbz' })
    await vi.advanceTimersByTimeAsync(9_900)
    expect(editWorkPages).not.toHaveBeenCalled()
    await vi.advanceTimersByTimeAsync(200)
    expect(editWorkPages).toHaveBeenCalledTimes(1)
    await saving
  } finally {
    vi.useRealTimers()
  }
})
