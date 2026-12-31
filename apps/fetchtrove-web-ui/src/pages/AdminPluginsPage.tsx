import { Puzzle } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, type CSSProperties } from 'react'
import {
  getPluginRelease,
  getPlugins,
  installPlugin,
  uninstallPlugin,
  updateDefaultFolderTemplate,
  updateGithubToken,
  updateLibraryGrouping,
  updatePluginSettings,
  uploadPlugin,
} from '../api'
import Badge from '../components/ui/Badge'
import { PLUGINS_CHANGED_EVENT, installEach } from '../pluginInstall'
import { buttonStyle, inputStyle, pageContentStyle, selectStyle } from '../styles'
import type {
  FolderTemplateVariable,
  LibraryGroupingSetting,
  PluginInfo,
  PluginLoadError,
  PluginRelease,
  PluginsState,
} from '../types'

const ACCENT = 'var(--accent)'
const ACCENT_SOFT = 'var(--accent-soft-bg)'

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

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <span style={iconBadgeStyle}>
            <Puzzle size={15} />
          </span>
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>プラグイン</h1>
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          作品を収集するサイトへの対応を追加するものです。プラグインが無くても、保存済みの作品の閲覧・管理はできます。
        </div>

        {error && <div style={{ color: 'var(--danger)', fontSize: 13 }}>{error}</div>}
        {!state && !error && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}

        {state && (
          <InstallCard busy={busy} notice={notice} onFind={findInRepo} onInstallRepo={installRepo} onInstallFile={installFile} />
        )}
        {state && <GithubTokenCard registered={state.hasGithubToken} onSaved={() => void refresh()} />}
        {state?.loadErrors.map((loadError) => (
          <LoadErrorCard
            key={loadError.path}
            error={loadError}
            busy={busy}
            onUpdate={(repo, asset) => void installRepo(repo, [asset])}
            onUninstall={uninstall}
          />
        ))}

        <h2 style={sectionTitleStyle}>保存先とフォルダ分け</h2>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          作品を保存するフォルダ(出力先からの相対パス)と、作品一覧で取得元を選んだときのフォルダ分けの設定です。保存先の既定値はすべてのプラグインに使われ、プラグインごとに別の保存先を指定することもできます。
        </div>
        {state && <VariablesNote variables={state.folderTemplateVariables} />}
        {state && (
          <DefaultTemplateCard
            saved={state.defaultFolderTemplate}
            builtin={state.builtinFolderTemplate}
            onSaved={() => void refresh()}
          />
        )}

        <h2 style={sectionTitleStyle}>使えるプラグイン</h2>
        {state?.plugins.length === 0 && (
          <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>
            プラグインはまだありません。上の「プラグインを追加」から導入してください。
          </div>
        )}

        {state?.plugins.map((plugin) => (
          <PluginCard
            key={plugin.name}
            plugin={plugin}
            defaultTemplate={state.defaultFolderTemplate}
            busy={busy}
            onUpdate={(repo, asset) => void installRepo(repo, [asset])}
            onUninstall={uninstall}
            onSaved={() => void refresh()}
          />
        ))}
      </div>
    </div>
  )
}

function InstallCard({
  busy,
  notice,
  onFind,
  onInstallRepo,
  onInstallFile,
}: {
  busy: boolean
  notice: { text: string; error: boolean } | null
  onFind: (repo: string) => Promise<PluginRelease | 'installed' | null>
  onInstallRepo: (repo: string, assets: string[]) => Promise<boolean>
  onInstallFile: (file: File) => Promise<boolean>
}) {
  const [repo, setRepo] = useState('')
  /** 複数のプラグインが入ったリリースから、導入するものを選んでいる途中の状態。 */
  const [choice, setChoice] = useState<{ repo: string; release: PluginRelease; selected: string[] } | null>(null)
  const fileInput = useRef<HTMLInputElement>(null)

  const installFromRepo = async () => {
    const target = repo.trim()
    if (
      !window.confirm(
        `${target} のプラグインを導入しますか?\n\n導入したプラグインは、このサーバーから任意のURLへアクセスできます。信頼できる作者のものだけを導入してください。`,
      )
    )
      return
    setChoice(null)
    const found = await onFind(target)
    if (found === 'installed') setRepo('')
    else if (found) setChoice({ repo: target, release: found, selected: found.assets })
  }

  const installSelected = async () => {
    if (!choice) return
    if (await onInstallRepo(choice.repo, choice.selected)) {
      setChoice(null)
      setRepo('')
    }
  }

  return (
    <div style={cardStyle} data-testid="plugin-install">
      <div style={{ fontSize: 14, fontWeight: 600 }}>プラグインを追加</div>
      <form
        style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 13 }}
        onSubmit={(e) => {
          e.preventDefault()
          void installFromRepo()
        }}
      >
        <label htmlFor="plugin-repo">GitHubリポジトリから導入</label>
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
          <input
            id="plugin-repo"
            value={repo}
            placeholder="所有者/リポジトリ名 または URL"
            disabled={busy}
            onChange={(e) => {
              setRepo(e.target.value)
              setChoice(null)
            }}
            style={{ ...inputStyle, flex: '1 1 220px', minWidth: 0 }}
          />
          <button type="submit" disabled={busy || !repo.trim()} style={saveButtonStyle(busy || !repo.trim())}>
            導入する
          </button>
        </div>
      </form>
      {choice && (
        <fieldset
          disabled={busy}
          data-testid="plugin-choice"
          style={{
            margin: 0,
            padding: 10,
            border: '1px solid var(--border)',
            borderRadius: 8,
            display: 'flex',
            flexDirection: 'column',
            gap: 6,
            fontSize: 13,
          }}
        >
          <legend style={{ padding: '0 4px' }}>導入するものを選んでください({choice.release.version})</legend>
          {choice.release.assets.map((asset) => (
            <label key={asset} style={{ display: 'flex', alignItems: 'center', gap: 6, overflowWrap: 'anywhere' }}>
              <input
                type="checkbox"
                checked={choice.selected.includes(asset)}
                onChange={(e) =>
                  setChoice({
                    ...choice,
                    selected: choice.release.assets.filter((a) =>
                      a === asset ? e.target.checked : choice.selected.includes(a),
                    ),
                  })
                }
              />
              {asset}
            </label>
          ))}
          <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
            <button
              type="button"
              disabled={busy || choice.selected.length === 0}
              onClick={() => void installSelected()}
              style={saveButtonStyle(busy || choice.selected.length === 0)}
            >
              選んだ{choice.selected.length}件を導入する
            </button>
            <button type="button" onClick={() => setChoice(null)} style={{ ...buttonStyle, opacity: busy ? 0.6 : 1 }}>
              やめる
            </button>
          </div>
        </fieldset>
      )}

      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', fontSize: 13 }}>
        手元の .wasm ファイルから追加
        <input
          ref={fileInput}
          type="file"
          accept=".wasm,application/wasm"
          aria-label="プラグインのファイルを選択"
          style={{ display: 'none' }}
          onChange={(e) => {
            const file = e.target.files?.[0]
            e.target.value = ''
            if (file) void onInstallFile(file)
          }}
        />
        <button
          type="button"
          disabled={busy}
          onClick={() => fileInput.current?.click()}
          style={{ ...buttonStyle, opacity: busy ? 0.6 : 1 }}
        >
          ファイルを選ぶ
        </button>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        リポジトリからは、最新のリリースに添付された .wasm を導入します(複数あれば選べます)。信頼できる作者のものだけを導入してください。
      </div>
      {notice && (
        <div
          aria-live="polite"
          style={{ fontSize: 13, color: notice.error ? 'var(--danger)' : 'var(--text)', overflowWrap: 'anywhere', whiteSpace: 'pre-line' }}
        >
          {notice.text}
        </div>
      )}
    </div>
  )
}

function OriginBadge({ plugin }: { plugin: PluginInfo }) {
  if (!plugin.installed) return <Badge label="本体に同梱" color="var(--text-tertiary)" />
  return <Badge label={plugin.version ? `導入済み ${plugin.version}` : '導入済み'} color="var(--success)" />
}

/** 非公開のリポジトリから導入するための、GitHubのアクセストークン。 */
function GithubTokenCard({ registered, onSaved }: { registered: boolean; onSaved: () => void }) {
  const [token, setToken] = useState('')
  const [saving, setSaving] = useState(false)
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)

  const save = async (value: string | null) => {
    setSaving(true)
    setMessage(null)
    try {
      await updateGithubToken(value)
      setToken('')
      setMessage({ text: value ? '登録しました' : '削除しました', error: false })
      onSaved()
    } catch (e) {
      setMessage({ text: (e as Error).message, error: true })
    } finally {
      setSaving(false)
    }
  }

  return (
    <form
      style={cardStyle}
      data-testid="github-token"
      onSubmit={(e) => {
        e.preventDefault()
        void save(token.trim())
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap' }}>
        <div style={{ fontSize: 14, fontWeight: 600 }}>GitHubのアクセストークン</div>
        <Badge
          label={registered ? '登録済み' : '未登録'}
          color={registered ? 'var(--success)' : 'var(--text-tertiary)'}
        />
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        非公開のリポジトリから導入するときだけ必要です。対象のリポジトリの「Contents:
        Read-only」だけを許可したトークンを使ってください。登録した内容は画面には表示されません。
      </div>
      <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
        <input
          type="password"
          autoComplete="off"
          aria-label="GitHubのアクセストークン"
          value={token}
          disabled={saving}
          onChange={(e) => {
            setToken(e.target.value)
            setMessage(null)
          }}
          style={{ ...inputStyle, flex: '1 1 220px', minWidth: 0 }}
        />
        <button type="submit" disabled={saving || !token.trim()} style={saveButtonStyle(saving || !token.trim())}>
          {registered ? '差し替える' : '登録する'}
        </button>
        {registered && (
          <button
            type="button"
            disabled={saving}
            onClick={() => void save(null)}
            style={{ ...buttonStyle, opacity: saving ? 0.6 : 1 }}
          >
            削除
          </button>
        )}
      </div>
      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
      )}
    </form>
  )
}

function LoadErrorCard({
  error,
  busy,
  onUpdate,
  onUninstall,
}: {
  error: PluginLoadError
  busy: boolean
  onUpdate: (repo: string, asset: string | null) => void
  onUninstall: (name: string) => void
}) {
  const { installedName, repo, asset } = error
  return (
    <div style={cardStyle} data-testid="plugin-load-error">
      <div style={{ fontSize: 14, fontWeight: 600, color: 'var(--danger)' }}>読み込めないプラグインがあります</div>
      <div style={{ fontSize: 12, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}>
        <code>{error.path}</code>
        <div>{error.message}</div>
      </div>
      {installedName && (
        <PluginActions name={installedName} repo={repo} asset={asset} busy={busy} onUpdate={onUpdate} onUninstall={onUninstall} />
      )}
    </div>
  )
}

function PluginActions({
  name,
  repo,
  asset,
  busy,
  onUpdate,
  onUninstall,
}: {
  name: string
  repo: string | null
  asset: string | null
  busy: boolean
  onUpdate: (repo: string, asset: string | null) => void
  onUninstall: (name: string) => void
}) {
  const style = { ...buttonStyle, opacity: busy ? 0.6 : 1 }
  return (
    <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
      {repo && (
        <button type="button" disabled={busy} onClick={() => onUpdate(repo, asset)} style={style}>
          最新版に更新
        </button>
      )}
      <button type="button" disabled={busy} onClick={() => onUninstall(name)} style={style}>
        削除
      </button>
    </div>
  )
}

function VariablesNote({ variables }: { variables: FolderTemplateVariable[] }) {
  return (
    <div style={{ ...cardStyle, gap: 6, fontSize: 12, color: 'var(--text-secondary)' }}>
      <div>
        保存先には次の変数と固定の文字を書けます。<code>/</code> で区切ると階層になります(例:{' '}
        <code>{'<domain>/{author}'}</code>、<code>{'{kind}/<domain>/{author}'}</code>)。変数は{' '}
        <code>{'{author}'}</code> と <code>{'<author>'}</code> のどちらの書き方でも構いません。
      </div>
      <ul style={{ margin: 0, paddingLeft: 18 }}>
        {variables.map((v) => (
          <li key={v.name}>
            <code>{`{${v.name}}`}</code> … {v.description}
          </li>
        ))}
      </ul>
      <div style={{ color: 'var(--text-tertiary)' }}>
        変数の値が取得できなかった作品は、その階層を飛ばして1つ上に保存します。変更は次にダウンロードする作品から反映され、保存済みの作品は移動しません。
      </div>
    </div>
  )
}

const saveButtonStyle = (disabled: boolean): CSSProperties => ({
  ...buttonStyle,
  background: ACCENT,
  borderColor: ACCENT,
  color: '#fff',
  fontWeight: 600,
  opacity: disabled ? 0.6 : 1,
})

function DefaultTemplateCard({ saved, builtin, onSaved }: { saved: string; builtin: string; onSaved: () => void }) {
  const [template, setTemplate] = useState(saved)
  const [saving, setSaving] = useState(false)
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const changed = template.trim() !== saved

  const save = async (value: string | null) => {
    setSaving(true)
    setMessage(null)
    try {
      await updateDefaultFolderTemplate(value)
      setTemplate(value ?? builtin)
      setMessage({ text: '保存しました', error: false })
      onSaved()
    } catch (e) {
      setMessage({ text: (e as Error).message, error: true })
    } finally {
      setSaving(false)
    }
  }

  return (
    <form
      style={cardStyle}
      data-testid="default-folder-template"
      onSubmit={(e) => {
        e.preventDefault()
        void save(template.trim())
      }}
    >
      <div style={{ fontSize: 14, fontWeight: 600 }}>既定の保存先</div>
      <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 13 }}>
        保存先(空欄なら出力先の直下)
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
          <input
            aria-label="既定の保存先"
            value={template}
            disabled={saving}
            onChange={(e) => {
              setTemplate(e.target.value)
              setMessage(null)
            }}
            style={{ ...inputStyle, flex: '1 1 220px', minWidth: 0, fontFamily: 'monospace' }}
          />
          <button type="submit" disabled={saving || !changed} style={saveButtonStyle(saving || !changed)}>
            保存
          </button>
          <button
            type="button"
            disabled={saving || saved === builtin}
            onClick={() => void save(null)}
            style={{ ...buttonStyle, opacity: saving || saved === builtin ? 0.6 : 1 }}
          >
            初期値に戻す
          </button>
        </div>
      </label>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        初期値は <code>{builtin}</code> です。
      </div>
      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
      )}
    </form>
  )
}

function PluginCard({
  plugin,
  defaultTemplate,
  busy,
  onUpdate,
  onUninstall,
  onSaved,
}: {
  plugin: PluginInfo
  defaultTemplate: string
  busy: boolean
  onUpdate: (repo: string, asset: string | null) => void
  onUninstall: (name: string) => void
  onSaved: () => void
}) {
  const saved = plugin.folderTemplate ?? ''
  const [template, setTemplate] = useState(saved)
  const [saving, setSaving] = useState(false)
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const changed = template.trim() !== saved

  const save = async () => {
    setSaving(true)
    setMessage(null)
    try {
      await updatePluginSettings(plugin.name, template.trim() || null)
      setTemplate(template.trim())
      setMessage({ text: '保存しました', error: false })
      onSaved()
    } catch (e) {
      setMessage({ text: (e as Error).message, error: true })
    } finally {
      setSaving(false)
    }
  }

  return (
    <form
      style={cardStyle}
      data-testid={`plugin-${plugin.name}`}
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
    >
      <div style={{ display: 'flex', alignItems: 'baseline', gap: 8, flexWrap: 'wrap' }}>
        <div style={{ fontSize: 14, fontWeight: 600 }}>{plugin.name}</div>
        <OriginBadge plugin={plugin} />
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)', overflowWrap: 'anywhere' }}>
          {plugin.domains.map((d) => (d === '*' ? 'その他すべてのサイト' : d)).join(', ')}
        </div>
      </div>
      <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 13 }}>
        保存先(空欄なら既定の保存先)
        <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
          <input
            aria-label={`${plugin.name}の保存先`}
            value={template}
            placeholder={defaultTemplate}
            disabled={saving}
            onChange={(e) => {
              setTemplate(e.target.value)
              setMessage(null)
            }}
            style={{ ...inputStyle, flex: '1 1 220px', minWidth: 0, fontFamily: 'monospace' }}
          />
          <button type="submit" disabled={saving || !changed} style={saveButtonStyle(saving || !changed)}>
            保存
          </button>
        </div>
      </label>
      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
      )}
      <LibraryGroupingField plugin={plugin} onSaved={onSaved} />
      {plugin.installed && (
        <>
          <div style={{ fontSize: 12, color: 'var(--text-tertiary)', overflowWrap: 'anywhere' }}>
            導入元: {plugin.repo ?? 'ファイル'}
          </div>
          <PluginActions
            name={plugin.name}
            repo={plugin.repo}
            asset={plugin.asset}
            busy={busy}
            onUpdate={onUpdate}
            onUninstall={onUninstall}
          />
        </>
      )}
    </form>
  )
}

const GROUPING_LABELS: Record<LibraryGroupingSetting, string> = {
  none: 'フォルダに分けない',
  creator: 'クリエイター別(配信元のサービスごと)',
  author: '作者名でまとめる(サービスをまたいで統合)',
}

/** 作品一覧で、このプラグインの取得元を選んだときのフォルダ分け。選んだ時点で保存する。 */
function LibraryGroupingField({ plugin, onSaved }: { plugin: PluginInfo; onSaved: () => void }) {
  const [value, setValue] = useState<LibraryGroupingSetting | ''>(plugin.libraryGrouping ?? '')
  const [saving, setSaving] = useState(false)
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)
  const pluginDefault: LibraryGroupingSetting = plugin.creatorPage ? 'creator' : 'none'

  const save = async (next: LibraryGroupingSetting | '') => {
    const previous = value
    setValue(next)
    setSaving(true)
    setMessage(null)
    try {
      await updateLibraryGrouping(plugin.name, next || null)
      setMessage({ text: '保存しました', error: false })
      onSaved()
    } catch (e) {
      setValue(previous)
      setMessage({ text: (e as Error).message, error: true })
    } finally {
      setSaving(false)
    }
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 13 }}>
      <label style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
        作品一覧でのフォルダ分け
        <select
          aria-label={`${plugin.name}の作品一覧でのフォルダ分け`}
          value={value}
          disabled={saving}
          onChange={(e) => void save(e.target.value as LibraryGroupingSetting | '')}
          style={{ ...selectStyle, alignSelf: 'flex-start', maxWidth: '100%' }}
        >
          <option value="">プラグインの既定({GROUPING_LABELS[pluginDefault]})</option>
          {(Object.keys(GROUPING_LABELS) as LibraryGroupingSetting[]).map((key) => (
            <option key={key} value={key} disabled={key === 'creator' && !plugin.creatorPage}>
              {GROUPING_LABELS[key]}
            </option>
          ))}
        </select>
      </label>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        {plugin.creatorPage ? (
          <>
            クリエイターは作品URLの先頭の <code>{plugin.creatorPage}</code> の部分で見分けます。
          </>
        ) : (
          'このプラグインは作品URLからクリエイターを見分けられないため、クリエイター別には分けられません。'
        )}
      </div>
      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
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
  background: ACCENT_SOFT,
  color: 'var(--accent-strong)',
  flexShrink: 0,
}

const sectionTitleStyle: CSSProperties = { fontSize: 14, fontWeight: 600, margin: '8px 0 0' }

const cardStyle: CSSProperties = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
}
