import { useState, type FormEvent, type ReactNode } from 'react'
import { updateDefaultFolderTemplate, updateGithubToken } from '../../api'
import { buttonStyle, inputStyle, smallButtonStyle } from '../../styles'
import type { FolderTemplateVariable } from '../../types'
import Badge from '../ui/Badge'
import { cardStyle, saveButtonStyle } from './styles'

/** 今の値だけを見せ、「変更」で中身を開く設定。 */
function SettingCard({
  testId,
  title,
  summary,
  onSubmit,
  children,
}: {
  testId: string
  title: string
  summary: ReactNode
  onSubmit: (e: FormEvent) => void
  children: ReactNode
}) {
  const [open, setOpen] = useState(false)
  return (
    <form style={cardStyle} data-testid={testId} onSubmit={onSubmit}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8, flexWrap: 'wrap', flex: 1, minWidth: 0 }}>
          <div style={{ fontSize: 14, fontWeight: 600 }}>{title}</div>
          {summary}
        </div>
        <button type="button" aria-expanded={open} onClick={() => setOpen(!open)} style={smallButtonStyle}>
          {open ? '閉じる' : '変更'}
        </button>
      </div>
      {open && children}
    </form>
  )
}

/** 非公開のリポジトリから導入するための、GitHubのアクセストークン。 */
export function GithubTokenCard({ registered, onSaved }: { registered: boolean; onSaved: () => void }) {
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
    <SettingCard
      testId="github-token"
      title="GitHubのアクセストークン"
      summary={
        <Badge
          label={registered ? '登録済み' : '未登録'}
          color={registered ? 'var(--success)' : 'var(--text-tertiary)'}
        />
      }
      onSubmit={(e) => {
        e.preventDefault()
        void save(token.trim())
      }}
    >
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
    </SettingCard>
  )
}

/** すべてのプラグインに使う保存先。 */
export function DefaultTemplateCard({
  saved,
  builtin,
  variables,
  onSaved,
}: {
  saved: string
  builtin: string
  variables: FolderTemplateVariable[]
  onSaved: () => void
}) {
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
    <SettingCard
      testId="default-folder-template"
      title="既定の保存先"
      summary={<code style={{ fontSize: 13, overflowWrap: 'anywhere' }}>{saved || '出力先の直下'}</code>}
      onSubmit={(e) => {
        e.preventDefault()
        void save(template.trim())
      }}
    >
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        作品を保存するフォルダ(出力先からの相対パス)です。個別の保存先を指定していないプラグインに使います。
      </div>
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
      <VariablesNote variables={variables} />
    </SettingCard>
  )
}

function VariablesNote({ variables }: { variables: FolderTemplateVariable[] }) {
  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 6, fontSize: 12, color: 'var(--text-secondary)' }}>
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
