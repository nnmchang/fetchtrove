import { useState, type SyntheticEvent } from 'react'
import * as api from '../../api'
import { buttonStyle, inputStyle } from '../../styles'
import Modal from '../ui/Modal'

/** ユーザーが作ったフォルダの名前を変えるダイアログ。 */
export default function RenameFolderModal({
  dir,
  folder,
  onRenamed,
  onClose,
}: {
  dir: string
  /** 今の名前。 */
  folder: string
  /** 変えた後の名前を受け取る。 */
  onRenamed: (name: string) => void
  onClose: () => void
}) {
  const [name, setName] = useState(folder)
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const newName = name.trim()
  const canSubmit = !submitting && newName !== '' && newName !== folder

  const submit = async (e: SyntheticEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setSubmitting(true)
    setError(null)
    try {
      onRenamed(await api.renameFolder(dir, folder, newName))
    } catch (err) {
      setError((err as Error).message)
      setSubmitting(false)
    }
  }

  return (
    <Modal onClose={onClose} width={400} ariaLabel="フォルダの名前を変更">
      <form onSubmit={(e) => void submit(e)} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <h2 style={{ margin: 0, fontSize: 16 }}>フォルダの名前を変更</h2>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          新しい名前
          <input
            value={name}
            onChange={(e) => {
              setName(e.target.value)
              setError(null)
            }}
            onFocus={(e) => e.target.select()}
            disabled={submitting}
            style={{ ...inputStyle, fontSize: 14 }}
          />
        </label>
        {error && (
          <div role="alert" style={{ fontSize: 12, color: 'var(--danger)', overflowWrap: 'anywhere' }}>
            {error}
          </div>
        )}
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
          <button type="button" onClick={onClose} style={buttonStyle}>
            キャンセル
          </button>
          <button
            type="submit"
            disabled={!canSubmit}
            style={{
              ...buttonStyle,
              fontWeight: 600,
              background: 'var(--accent)',
              borderColor: 'var(--accent)',
              color: '#fff',
              opacity: canSubmit ? 1 : 0.6,
            }}
          >
            {submitting ? '変更中…' : '変更'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
