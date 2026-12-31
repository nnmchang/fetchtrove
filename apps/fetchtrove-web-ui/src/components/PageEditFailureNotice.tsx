import { X } from 'lucide-react'
import { dismissPageEditFailure, usePageEditFailures } from '../pageEditSave'

/** 編集画面を離れた後に、ページの変更の保存が失敗したことを知らせるバー。どの画面でも
 *  最上部に、閉じるまで表示する。 */
export default function PageEditFailureNotice() {
  return usePageEditFailures().map(({ id, title, message }) => (
    <div
      key={id}
      role="alert"
      style={{
        flexShrink: 0,
        display: 'flex',
        alignItems: 'center',
        gap: 12,
        padding: '8px 16px',
        background: 'var(--danger-soft-bg)',
        color: 'var(--danger-soft-text)',
        fontSize: 13,
        borderBottom: '1px solid var(--danger)',
      }}
    >
      <span style={{ flex: 1, minWidth: 0, overflowWrap: 'anywhere', maxHeight: 120, overflow: 'auto' }}>
        <strong>{title}</strong>のページの変更を保存できませんでした: {message}
      </span>
      <button
        onClick={() => dismissPageEditFailure(id)}
        aria-label="閉じる"
        title="閉じる"
        style={{
          flexShrink: 0,
          display: 'flex',
          padding: 6,
          borderRadius: 6,
          border: '1px solid var(--danger-soft-text)',
          background: 'transparent',
          color: 'inherit',
          cursor: 'pointer',
        }}
      >
        <X size={14} />
      </button>
    </div>
  ))
}
