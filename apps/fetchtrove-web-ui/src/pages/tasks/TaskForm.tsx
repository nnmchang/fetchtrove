import { ListPlus } from 'lucide-react'
import { useEffect, useRef, useState, type FormEvent } from 'react'
import { fetchPageTitle, type TaskInput } from '../../api'
import { buttonStyle } from '../../styles'
import { IconBadge } from './common'
import { fieldInputStyle, fieldLabelStyle, primaryButtonStyle } from './style'
import TaskOptionFields from './TaskOptionFields'

export default function TaskForm({
  form,
  setForm,
  editing,
  onSubmit,
  onCancel,
}: {
  form: TaskInput
  setForm: (form: TaskInput) => void
  editing: boolean
  onSubmit: (e: FormEvent) => void
  onCancel: () => void
}) {
  const [fetchingTitle, setFetchingTitle] = useState(false)
  // 非同期のタイトル取得が完了する頃には`form`が古いクロージャのままの
  // ことがあるため(取得中にユーザーが他の欄を編集した場合など)、反映前に
  // 最新の状態を見るためのref。
  const formRef = useRef(form)
  useEffect(() => {
    formRef.current = form
  })
  const mountedRef = useRef(true)
  useEffect(
    () => () => {
      mountedRef.current = false
    },
    [],
  )

  // 新規作成時のみ: URL欄からフォーカスが外れたら、そのページの<title>を
  // 取得してタスク名の未入力を補完する。編集時や、既にタスク名を入力
  // 済みの場合は上書きしない。取得失敗はベストエフォートなので静かに無視する。
  const handleUrlBlur = () => {
    const url = form.url.trim()
    if (editing || form.name.trim() || !/^https?:\/\//i.test(url)) return
    setFetchingTitle(true)
    fetchPageTitle(url)
      .then((title) => {
        if (title && !formRef.current.name.trim() && formRef.current.url.trim() === url) {
          setForm({ ...formRef.current, name: title })
        }
      })
      .catch(() => {})
      .finally(() => {
        if (mountedRef.current) setFetchingTitle(false)
      })
  }

  return (
    <form onSubmit={onSubmit} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<ListPlus size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>{editing ? 'タスクを編集' : '新しいタスクを保存'}</div>
      </div>
      <label style={fieldLabelStyle}>
        タスク名(省略時はURLから自動取得)
        <input
          value={form.name}
          onChange={(e) => setForm({ ...form, name: e.target.value })}
          placeholder={fetchingTitle ? 'ページタイトルを取得中...' : undefined}
          style={fieldInputStyle}
        />
      </label>
      <label style={fieldLabelStyle}>
        URL
        <input
          value={form.url}
          onChange={(e) => setForm({ ...form, url: e.target.value })}
          onBlur={handleUrlBlur}
          style={fieldInputStyle}
          autoFocus
        />
      </label>
      <label style={fieldLabelStyle}>
        出力先フォルダ
        <input value={form.outputDir} onChange={(e) => setForm({ ...form, outputDir: e.target.value })} style={fieldInputStyle} />
      </label>
      <TaskOptionFields options={form} onChange={(patch) => setForm({ ...form, ...patch })} />
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button type="button" onClick={onCancel} style={buttonStyle}>
          キャンセル
        </button>
        <button type="submit" disabled={!form.url.trim() || !form.outputDir.trim()} style={{ ...buttonStyle, ...primaryButtonStyle }}>
          {editing ? '更新' : '保存'}
        </button>
      </div>
    </form>
  )
}
