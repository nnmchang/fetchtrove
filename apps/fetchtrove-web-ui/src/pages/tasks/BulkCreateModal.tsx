import { ListPlus, Play } from 'lucide-react'
import { useMemo, useState, type FormEvent } from 'react'
import type { BulkCreateResult, TaskOptions } from '../../api'
import { parseTaskUrls } from '../../bulkTaskUrls'
import { buttonStyle } from '../../styles'
import { createTasksBulk, runTasks } from '../../taskManager'
import { IconBadge } from './common'
import { fieldInputStyle, fieldLabelStyle, primaryButtonStyle } from './style'
import TaskOptionFields from './TaskOptionFields'

const DEFAULT_OPTIONS: TaskOptions = {
  outputDir: 'output',
  force: false,
  autoRun: false,
  skipKnownListing: false,
  usePageCache: false,
  downloadExternalLinks: false,
  intervalMinutes: 60,
}

/**
 * 貼り付けたURLの一覧(1行1URL)から、共通のオプションでタスクをまとめて
 * 登録する。登録後は同じモーダル内でURLごとの結果(登録/スキップ/失敗)を
 * 表示し、失敗したURLだけを入力欄に戻してやり直せるようにする。
 */
export default function BulkCreateModal({ onClose }: { onClose: () => void }) {
  const [text, setText] = useState('')
  const [options, setOptions] = useState<TaskOptions>(DEFAULT_OPTIONS)
  const [fetchTitles, setFetchTitles] = useState(true)
  const [submitting, setSubmitting] = useState(false)
  const [titleProgress, setTitleProgress] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const [results, setResults] = useState<BulkCreateResult[] | null>(null)

  const parsed = useMemo(() => parseTaskUrls(text), [text])
  const canSubmit = !submitting && parsed.urls.length > 0 && options.outputDir.trim() !== ''

  const submit = async (e: FormEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setSubmitting(true)
    setTitleProgress(0)
    setError(null)
    try {
      setResults(await createTasksBulk(parsed.urls, { ...options, outputDir: options.outputDir.trim() }, fetchTitles, setTitleProgress))
    } catch (err) {
      setError((err as Error).message)
    } finally {
      setSubmitting(false)
    }
  }

  if (results) {
    const created = results.flatMap((r) => (r.status === 'created' ? [r.task] : []))
    const failed = results.filter((r) => r.status === 'failed')
    const skipped = results.filter((r) => r.status === 'skipped')
    const retryFailed = () => {
      setText(failed.map((r) => r.url).join('\n'))
      setResults(null)
    }
    return (
      <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <IconBadge icon={<ListPlus size={15} />} />
          <div style={{ fontSize: 14, fontWeight: 600 }}>一括登録の結果</div>
        </div>
        <div style={{ fontSize: 13 }}>
          登録 {created.length}件 / スキップ {skipped.length}件 / 失敗 {failed.length}件
        </div>
        {(failed.length > 0 || skipped.length > 0) && (
          <div style={{ display: 'flex', flexDirection: 'column', gap: 6, maxHeight: 260, overflow: 'auto', fontSize: 12 }}>
            {[...failed, ...skipped].map((r) => (
              <div key={`${r.status}:${r.url}`} style={{ borderTop: '1px solid var(--border)', paddingTop: 6 }}>
                <div style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }} title={r.url}>
                  {r.url}
                </div>
                <div style={{ color: r.status === 'failed' ? 'var(--danger)' : 'var(--text-tertiary)' }}>
                  {r.status === 'failed' ? `失敗: ${r.error}` : r.status === 'skipped' ? `スキップ: ${r.reason}` : ''}
                </div>
              </div>
            ))}
          </div>
        )}
        <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap', paddingTop: 12, borderTop: '1px solid var(--border)' }}>
          {failed.length > 0 && (
            <button onClick={retryFailed} style={buttonStyle}>
              失敗したURLを入力し直す
            </button>
          )}
          {created.length > 0 && (
            <button
              onClick={() => {
                runTasks(created.map((t) => t.id))
                onClose()
              }}
              style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}
            >
              <Play size={13} />
              登録したタスクを今すぐ実行
            </button>
          )}
          <button onClick={onClose} style={{ ...buttonStyle, ...primaryButtonStyle }}>
            閉じる
          </button>
        </div>
      </div>
    )
  }

  return (
    <form onSubmit={submit} style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<ListPlus size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>URLから一括登録</div>
      </div>
      <label style={fieldLabelStyle}>
        URL(1行に1つ。同じURLのタスクが既にあればスキップします)
        <textarea
          value={text}
          onChange={(e) => setText(e.target.value)}
          rows={8}
          placeholder={'https://example.com/works/1\nhttps://example.com/works/2'}
          style={{ ...fieldInputStyle, fontFamily: 'monospace', fontSize: 12, resize: 'vertical' }}
          disabled={submitting}
          autoFocus
        />
      </label>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        {parsed.urls.length}件のURL
        {parsed.duplicates > 0 && ` / 重複 ${parsed.duplicates}件は除外`}
        {parsed.invalid.length > 0 && (
          <span style={{ color: 'var(--danger)' }} title={parsed.invalid.join('\n')}>
            {` / URLとして読めない ${parsed.invalid.length}件は除外`}
          </span>
        )}
      </div>
      <label style={fieldLabelStyle}>
        出力先フォルダ
        <input
          value={options.outputDir}
          onChange={(e) => setOptions({ ...options, outputDir: e.target.value })}
          style={fieldInputStyle}
          disabled={submitting}
        />
      </label>
      <TaskOptionFields options={options} onChange={(patch) => setOptions({ ...options, ...patch })} />
      <label
        style={{ display: 'flex', alignItems: 'center', gap: 4, fontSize: 13 }}
        title="各URLのページにアクセスし、<title>をタスク名にします。取得できなかったURLはURLをそのままタスク名にします"
      >
        <input type="checkbox" checked={fetchTitles} onChange={(e) => setFetchTitles(e.target.checked)} disabled={submitting} />
        ページタイトルからタスク名を取得する
      </label>
      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>登録に失敗しました: {error}</div>}
      <div style={{ display: 'flex', justifyContent: 'flex-end', alignItems: 'center', gap: 8, paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        {submitting && (
          <span style={{ fontSize: 12, color: 'var(--text-tertiary)', marginRight: 'auto' }}>
            {fetchTitles && titleProgress < parsed.urls.length
              ? `タイトルを取得中...(${titleProgress} / ${parsed.urls.length})`
              : '登録中...'}
          </span>
        )}
        <button type="button" onClick={onClose} style={buttonStyle}>
          キャンセル
        </button>
        <button type="submit" disabled={!canSubmit} style={{ ...buttonStyle, ...primaryButtonStyle, opacity: canSubmit ? 1 : 0.6 }}>
          {parsed.urls.length > 0 ? `${parsed.urls.length}件を登録` : '登録'}
        </button>
      </div>
    </form>
  )
}
