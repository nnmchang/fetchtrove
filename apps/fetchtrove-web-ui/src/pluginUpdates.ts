import type { PluginInfo, PluginRelease } from './types'

/** リポジトリの最新のリリースを調べた結果。 */
export type ReleaseCheck = { release: PluginRelease } | { error: string }

export type UpdateStatus =
  | { kind: 'latest' }
  | { kind: 'available'; version: string }
  | { kind: 'failed'; message: string }

/** 導入元のリポジトリごとに1回ずつ、最新のリリースを調べる。一部が失敗しても残りは続ける。 */
export async function checkReleases(
  repos: (string | null)[],
  getRelease: (repo: string) => Promise<PluginRelease>,
): Promise<Record<string, ReleaseCheck>> {
  const unique = [...new Set(repos.filter((repo) => repo !== null))]
  const checks = await Promise.all(
    unique.map(async (repo): Promise<[string, ReleaseCheck]> => {
      try {
        return [repo, { release: await getRelease(repo) }]
      } catch (e) {
        return [repo, { error: (e as Error).message }]
      }
    }),
  )
  return Object.fromEntries(checks)
}

/** 導入済みの版と調べた結果を比べる。導入元が無いか、まだ調べていなければ`null`。 */
export function updateStatus(
  plugin: Pick<PluginInfo, 'repo' | 'version' | 'asset'>,
  checks: Record<string, ReleaseCheck>,
): UpdateStatus | null {
  const check = plugin.repo === null ? undefined : checks[plugin.repo]
  if (!check) return null
  if ('error' in check) return { kind: 'failed', message: check.error }
  const { version, assets } = check.release
  if (version === plugin.version) return { kind: 'latest' }
  if (plugin.asset !== null && !assets.includes(plugin.asset)) {
    return { kind: 'failed', message: `最新のリリース(${version})に${plugin.asset}がありません` }
  }
  return { kind: 'available', version }
}
