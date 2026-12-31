import { useRef, useState } from 'react'
import { buttonStyle, inputStyle } from '../../styles'
import type { PluginRelease } from '../../types'
import Notice from './Notice'
import { saveButtonStyle } from './styles'

/** プラグインを追加するモーダルの中身。 */
export default function InstallForm({
  busy,
  notice,
  onFind,
  onInstallRepo,
  onInstallFile,
  onClose,
}: {
  busy: boolean
  notice: { text: string; error: boolean } | null
  onFind: (repo: string) => Promise<PluginRelease | 'installed' | null>
  onInstallRepo: (repo: string, assets: string[]) => Promise<boolean>
  onInstallFile: (file: File) => Promise<boolean>
  onClose: () => void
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
    if (found === 'installed') onClose()
    else if (found) setChoice({ repo: target, release: found, selected: found.assets })
  }

  const installSelected = async () => {
    if (!choice) return
    if (await onInstallRepo(choice.repo, choice.selected)) onClose()
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 12 }} data-testid="plugin-install">
      <div style={{ display: 'flex', alignItems: 'center', justifyContent: 'space-between' }}>
        <div style={{ fontSize: 14, fontWeight: 600 }}>プラグインを追加</div>
        <button type="button" onClick={onClose} style={buttonStyle}>
          閉じる
        </button>
      </div>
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
            if (!file) return
            void onInstallFile(file).then((installed) => {
              if (installed) onClose()
            })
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
      {notice && <Notice notice={notice} />}
    </div>
  )
}
