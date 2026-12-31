// @vitest-environment jsdom
import { act, createElement, useEffect } from 'react'
import { createRoot } from 'react-dom/client'
import { beforeAll, beforeEach, expect, it, vi } from 'vitest'
import * as api from './api'
import { loadUserFolders, useUserFolders } from './userFolders'

vi.mock('./api', () => ({ listFolders: vi.fn() }))
const listFolders = vi.mocked(api.listFolders)

let state: ReturnType<typeof useUserFolders>

beforeAll(() => {
  vi.stubGlobal('IS_REACT_ACT_ENVIRONMENT', true)
  const Probe = () => {
    const current = useUserFolders()
    useEffect(() => {
      state = current
    }, [current])
    return null
  }
  act(() => createRoot(document.createElement('div')).render(createElement(Probe)))
})

beforeEach(() => {
  listFolders.mockReset()
})

it('名前の自然順に並べる', async () => {
  listFolders.mockResolvedValueOnce(['自炊10', '自炊2', 'abc'])
  await act(async () => loadUserFolders('/lib'))
  expect(state).toEqual({ dir: '/lib', folders: ['abc', '自炊2', '自炊10'] })
})

it('ライブラリを切り替えた後に届いた、前のライブラリの応答は捨てる', async () => {
  let finish = (_names: string[]) => {}
  listFolders.mockImplementationOnce(() => new Promise((resolve) => (finish = resolve)))
  let first = Promise.resolve()
  act(() => {
    first = loadUserFolders('/a')
  })
  // 前のライブラリのフォルダを、別のライブラリのものとして出さない。
  expect(state).toEqual({ dir: '/a', folders: [] })
  listFolders.mockResolvedValueOnce(['b'])
  await act(async () => loadUserFolders('/b'))
  await act(async () => {
    finish(['a'])
    await first
  })
  expect(state).toEqual({ dir: '/b', folders: ['b'] })
})

it('読み直しに失敗したら、同じライブラリの一覧は残す', async () => {
  listFolders.mockResolvedValueOnce(['F'])
  await act(async () => loadUserFolders('/lib'))
  listFolders.mockRejectedValueOnce(new Error('通信エラー'))
  await act(async () => loadUserFolders('/lib'))
  expect(state.folders).toEqual(['F'])
})
