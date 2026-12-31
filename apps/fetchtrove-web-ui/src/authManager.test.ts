import { beforeEach, expect, it, vi } from 'vitest'
import * as api from './api'
import { bootstrapAuth, clearMustChangePassword, impersonate, login, logout, stopImpersonating } from './authManager'
import { resetPageEditFailures } from './pageEditSave'
import { resetTrash } from './trashManager'
import type { CurrentUser } from './types'

const hooks = vi.hoisted(() => ({ unauthorized: () => {} }))
vi.mock('./api', () => ({
  onUnauthorized: (handler: () => void) => (hooks.unauthorized = handler),
  me: vi.fn(),
  login: vi.fn(),
  logout: vi.fn(),
  impersonateUser: vi.fn(),
  stopImpersonating: vi.fn(),
}))
vi.mock('./themeManager', () => ({ hydrateThemeFromAccount: vi.fn() }))
vi.mock('./trashManager', () => ({ resetTrash: vi.fn() }))
vi.mock('./pageEditSave', () => ({ resetPageEditFailures: vi.fn() }))

const admin = { id: 'admin', username: 'admin', impersonatedBy: null } as CurrentUser
const alice = { id: 'alice', username: 'alice', impersonatedBy: null } as CurrentUser

/** `action`の間に、前のユーザーの状態を何回消したか。 */
async function resetsDuring(action: () => unknown) {
  vi.mocked(resetTrash).mockClear()
  vi.mocked(resetPageEditFailures).mockClear()
  await action()
  const count = vi.mocked(resetTrash).mock.calls.length
  expect(resetPageEditFailures).toHaveBeenCalledTimes(count)
  return count
}

beforeEach(async () => {
  vi.mocked(api.login).mockResolvedValue(admin)
  await login('admin', 'pw')
})

it('ログアウト・セッション切れ・別のユーザーのログインで、前のユーザーの状態を消す', async () => {
  expect(await resetsDuring(logout)).toBe(1)
  vi.mocked(api.login).mockResolvedValue(alice)
  await login('alice', 'pw')
  expect(await resetsDuring(() => hooks.unauthorized())).toBe(1)
  await login('alice', 'pw')
  vi.mocked(api.me).mockResolvedValue(admin)
  expect(await resetsDuring(bootstrapAuth)).toBe(1)
})

it('代理ログインの開始と終了でも消す', async () => {
  vi.mocked(api.impersonateUser).mockResolvedValue({ ...alice, impersonatedBy: { id: 'admin', username: 'admin' } })
  expect(await resetsDuring(() => impersonate('alice'))).toBe(1)
  vi.mocked(api.stopImpersonating).mockResolvedValue(admin)
  expect(await resetsDuring(stopImpersonating)).toBe(1)
})

it('同じユーザーのままなら消さない', async () => {
  vi.mocked(api.me).mockResolvedValue({ ...admin })
  expect(await resetsDuring(bootstrapAuth)).toBe(0)
  expect(await resetsDuring(clearMustChangePassword)).toBe(0)
})
