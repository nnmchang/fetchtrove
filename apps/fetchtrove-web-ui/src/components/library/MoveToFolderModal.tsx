import { useState, type SyntheticEvent } from 'react'
import { buttonStyle, inputStyle } from '../../styles'
import Modal from '../ui/Modal'

// フォルダの名前に`/`は使えないため、どの名前とも重ならない。
const NO_FOLDER = '/'

/** 選んだ作品の移動先のフォルダを選ぶダイアログ。 */
export default function MoveToFolderModal({
  folders,
  count,
  onSubmit,
  onClose,
}: {
  folders: string[]
  count: number
  /** 移動する(`null`ならフォルダの外へ)。通信に失敗したら例外を投げる。 */
  onSubmit: (folder: string | null) => Promise<void>
  onClose: () => void
}) {
  const [target, setTarget] = useState('')
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const canSubmit = !submitting && target !== ''

  const submit = async (e: SyntheticEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setSubmitting(true)
    setError(null)
    try {
      await onSubmit(target === NO_FOLDER ? null : target)
    } catch (err) {
      setError((err as Error).message)
      setSubmitting(false)
    }
  }

  return (
    <Modal onClose={onClose} width={420} ariaLabel="フォルダへ移動">
      <form onSubmit={(e) => void submit(e)} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <h2 style={{ margin: 0, fontSize: 16 }}>{count}件をフォルダへ移動</h2>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          移動先
          <select
            value={target}
            onChange={(e) => setTarget(e.target.value)}
            disabled={submitting}
            style={{ ...inputStyle, fontSize: 14, width: '100%' }}
          >
            <option value="" disabled>
              選んでください
            </option>
            {folders.map((folder) => (
              <option key={folder} value={folder}>
                {folder}
              </option>
            ))}
            <option value={NO_FOLDER}>フォルダなし</option>
          </select>
        </label>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          評価や読書の進み具合は引き継ぎます。「フォルダなし」は、フォルダを指定せずに登録したときと同じ場所です。
        </div>
        {error && (
          <div role="alert" style={{ fontSize: 12, color: 'var(--danger)', whiteSpace: 'pre-line', overflowWrap: 'anywhere' }}>
            {error}
          </div>
        )}
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
          <button type="button" onClick={onClose} style={buttonStyle}>
            {submitting ? '閉じる' : 'キャンセル'}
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
            {submitting ? '移動中...' : '移動'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
