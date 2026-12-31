import { X } from 'lucide-react'
import { primaryButtonStyle } from '../../pages/tasks/style'
import { smallButtonStyle } from '../../styles'
import {
  cancelSave,
  discardStaged,
  dismissRejected,
  hasStagedFiles,
  saveStaged,
  unstageFile,
  useWorkAppendState,
} from '../../workAppendManager'
import { canStartNewWork } from '../../workImport'
import ProgressBar from '../ui/ProgressBar'

// 一覧に出す数の上限(数百ページを足すときに表示が重くならないように)。
const MAX_LISTED_FILES = 200

// 欄はサムネイルの下に出るため、低い画面ではドロップしても見えないことがある。
const scrollIntoView = (section: HTMLElement | null) => section?.scrollIntoView({ block: 'nearest' })

/**
 * 作品詳細へドロップされた、まだ保存していないファイル(`workAppendManager`)の一覧。
 * 保存を押すと作品の末尾に足す。何もドロップされていなければ表示しない。
 */
export default function AppendFilesSection({
  path,
  pageCount,
  onImportAsNew,
}: {
  /** 表示中の作品のパスと、保存済みのページ数。 */
  path: string
  pageCount: number
  /** 足せなかったファイルを、新しい作品として登録する(登録できない画面では省略)。 */
  onImportAsNew?: (files: File[]) => void
}) {
  const { work, pages, attachments, rejected, progress, error } = useWorkAppendState()
  if (work?.path !== path) return null
  const unsaved = hasStagedFiles()
  if (!unsaved && rejected.length === 0 && !error) return null

  const saving = progress !== null
  const files = [
    ...pages.map((file, index) => ({ file, label: String(pageCount + index + 1) })),
    ...attachments.map((file) => ({ file, label: '添付' })),
  ]
  const newWorkFiles = rejected.filter((file) => canStartNewWork(file.name))

  return (
    <section
      ref={scrollIntoView}
      aria-label="追加するページ"
      style={{
        display: 'flex',
        flexDirection: 'column',
        gap: 8,
        padding: 10,
        borderRadius: 10,
        border: '1px solid var(--accent)',
        // 常に暗い配色のビューアの上でも読めるよう、下地と文字の色をそろえて指定する。
        background: 'var(--surface)',
        color: 'var(--text)',
        fontSize: 12,
        flexShrink: 0,
      }}
    >
      {unsaved && (
        <>
          <div style={{ fontWeight: 600 }}>追加するページ(未保存)</div>
          <ul style={{ listStyle: 'none', margin: 0, padding: 0, maxHeight: 180, overflow: 'auto' }}>
            {files.slice(0, MAX_LISTED_FILES).map(({ file, label }) => (
              <li
                key={`${file.webkitRelativePath || file.name}:${file.size}:${file.lastModified}`}
                style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '3px 0' }}
              >
                <span style={{ color: 'var(--text-tertiary)', minWidth: 24, textAlign: 'right', flexShrink: 0 }}>{label}</span>
                <span
                  title={file.name}
                  style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}
                >
                  {file.name}
                </span>
                <button
                  type="button"
                  aria-label={`${file.name}を外す`}
                  disabled={saving}
                  onClick={() => unstageFile(file)}
                  style={{ border: 'none', background: 'transparent', color: 'var(--text-tertiary)', cursor: 'pointer', display: 'flex', padding: 4 }}
                >
                  <X size={13} />
                </button>
              </li>
            ))}
            {files.length > MAX_LISTED_FILES && (
              <li style={{ color: 'var(--text-tertiary)', padding: '3px 0' }}>ほか{files.length - MAX_LISTED_FILES}ファイル</li>
            )}
          </ul>
        </>
      )}
      {(error || rejected.length > 0) && (
        <div
          role="alert"
          style={{ color: 'var(--danger)', overflowWrap: 'anywhere', maxHeight: 120, overflow: 'auto', flexShrink: 0 }}
        >
          {error ?? `コミックに追加できるのは画像だけです: ${rejected.map((file) => file.name).join('、')}`}
        </div>
      )}
      {onImportAsNew && newWorkFiles.length > 0 && (
        <button
          type="button"
          onClick={() => {
            dismissRejected()
            onImportAsNew(newWorkFiles)
          }}
          style={smallButtonStyle}
        >
          新しい作品として追加
        </button>
      )}
      {saving && (
        <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
          <ProgressBar current={Math.round(progress * 100)} total={100} label="保存の進み具合" />
          <span style={{ color: 'var(--text-tertiary)' }}>{progress < 1 ? '送信中...' : '保存中...'}</span>
        </div>
      )}
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8 }}>
        {progress !== 1 && (
          <button type="button" onClick={saving ? cancelSave : discardStaged} style={smallButtonStyle}>
            {saving ? '中止' : '取消'}
          </button>
        )}
        {unsaved && (
          <button
            type="button"
            disabled={saving}
            onClick={() => void saveStaged()}
            style={{ ...smallButtonStyle, ...primaryButtonStyle, opacity: saving ? 0.6 : 1 }}
          >
            保存
          </button>
        )}
      </div>
    </section>
  )
}
