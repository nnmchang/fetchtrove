import { useState } from 'react'
import { updateLibraryGrouping, updatePluginSettings } from '../../api'
import { inputStyle, selectStyle } from '../../styles'
import type { LibraryGroupingSetting, PluginInfo } from '../../types'
import { defaultGrouping } from './grouping'
import { saveButtonStyle } from './styles'

/** このプラグインだけの保存先。 */
export function FolderTemplateField({
  plugin,
  defaultTemplate,
  onSaved,
}: {
  plugin: PluginInfo
  defaultTemplate: string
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
      style={{ display: 'flex', flexDirection: 'column', gap: 4 }}
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
    >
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
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        使える変数は、下の「既定の保存先」の「変更」で確認できます。
      </div>
      {message && (
        <div aria-live="polite" style={{ fontSize: 12, color: message.error ? 'var(--danger)' : 'var(--success)' }}>
          {message.text}
        </div>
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
export function LibraryGroupingField({ plugin, onSaved }: { plugin: PluginInfo; onSaved: () => void }) {
  const [value, setValue] = useState<LibraryGroupingSetting | ''>(plugin.libraryGrouping ?? '')
  const [saving, setSaving] = useState(false)
  const [message, setMessage] = useState<{ text: string; error: boolean } | null>(null)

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
          <option value="">プラグインの既定({GROUPING_LABELS[defaultGrouping(plugin)]})</option>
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
