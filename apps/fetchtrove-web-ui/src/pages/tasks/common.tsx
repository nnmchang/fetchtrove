import type { ReactNode } from 'react'
import { ACCENT, ACCENT_SOFT } from './style'

/** URLや出力先フォルダなど、アイコン付きの補足情報1行。 */
export function InfoLine({ icon, title, children }: { icon: ReactNode; title?: string; children: ReactNode }) {
  return (
    <div style={{ display: 'flex', alignItems: 'center', gap: 5, fontSize: 12, color: 'var(--text-tertiary)', minWidth: 0 }} title={title}>
      <span style={{ display: 'flex', flexShrink: 0, color: 'var(--text-tertiary)' }}>{icon}</span>
      <span style={{ overflow: 'hidden', textOverflow: 'ellipsis', whiteSpace: 'nowrap' }}>{children}</span>
    </div>
  )
}

/** アイコンのみの正方形ボタン。ラベルは title 属性のツールチップとして提供する。 */
export function IconActionButton({
  icon,
  label,
  onClick,
  disabled,
  danger,
}: {
  icon: ReactNode
  label: string
  onClick: () => void
  disabled?: boolean
  danger?: boolean
}) {
  return (
    <button
      onClick={onClick}
      disabled={disabled}
      aria-label={label}
      title={label}
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: 30,
        height: 30,
        borderRadius: 8,
        border: '1px solid var(--border)',
        background: 'var(--surface)',
        color: disabled ? 'var(--text-faint)' : danger ? 'var(--danger)' : 'var(--text-secondary)',
        cursor: disabled ? 'default' : 'pointer',
        opacity: disabled ? 0.6 : 1,
      }}
    >
      {icon}
    </button>
  )
}

/**
 * オン/オフを切り替えるスイッチ。クリックで開く行の中にも置くため、Enter/Spaceの
 * キー操作が親へ伝わって詳細が開いてしまわないよう、ここで止める。
 */
export function ToggleSwitch({
  checked,
  label,
  title,
  onChange,
}: {
  checked: boolean
  label: string
  title?: string
  onChange: (checked: boolean) => void
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      title={title}
      onClick={() => onChange(!checked)}
      onKeyDown={(e) => e.stopPropagation()}
      style={{
        position: 'relative',
        width: 32,
        height: 18,
        padding: 0,
        border: 'none',
        borderRadius: 9,
        background: checked ? ACCENT : 'var(--text-faint)',
        cursor: 'pointer',
        flexShrink: 0,
        transition: 'background 0.15s',
      }}
    >
      <span
        style={{
          position: 'absolute',
          top: 2,
          left: checked ? 16 : 2,
          width: 14,
          height: 14,
          borderRadius: '50%',
          background: '#fff',
          transition: 'left 0.15s',
        }}
      />
    </button>
  )
}

export function IconBadge({ icon }: { icon: ReactNode }) {
  return (
    <span
      style={{
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        width: 26,
        height: 26,
        borderRadius: 7,
        background: ACCENT_SOFT,
        color: 'var(--accent-strong)',
        flexShrink: 0,
      }}
    >
      {icon}
    </span>
  )
}
