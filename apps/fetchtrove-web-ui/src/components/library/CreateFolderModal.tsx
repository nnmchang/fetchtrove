import { useState, type SyntheticEvent } from 'react'
import * as api from '../../api'
import { buttonStyle, inputStyle } from '../../styles'
import Modal from '../ui/Modal'

/** ライブラリの直下に、名前を付けたフォルダを作るダイアログ。 */
export default function CreateFolderModal({
  dir,
  onCreated,
  onClose,
}: {
  dir: string
  /** 作った(または、既にあるものを表示することにした)フォルダの名前を受け取る。 */
  onCreated: (name: string) => void
  onClose: () => void
}) {
  const [name, setName] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  /** 同じ名前のフォルダが、サイドバーに出ていないだけで既にある。 */
  const [confirming, setConfirming] = useState(false)
  const canSubmit = !submitting && name.trim() !== ''

  const submit = async (e: SyntheticEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setSubmitting(true)
    setError(null)
    try {
      const result = await api.createFolder(dir, name.trim(), confirming)
      if (result.status === 'created') {
        onCreated(result.name)
        return
      }
      setConfirming(!result.listed)
      if (result.listed) setError('既に表示しています')
    } catch (err) {
      setError((err as Error).message)
    }
    setSubmitting(false)
  }

  return (
    <Modal onClose={onClose} width={400} ariaLabel="フォルダを作る">
      <form onSubmit={(e) => void submit(e)} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <h2 style={{ margin: 0, fontSize: 16 }}>フォルダを作る</h2>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          フォルダの名前
          <input
            value={name}
            onChange={(e) => {
              setName(e.target.value)
              setError(null)
              setConfirming(false)
            }}
            disabled={submitting}
            style={{ ...inputStyle, fontSize: 14 }}
          />
        </label>
        {confirming && (
          <div role="status" style={{ fontSize: 13 }}>
            既にあるフォルダです。中の作品ごと表示しますか?
          </div>
        )}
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
            {confirming ? '表示する' : '作る'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
