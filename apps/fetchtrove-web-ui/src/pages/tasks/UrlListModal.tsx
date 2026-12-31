import { Copy, Download, Link } from 'lucide-react'
import { useMemo, useState } from 'react'
import { buttonStyle } from '../../styles'
import type { ScrapeTask } from '../../types'
import { IconBadge } from './common'
import { fieldInputStyle, fieldLabelStyle, primaryButtonStyle } from './style'

/**
 * タスクに登録されたURLを1行1URLで一覧表示し、コピー/テキストファイルへの
 * 保存をできるようにする。「URLから一括登録」の入力欄へそのまま貼り戻せる
 * 形式にしたいので、同じURLのタスクが複数あっても1行にまとめる。
 */
export default function UrlListModal({ tasks, scopeLabel, onClose }: { tasks: ScrapeTask[]; scopeLabel: string; onClose: () => void }) {
  const [copied, setCopied] = useState(false)
  const urls = useMemo(() => [...new Set(tasks.map((t) => t.url))], [tasks])
  const text = urls.join('\n')

  const copy = () => {
    // クリップボードへのコピーに失敗しても(権限拒否等)テキスト欄から
    // 手で選択してコピーできるため、UI上は静かに無視する。
    navigator.clipboard
      .writeText(text)
      .then(() => {
        setCopied(true)
        setTimeout(() => setCopied(false), 1500)
      })
      .catch(() => {})
  }

  const download = () => {
    const href = URL.createObjectURL(new Blob([`${text}\n`], { type: 'text/plain' }))
    const a = document.createElement('a')
    a.href = href
    a.download = 'task-urls.txt'
    a.click()
    URL.revokeObjectURL(href)
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', gap: 14 }}>
      <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
        <IconBadge icon={<Link size={15} />} />
        <div style={{ fontSize: 14, fontWeight: 600 }}>URL一覧</div>
      </div>
      <label style={fieldLabelStyle}>
        {`${scopeLabel}のURL(${urls.length}件)`}
        <textarea
          readOnly
          value={text}
          rows={12}
          onFocus={(e) => e.target.select()}
          style={{ ...fieldInputStyle, fontFamily: 'monospace', fontSize: 12, resize: 'vertical', whiteSpace: 'pre', overflowX: 'auto' }}
        />
      </label>
      <div style={{ display: 'flex', justifyContent: 'flex-end', gap: 8, flexWrap: 'wrap', paddingTop: 12, borderTop: '1px solid var(--border)' }}>
        <button onClick={download} disabled={urls.length === 0} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
          <Download size={13} />
          テキストファイルで保存
        </button>
        <button onClick={copy} disabled={urls.length === 0} style={{ ...buttonStyle, display: 'flex', alignItems: 'center', gap: 6 }}>
          <Copy size={13} />
          {copied ? 'コピーしました' : 'コピー'}
        </button>
        <button onClick={onClose} style={{ ...buttonStyle, ...primaryButtonStyle }}>
          閉じる
        </button>
      </div>
    </div>
  )
}
