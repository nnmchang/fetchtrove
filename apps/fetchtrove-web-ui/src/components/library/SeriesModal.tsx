import { useEffect, useId, useMemo, useState, type SyntheticEvent } from 'react'
import * as api from '../../api'
import { compareTitles, currentSeries, numberFromTop } from '../../series'
import { buttonStyle, inputStyle, smallButtonStyle } from '../../styles'
import type { WorkEntry, WorkSeries } from '../../types'
import Modal from '../ui/Modal'

/**
 * 選んだ作品のシリーズ名と巻を設定するダイアログ。今の値は作品のファイルから読む(一覧の値は、
 * まだ読み取っていないことがあるため)。
 */
export default function SeriesModal({
  dir,
  works,
  onSubmit,
  onClose,
}: {
  dir: string
  works: WorkEntry[]
  /** 保存する。通信に失敗したら例外を投げる(入力を残したまま理由を出す)。 */
  onSubmit: (series: string, works: { path: string; number: string }[]) => Promise<void>
  onClose: () => void
}) {
  const [current, setCurrent] = useState<WorkSeries[] | null>(null)
  const [names, setNames] = useState<string[]>([])
  const [series, setSeries] = useState('')
  const [numbers, setNumbers] = useState<Record<string, string>>({})
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const listId = useId()

  useEffect(() => {
    let closed = false
    const titles = new Map(works.map((w) => [w.path, w.title]))
    api
      .lookupSeries(works.map((w) => w.path))
      .then((found) => {
        if (closed) return
        setCurrent(found.map((w) => ({ ...w, title: titles.get(w.path) ?? w.title })).sort(compareTitles))
        setSeries(currentSeries(found).initial)
        setNumbers(Object.fromEntries(found.map((w) => [w.path, w.number ?? ''])))
      })
      .catch((e) => {
        if (!closed) setError(`今の設定を読めませんでした: ${(e as Error).message}`)
      })
    // シリーズは名前だけで見分けるため、既にある名前を選べるようにする。無くても設定はできる。
    api
      .listSeries(dir)
      .then((all) => {
        if (!closed) setNames(all.map((s) => s.name))
      })
      .catch(() => {})
    return () => {
      closed = true
    }
  }, [dir, works])

  const existing = useMemo(() => currentSeries(current ?? []).names, [current])
  const editable = (current ?? []).filter((w) => w.error === null)
  const clearing = series.trim() === ''
  const canSubmit = !submitting && editable.length > 0 && (!clearing || existing.length > 0)

  const submit = async (e: SyntheticEvent) => {
    e.preventDefault()
    if (!canSubmit) return
    setSubmitting(true)
    setError(null)
    try {
      await onSubmit(
        series.trim(),
        editable.map((w) => ({ path: w.path, number: clearing ? '' : (numbers[w.path] ?? '').trim() })),
      )
    } catch (err) {
      setError((err as Error).message)
      setSubmitting(false)
    }
  }

  return (
    <Modal onClose={onClose} width={520} ariaLabel="シリーズを設定">
      <form onSubmit={(e) => void submit(e)} style={{ display: 'flex', flexDirection: 'column', gap: 12 }}>
        <h2 style={{ margin: 0, fontSize: 16 }}>シリーズを設定</h2>
        <label style={{ display: 'flex', flexDirection: 'column', gap: 4, fontSize: 12, color: 'var(--text-secondary)' }}>
          シリーズ名
          <input
            value={series}
            onChange={(e) => setSeries(e.target.value)}
            list={listId}
            disabled={submitting || current === null}
            style={{ ...inputStyle, fontSize: 14 }}
          />
        </label>
        <datalist id={listId}>
          {names.map((name) => (
            <option key={name} value={name} />
          ))}
        </datalist>
        {existing.length > 1 && (
          <div style={{ fontSize: 12, color: 'var(--text-secondary)', overflowWrap: 'anywhere' }}>
            違うシリーズの作品が混ざっています({existing.join('、')})。保存すると、すべて同じ設定になります。
          </div>
        )}
        {current === null && !error && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}
        {current && (
          <>
            <div style={{ display: 'flex', alignItems: 'center', gap: 8, fontSize: 12, color: 'var(--text-tertiary)' }}>
              <span>巻は「3.5」や「上」でもよく、空でもかまいません</span>
              <button
                type="button"
                onClick={() => setNumbers((now) => ({ ...now, ...numberFromTop(current) }))}
                disabled={submitting || clearing}
                style={{ ...smallButtonStyle, marginLeft: 'auto', flexShrink: 0 }}
              >
                上から連番を入れる
              </button>
            </div>
            <ul aria-label="作品と巻" style={{ listStyle: 'none', margin: 0, padding: 0, maxHeight: '40vh', overflow: 'auto' }}>
              {current.map((work) => (
                <li
                  key={work.path}
                  style={{ display: 'flex', alignItems: 'center', gap: 8, padding: '5px 2px', borderBottom: '1px solid var(--border)' }}
                >
                  <div style={{ flex: 1, minWidth: 0, fontSize: 13, overflowWrap: 'anywhere' }}>
                    {work.title}
                    {work.error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>設定できません: {work.error}</div>}
                  </div>
                  {!work.error && (
                    <input
                      aria-label={`${work.title}の巻`}
                      value={numbers[work.path] ?? ''}
                      onChange={(e) => setNumbers((now) => ({ ...now, [work.path]: e.target.value }))}
                      disabled={submitting || clearing}
                      style={{ ...inputStyle, width: 72, flexShrink: 0, boxSizing: 'border-box' }}
                    />
                  )}
                </li>
              ))}
            </ul>
          </>
        )}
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
              opacity: canSubmit ? 1 : 0.6,
              ...(clearing && existing.length > 0
                ? { borderColor: 'var(--danger)', color: 'var(--danger)' }
                : { background: 'var(--accent)', borderColor: 'var(--accent)', color: '#fff' }),
            }}
          >
            {submitting ? '保存中...' : clearing && existing.length > 0 ? 'シリーズの設定を消す' : '保存'}
          </button>
        </div>
      </form>
    </Modal>
  )
}
