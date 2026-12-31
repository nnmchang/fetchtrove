import { describe, expect, it, vi } from 'vitest'
import { checkReleases, updateStatus } from './pluginUpdates'

const release = (version: string, ...assets: string[]) => ({ version, assets })

describe('checkReleases', () => {
  it('同じリポジトリは1回だけ調べ、一部が失敗しても残りを返す', async () => {
    const get = vi.fn((repo: string) =>
      repo === 'bob/b' ? Promise.reject(new Error('見つかりません')) : Promise.resolve(release('v2', 'a.wasm')),
    )
    expect(await checkReleases(['alice/a', null, 'bob/b', 'alice/a'], get)).toEqual({
      'alice/a': { release: release('v2', 'a.wasm') },
      'bob/b': { error: '見つかりません' },
    })
    expect(get).toHaveBeenCalledTimes(2)
  })
})

describe('updateStatus', () => {
  const plugin = { repo: 'alice/a', version: 'v1', asset: 'a.wasm' }

  it('導入済みの版と違えば更新あり、同じなら最新', () => {
    expect(updateStatus(plugin, { 'alice/a': { release: release('v2', 'a.wasm') } })).toEqual({
      kind: 'available',
      version: 'v2',
    })
    expect(updateStatus(plugin, { 'alice/a': { release: release('v1', 'a.wasm') } })).toEqual({ kind: 'latest' })
  })

  it('最新のリリースに同じファイルが無ければ、更新ありにしない', () => {
    expect(updateStatus(plugin, { 'alice/a': { release: release('v2', 'b.wasm') } })).toEqual({
      kind: 'failed',
      message: '最新のリリース(v2)にa.wasmがありません',
    })
  })

  it('確認に失敗したら理由を返し、確認していなければnull', () => {
    expect(updateStatus(plugin, { 'alice/a': { error: '制限中' } })).toEqual({ kind: 'failed', message: '制限中' })
    expect(updateStatus(plugin, {})).toBeNull()
    expect(updateStatus({ ...plugin, repo: null }, { 'alice/a': { error: '制限中' } })).toBeNull()
  })
})
