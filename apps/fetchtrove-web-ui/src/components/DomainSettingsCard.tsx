import { Plus, Server, Trash2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { getDomainRules, updateDomainRules } from '../api'
import { buttonStyle, inputStyle, smallButtonStyle } from '../styles'
import type { DomainRule } from '../types'

/** 入力中の1行。空欄(=指定しない)を表せるよう、数値も文字列で持つ。 */
interface Row {
  key: number
  pattern: string
  minIntervalMs: string
  concurrency: string
}

let nextKey = 0

function toRow(rule?: DomainRule): Row {
  return {
    key: nextKey++,
    pattern: rule?.pattern ?? '',
    minIntervalMs: rule?.minIntervalMs?.toString() ?? '',
    concurrency: rule?.concurrency?.toString() ?? '',
  }
}

/** 空欄は`null`(指定しない)。整数でなければエラー。 */
function parseCount(value: string, label: string, pattern: string): number | null {
  const text = value.trim()
  if (text === '') return null
  if (!/^\d+$/.test(text)) throw new Error(`「${pattern}」の${label}は0以上の整数で入力してください`)
  return Number(text)
}

function toRules(rows: Row[]): DomainRule[] {
  return rows
    .filter((row) => row.pattern.trim() !== '' || row.minIntervalMs.trim() !== '' || row.concurrency.trim() !== '')
    .map((row) => {
      const pattern = row.pattern.trim()
      if (pattern === '') throw new Error('ドメインを入力してください')
      return {
        pattern,
        minIntervalMs: parseCount(row.minIntervalMs, 'リクエスト間隔', pattern),
        concurrency: parseCount(row.concurrency, '同時実行数', pattern),
      }
    })
}

/**
 * ドメインごとのリクエスト間隔・同時実行数。対象サイトへの負荷を左右する運用設定
 * なので管理者だけに表示する。保存すると、サーバーの再起動なしに次のリクエストから
 * 反映される。
 */
export default function DomainSettingsCard() {
  const [rows, setRows] = useState<Row[] | null>(null)
  const [saved, setSaved] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)

  useEffect(() => {
    getDomainRules()
      .then((rules) => setRows(rules.map(toRow)))
      .catch((e) => setError((e as Error).message))
  }, [])

  const change = (key: number, patch: Partial<Row>) => {
    setRows((current) => current?.map((row) => (row.key === key ? { ...row, ...patch } : row)) ?? null)
    setSaved(false)
  }

  const save = async () => {
    if (rows === null) return
    setError(null)
    setSaved(false)
    let rules: DomainRule[]
    try {
      rules = toRules(rows)
    } catch (e) {
      setError((e as Error).message)
      return
    }
    setSaving(true)
    try {
      await updateDomainRules(rules)
      // サーバーが正規化した値(小文字化・パターン順)に合わせる。
      setRows((await getDomainRules()).map(toRow))
      setSaved(true)
    } catch (e) {
      setError((e as Error).message)
    } finally {
      setSaving(false)
    }
  }

  return (
    <form
      data-testid="domain-settings-card"
      onSubmit={(e) => {
        e.preventDefault()
        void save()
      }}
      style={{
        padding: 14,
        border: '1px solid var(--border)',
        borderRadius: 12,
        background: 'var(--surface)',
        display: 'flex',
        flexDirection: 'column',
        gap: 10,
      }}
    >
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <Server size={15} color="var(--accent-strong)" />
        <div style={{ fontSize: 14, fontWeight: 600 }}>ドメイン別の設定</div>
      </div>
      <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
        ドメインごとに、リクエスト間隔(ミリ秒)と同時実行数(同時に送るリクエスト数の上限)を指定できます。
        <code style={{ margin: '0 2px' }}>example.com</code>はサブドメインを含み、
        <code style={{ margin: '0 2px' }}>*.example.com</code>はサブドメインのみ、
        <code style={{ margin: '0 2px' }}>*</code>
        はすべてのサイトに当てはまります。複数当てはまる場合は最も具体的なものを使います。空欄にした項目は、リクエスト間隔なら上の「ダウンロード設定」の値、同時実行数なら制限なしになります。画像の配信元が別ドメイン(CDN)のサイトでは、そのドメインも登録してください。
      </div>

      {rows?.map((row) => (
        <div key={row.key} data-testid="domain-rule" style={{ display: 'flex', gap: 6, flexWrap: 'wrap' }}>
          <input
            aria-label="ドメイン"
            value={row.pattern}
            placeholder="example.com"
            disabled={saving}
            onChange={(e) => change(row.key, { pattern: e.target.value })}
            style={{ ...inputStyle, flex: '2 1 180px', minWidth: 0, fontFamily: 'monospace' }}
          />
          <input
            aria-label="リクエスト間隔(ミリ秒)"
            value={row.minIntervalMs}
            placeholder="間隔(ミリ秒)"
            inputMode="numeric"
            disabled={saving}
            onChange={(e) => change(row.key, { minIntervalMs: e.target.value })}
            style={{ ...inputStyle, flex: '1 1 110px', minWidth: 0 }}
          />
          <input
            aria-label="同時実行数"
            value={row.concurrency}
            placeholder="同時実行数"
            inputMode="numeric"
            disabled={saving}
            onChange={(e) => change(row.key, { concurrency: e.target.value })}
            style={{ ...inputStyle, flex: '1 1 110px', minWidth: 0 }}
          />
          <button
            type="button"
            aria-label={`${row.pattern || 'この行'}を削除`}
            disabled={saving}
            onClick={() => {
              setRows(rows.filter((r) => r.key !== row.key))
              setSaved(false)
            }}
            style={{ ...smallButtonStyle, display: 'flex', alignItems: 'center' }}
          >
            <Trash2 size={14} />
          </button>
        </div>
      ))}
      {rows?.length === 0 && (
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>ドメイン別の設定はありません。</div>
      )}

      <div style={{ display: 'flex', gap: 8, flexWrap: 'wrap' }}>
        <button
          type="button"
          disabled={saving || rows === null}
          onClick={() => {
            setRows([...(rows ?? []), toRow()])
            setSaved(false)
          }}
          style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 4 }}
        >
          <Plus size={14} />
          ドメインを追加
        </button>
        <button
          type="submit"
          disabled={saving || rows === null}
          style={{ ...buttonStyle, opacity: saving || rows === null ? 0.6 : 1 }}
        >
          保存
        </button>
      </div>
      {saved && <div style={{ fontSize: 12, color: 'var(--success-soft-text)' }}>保存しました。</div>}
      {error && <div style={{ fontSize: 12, color: 'var(--danger)' }}>{error}</div>}
    </form>
  )
}
