import { FolderOpen, Upload, X } from 'lucide-react'
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from 'react'
import * as api from '../../api'
import { useFileDrop, type DroppedFiles } from '../../fileDrop'
import { rescan } from '../../libraryManager'
import { fieldInputStyle, fieldLabelStyle, primaryButtonStyle } from '../../pages/tasks/style'
import { buttonStyle, smallButtonStyle } from '../../styles'
import type { WorkKind } from '../../types'
import { useUserFolders } from '../../userFolders'
import { captureVideoFrame } from '../../videoFrame'
import { addFiles, hasVideo, isPageFile, newWorkDropError, parseTagInput, planImport, videoForThumbnail } from '../../workImport'
import Modal from '../ui/Modal'
import ProgressBar from '../ui/ProgressBar'

const KIND_OPTIONS: { value: WorkKind; label: string }[] = [
  { value: 'illustration', label: 'ギャラリー(イラスト・動画。フォルダで保存)' },
  { value: 'manga', label: '漫画(cbzで保存)' },
]

// 選んだファイルの一覧に出す数の上限(数百ページの作品で表示が重くならないように)。
const MAX_LISTED_FILES = 200

/**
 * 手元の画像・動画・cbzを、プラグインを使わずに作品として保存するダイアログ。
 * 画像・動画はまとめて1つの作品に、cbz・zipは1ファイルずつ別の作品にする。
 */
export default function ImportWorkModal({
  dir,
  initial,
  initialFolder,
  onClose,
  onSaved,
}: {
  dir: string
  /** 最初から入れておく、一覧にドロップされたファイル。 */
  initial?: DroppedFiles
  /** 保存先の初期値にするフォルダ(`null`なら指定しない)。 */
  initialFolder: string | null
  onClose: () => void
  /** 1件以上を保存したら、保存した作品のパスを渡して呼ぶ。 */
  onSaved: (paths: string[]) => void
}) {
  const [initialError] = useState(() => (initial ? newWorkDropError(initial) : null))
  const [files, setFiles] = useState<File[]>(() => (initial && !initialError ? addFiles([], initial.files) : []))
  // 未入力(`null`)の間は、選んだファイルから決めた初期値を使う。
  const [title, setTitle] = useState<string | null>(null)
  // コミックとして扱うのは、cbz・zipと、ここで漫画を選んだときだけ。
  const [kind, setKind] = useState<WorkKind>('illustration')
  const [author, setAuthor] = useState('')
  const [tags, setTags] = useState('')
  const [sourceUrl, setSourceUrl] = useState('')
  const { folders } = useUserFolders()
  const [folder, setFolder] = useState(initialFolder ?? '')
  const [description, setDescription] = useState('')
  const [progress, setProgress] = useState<{ index: number; ratio: number } | null>(null)
  const [error, setError] = useState<string | null>(initialError)
  const [savedCount, setSavedCount] = useState(0)
  const abortRef = useRef<AbortController | null>(null)
  useEffect(() => () => abortRef.current?.abort(), [])

  const plan = planImport(files)
  const galleryOnly = hasVideo(files)
  const effectiveKind = plan.type !== 'pages' ? undefined : galleryOnly ? 'illustration' : kind
  const single = plan.type === 'pages' || files.length === 1
  const effectiveTitle = title ?? (plan.type === 'pages' ? plan.title : '')
  const submitting = progress !== null
  const canSubmit = !submitting && plan.type !== 'none' && (plan.type === 'archives' || effectiveTitle.trim() !== '')
  const workCount = plan.type === 'archives' ? files.length : 1

  const add = (added: Iterable<File>) => {
    setError(null)
    setSavedCount(0)
    setFiles((current) => addFiles(current, added))
  }
  const { dragging, handlers: dropHandlers } = useFileDrop(!submitting, (dropped) => {
    const reason = newWorkDropError(dropped)
    if (reason) setError(reason)
    else add(dropped.files)
  })

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    const works = plan.type === 'archives' ? files.map((file) => [file]) : [files]
    const controller = new AbortController()
    abortRef.current = controller
    setError(null)
    const saved: string[] = []
    try {
      for (const [index, workFiles] of works.entries()) {
        setProgress({ index, ratio: 0 })
        const video = videoForThumbnail(workFiles)
        const thumbnail = video && (await captureVideoFrame(video))
        controller.signal.throwIfAborted()
        const { path } = await api.importWork(
          {
            dir,
            title: (single && effectiveTitle.trim()) || undefined,
            author: author.trim() || undefined,
            tags: parseTagInput(tags),
            description: (single && description.trim()) || undefined,
            sourceUrl: (single && sourceUrl.trim()) || undefined,
            kind: effectiveKind,
            folder: folder || undefined,
          },
          workFiles,
          thumbnail,
          (ratio) => setProgress({ index, ratio }),
          controller.signal,
        )
        saved.push(path)
      }
      onClose()
    } catch (err) {
      if (!controller.signal.aborted) {
        const failed = works[saved.length]
        // 保存できた分は外し、残りだけをやり直せるようにする。
        setFiles(works.slice(saved.length).flat())
        setSavedCount(saved.length)
        setError(plan.type === 'archives' ? `${failed[0].name}: ${(err as Error).message}` : (err as Error).message)
      }
    } finally {
      if (!controller.signal.aborted) setProgress(null)
      if (saved.length > 0) {
        rescan(dir)
        onSaved(saved)
      }
    }
  }

  return (
    <Modal onClose={onClose} width={560} ariaLabel="作品を追加">
      <form onSubmit={(e) => void submit(e)} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div>
          <div style={{ fontSize: 14, fontWeight: 600 }}>作品を追加</div>
          <div style={{ fontSize: 12, color: 'var(--text-secondary)', marginTop: 4 }}>
            画像・動画は、まとめて1つの作品になります。cbz・zipは1ファイルが1つの作品になります。
          </div>
        </div>

        <div
          {...dropHandlers}
          style={{
            display: 'flex',
            flexWrap: 'wrap',
            alignItems: 'center',
            justifyContent: 'center',
            gap: 8,
            padding: 16,
            borderRadius: 8,
            border: `1px dashed ${dragging ? 'var(--accent)' : 'var(--border-strong)'}`,
            background: dragging ? 'var(--accent-soft-bg)' : undefined,
          }}
        >
          <PickButton label="ファイルを選ぶ" icon={<Upload size={14} />} disabled={submitting} onPick={add} />
          <PickButton label="フォルダを選ぶ" icon={<FolderOpen size={14} />} disabled={submitting} onPick={add} folder />
          <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>ファイル・フォルダはここにドロップもできます</span>
        </div>

        {files.length > 0 && (
          <div>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--text-secondary)' }}>
              <span data-testid="import-file-count">{files.length}ファイル</span>
              {plan.type === 'pages' && plan.attachments > 0 && (
                <span>(うち{plan.attachments}件は添付ファイルとして保存)</span>
              )}
              <button type="button" disabled={submitting} onClick={() => setFiles([])} style={{ ...smallButtonStyle, marginLeft: 'auto' }}>
                すべて外す
              </button>
            </div>
            <ul
              aria-label="選んだファイル"
              style={{ listStyle: 'none', margin: '6px 0 0', padding: 0, maxHeight: 140, overflow: 'auto', fontSize: 12 }}
            >
              {files.slice(0, MAX_LISTED_FILES).map((file, index) => (
                <li
                  key={`${file.webkitRelativePath || file.name}:${file.size}:${file.lastModified}`}
                  style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '3px 0' }}
                >
                  <span style={{ color: 'var(--text-tertiary)', minWidth: 24, textAlign: 'right' }}>{index + 1}</span>
                  <span style={{ flex: 1, minWidth: 0, overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>
                    {file.name}
                  </span>
                  {plan.type === 'pages' && !isPageFile(file.name) && (
                    <span style={{ color: 'var(--text-tertiary)' }}>添付</span>
                  )}
                  <button
                    type="button"
                    aria-label={`${file.name}を外す`}
                    disabled={submitting}
                    onClick={() => setFiles((current) => current.filter((f) => f !== file))}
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
          </div>
        )}
        {plan.type === 'none' && plan.reason && (
          <div role="alert" style={{ fontSize: 12, color: 'var(--danger)' }}>{plan.reason}</div>
        )}

        {plan.type !== 'none' && (
          <>
            {single && (
              <label style={fieldLabelStyle}>
                タイトル
                <input
                  value={effectiveTitle}
                  onChange={(e) => setTitle(e.target.value)}
                  placeholder={plan.type === 'archives' ? '省略すると、cbzに書かれたタイトルかファイル名' : undefined}
                  disabled={submitting}
                  style={fieldInputStyle}
                />
              </label>
            )}
            {plan.type === 'pages' && (
              <label style={fieldLabelStyle}>
                種別
                <select
                  value={effectiveKind}
                  onChange={(e) => setKind(e.target.value as WorkKind)}
                  disabled={submitting}
                  style={fieldInputStyle}
                >
                  {KIND_OPTIONS.map((option) => (
                    <option key={option.value} value={option.value} disabled={galleryOnly && option.value === 'manga'}>
                      {option.label}
                    </option>
                  ))}
                </select>
              </label>
            )}
            <label style={fieldLabelStyle}>
              保存先{!single && '(すべての作品に使います)'}
              <select value={folder} onChange={(e) => setFolder(e.target.value)} disabled={submitting} style={fieldInputStyle}>
                <option value="">指定しない</option>
                {/* 開いているフォルダが一覧に無くても、選んでいないように見せない(保存するとエラーで分かる)。 */}
                {folder && !folders.includes(folder) && <option value={folder}>{folder}</option>}
                {folders.map((name) => (
                  <option key={name} value={name}>
                    {name}
                  </option>
                ))}
              </select>
            </label>
            <label style={fieldLabelStyle}>
              作者{!single && '(すべての作品に付けます)'}
              <input value={author} onChange={(e) => setAuthor(e.target.value)} disabled={submitting} style={fieldInputStyle} />
            </label>
            <label style={fieldLabelStyle}>
              タグ(カンマ区切り){!single && '(すべての作品に付けます)'}
              <input value={tags} onChange={(e) => setTags(e.target.value)} disabled={submitting} style={fieldInputStyle} />
            </label>
            {single && (
              <>
                <label style={fieldLabelStyle}>
                  取得元URL
                  <input
                    type="url"
                    value={sourceUrl}
                    onChange={(e) => setSourceUrl(e.target.value)}
                    disabled={submitting}
                    style={fieldInputStyle}
                  />
                </label>
                <label style={fieldLabelStyle}>
                  概要
                  <textarea
                    value={description}
                    onChange={(e) => setDescription(e.target.value)}
                    rows={3}
                    disabled={submitting}
                    style={{ ...fieldInputStyle, resize: 'vertical', fontFamily: 'inherit' }}
                  />
                </label>
              </>
            )}
            {plan.type === 'archives' && (
              <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
                空欄の項目は、cbzに書かれた内容のまま保存します。
              </div>
            )}
          </>
        )}

        {savedCount > 0 && <div style={{ fontSize: 12, color: 'var(--text-secondary)' }}>{savedCount}件を保存しました。</div>}
        {error && (
          <div role="alert" style={{ fontSize: 12, color: 'var(--danger)', overflowWrap: 'anywhere' }}>{error}</div>
        )}
        {progress && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 4 }}>
            <ProgressBar
              current={Math.round((progress.index + progress.ratio) * 100)}
              total={workCount * 100}
              label="保存の進み具合"
            />
            <span style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {progress.ratio < 1 ? '送信中...' : '保存中...'}
              {workCount > 1 && `(${progress.index + 1} / ${workCount}件)`}
            </span>
          </div>
        )}
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
          <button type="button" onClick={onClose} style={buttonStyle}>
            {submitting ? '中止' : 'キャンセル'}
          </button>
          <button type="submit" disabled={!canSubmit} style={{ ...buttonStyle, ...primaryButtonStyle, opacity: canSubmit ? 1 : 0.6 }}>
            {workCount > 1 ? `${workCount}件を保存` : '保存'}
          </button>
        </div>
      </form>
    </Modal>
  )
}

function PickButton({
  label,
  icon,
  disabled,
  onPick,
  folder = false,
}: {
  label: string
  icon: ReactNode
  disabled: boolean
  onPick: (files: File[]) => void
  folder?: boolean
}) {
  const inputRef = useRef<HTMLInputElement>(null)
  return (
    <>
      <button
        type="button"
        disabled={disabled}
        onClick={() => inputRef.current?.click()}
        style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}
      >
        {icon}
        {label}
      </button>
      <input
        ref={inputRef}
        type="file"
        multiple
        {...(folder ? { webkitdirectory: '' } : {})}
        aria-label={label}
        hidden
        onChange={(e) => {
          onPick([...(e.target.files ?? [])])
          // 同じファイルを外してから選び直しても、変更として届くようにする。
          e.target.value = ''
        }}
      />
    </>
  )
}
