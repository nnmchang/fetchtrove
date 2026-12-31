import { Plus, Puzzle } from 'lucide-react'
import { useCallback, useEffect, useState, type CSSProperties } from 'react'
import { getPluginRelease, getPlugins, installPlugin, uninstallPlugin, uploadPlugin } from '../api'
import { DefaultTemplateCard, GithubTokenCard } from '../components/plugins/CommonSettings'
import InstallForm from '../components/plugins/InstallForm'
import Notice from '../components/plugins/Notice'
import PluginTable from '../components/plugins/PluginTable'
import { cardStyle, saveButtonStyle } from '../components/plugins/styles'
import Modal from '../components/ui/Modal'
import { PLUGINS_CHANGED_EVENT, installEach } from '../pluginInstall'
import { checkReleases, updateStatus, type ReleaseCheck } from '../pluginUpdates'
import { buttonStyle, pageContentStyle } from '../styles'
import type { PluginRelease, PluginsState } from '../types'

export default function AdminPluginsPage() {
  useEffect(() => {
    document.title = 'プラグイン - FetchTrove'
  }, [])

  const [state, setState] = useState<PluginsState | null>(null)
  const [error, setError] = useState<string | null>(null)

  const refresh = useCallback(async () => {
    try {
      setState(await getPlugins())
      setError(null)
    } catch (e) {
      setError((e as Error).message)
    }
  }, [])

  useEffect(() => {
    getPlugins()
      .then(setState)
      .catch((e) => setError((e as Error).message))
  }, [])

  const [busy, setBusy] = useState(false)
  const [notice, setNotice] = useState<{ text: string; error: boolean } | null>(null)

  // 導入・更新・削除は1つずつ行う(完了するまで、ほかのボタンは押せない)。
  const run = async (progress: string, action: () => Promise<string | null>) => {
    setBusy(true)
    setNotice({ text: progress, error: false })
    try {
      const done = await action()
      setNotice(done === null ? null : { text: done, error: false })
      return done !== null
    } catch (e) {
      setNotice({ text: (e as Error).message, error: true })
      return false
    } finally {
      // 複数の導入では、一部だけ成功して失敗になることもある。
      window.dispatchEvent(new Event(PLUGINS_CHANGED_EVENT))
      await refresh()
      setBusy(false)
    }
  }

  const confirmReplace = (message: string) => window.confirm(message)
  const installFile = (file: File) =>
    run(`${file.name}を導入しています...`, () =>
      installEach([file.name], (_, replace) => uploadPlugin(file, replace), confirmReplace),
    )
  /** `assets`はリリースのファイル名(分からなければ`null`。リリースに1つしか無ければ導入できる)。 */
  const installRepo = (repo: string, assets: (string | null)[]) =>
    run(`${repo}から導入しています...`, () =>
      installEach(
        assets.map((asset) => asset ?? ''),
        (asset, replace) => installPlugin(repo, asset || null, replace),
        confirmReplace,
      ),
    )
  /** 導入できるものを調べる。1つだけならそのまま導入し、複数なら選んでもらうために返す。 */
  const findInRepo = async (repo: string): Promise<PluginRelease | 'installed' | null> => {
    let release: PluginRelease | null = null
    await run(`${repo}のリリースを確認しています...`, async () => {
      release = await getPluginRelease(repo)
      return null
    })
    const found = release as PluginRelease | null
    if (!found || found.assets.length > 1) return found
    return (await installRepo(repo, found.assets)) ? 'installed' : null
  }

  const uninstall = (name: string) => {
    if (!window.confirm(`導入したプラグイン「${name}」を削除しますか?(保存済みの作品と設定は残ります)`)) return
    void run(`${name}を削除しています...`, async () => {
      await uninstallPlugin(name)
      return `${name} を削除しました。`
    })
  }

  const [checks, setChecks] = useState<Record<string, ReleaseCheck>>({})
  const [checking, setChecking] = useState(false)
  const repos = state?.plugins.map((plugin) => plugin.repo) ?? []
  const updates = state?.plugins.filter((plugin) => updateStatus(plugin, checks)?.kind === 'available').length ?? 0

  const checkUpdates = async () => {
    setChecking(true)
    setChecks(await checkReleases(repos, getPluginRelease))
    setChecking(false)
  }

  const [adding, setAdding] = useState(false)
  const checkDisabled = busy || checking || repos.every((repo) => repo === null)
  const total = state ? state.plugins.length + state.loadErrors.length : 0

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
          <span style={iconBadgeStyle}>
            <Puzzle size={15} />
          </span>
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>プラグイン</h1>
          {state && (
            <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {total}件{updates > 0 && <>・<span>更新あり {updates}件</span></>}
            </span>
          )}
          {state && (
            <div style={{ display: 'flex', gap: 6, marginLeft: 'auto' }}>
              <button
                type="button"
                disabled={checkDisabled}
                onClick={() => void checkUpdates()}
                style={{ ...buttonStyle, opacity: checkDisabled ? 0.6 : 1 }}
              >
                {checking ? '確認しています...' : '更新を確認'}
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => {
                  setNotice(null)
                  setAdding(true)
                }}
                style={{ ...saveButtonStyle(busy), display: 'flex', alignItems: 'center', gap: 4 }}
              >
                <Plus size={14} aria-hidden />
                追加
              </button>
            </div>
          )}
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          作品を収集するサイトへの対応を追加するものです。プラグインが無くても、保存済みの作品の閲覧・管理はできます。
        </div>

        {error && <div style={{ color: 'var(--danger)', fontSize: 13 }}>{error}</div>}
        {!state && !error && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}
        {notice && !adding && <Notice notice={notice} />}

        {state && total === 0 && (
          <div style={{ ...cardStyle, fontSize: 13, color: 'var(--text-tertiary)' }}>
            プラグインはまだありません。右上の「追加」から導入してください。
          </div>
        )}
        {state && total > 0 && (
          <PluginTable
            state={state}
            checks={checks}
            busy={busy}
            onUpdate={(repo, asset) => void installRepo(repo, [asset])}
            onUninstall={uninstall}
            onSaved={() => void refresh()}
          />
        )}

        {state && (
          <>
            <h2 style={sectionTitleStyle}>共通の設定</h2>
            <DefaultTemplateCard
              saved={state.defaultFolderTemplate}
              builtin={state.builtinFolderTemplate}
              variables={state.folderTemplateVariables}
              onSaved={() => void refresh()}
            />
            <GithubTokenCard registered={state.hasGithubToken} onSaved={() => void refresh()} />
          </>
        )}
      </div>

      {adding && (
        <Modal onClose={() => setAdding(false)} width={520} ariaLabel="プラグインを追加">
          <InstallForm
            busy={busy}
            notice={notice}
            onFind={findInRepo}
            onInstallRepo={installRepo}
            onInstallFile={installFile}
            onClose={() => setAdding(false)}
          />
        </Modal>
      )}
    </div>
  )
}

const iconBadgeStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: 26,
  height: 26,
  borderRadius: 7,
  background: 'var(--accent-soft-bg)',
  color: 'var(--accent-strong)',
  flexShrink: 0,
}

const sectionTitleStyle: CSSProperties = { fontSize: 14, fontWeight: 600, margin: '8px 0 0' }
