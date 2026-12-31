import { describe, expect, it, vi } from 'vitest'
import { PluginConflictError } from './api'
import { installEach, installWithConfirm } from './pluginInstall'

const installed = { name: 'x', version: 'v1' }

describe('installWithConfirm', () => {
  it('衝突しなければ確認せずに導入する', async () => {
    const confirm = vi.fn()
    expect(await installWithConfirm(async () => installed, confirm)).toBe(installed)
    expect(confirm).not.toHaveBeenCalled()
  })

  it('衝突したら、確認できたときだけ置き換える', async () => {
    const install = vi.fn(async (replace: boolean) => {
      if (!replace) throw new PluginConflictError('同じ名前があります')
      return installed
    })
    expect(await installWithConfirm(install, () => false)).toBeNull()
    expect(install.mock.calls).toEqual([[false]])
    expect(await installWithConfirm(install, () => true)).toBe(installed)
    expect(install).toHaveBeenLastCalledWith(true)
  })

  it('衝突以外の失敗はそのまま伝える', async () => {
    const confirm = vi.fn()
    await expect(installWithConfirm(() => Promise.reject(new Error('通信エラー')), confirm)).rejects.toThrow('通信エラー')
    expect(confirm).not.toHaveBeenCalled()
  })
})

describe('installEach', () => {
  const plugin = (asset: string) => ({ name: asset.replace('.wasm', ''), version: 'v1' })

  it('選んだものを順に導入し、断られたものは飛ばす', async () => {
    const install = vi.fn(async (asset: string, replace: boolean) => {
      if (asset === 'b.wasm' && !replace) throw new PluginConflictError('同じ名前があります')
      return plugin(asset)
    })
    expect(await installEach(['a.wasm', 'b.wasm', 'c.wasm'], install, () => false)).toBe(
      'a v1、c v1 を導入しました。すぐに使えます。',
    )
    expect(await installEach(['b.wasm'], install, () => false)).toBeNull()
  })

  it('1つ失敗しても残りを導入し、両方を伝える', async () => {
    const install = async (asset: string) => {
      if (asset === 'a.wasm') throw new Error('壊れています')
      return plugin(asset)
    }
    await expect(installEach(['a.wasm', 'b.wasm'], install, () => true)).rejects.toThrow(
      'b v1 を導入しました。すぐに使えます。\na.wasm: 壊れています',
    )
  })
})
