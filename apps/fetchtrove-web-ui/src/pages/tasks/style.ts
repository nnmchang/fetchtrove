import type { CSSProperties } from 'react'
import { inputStyle } from '../../styles'

export const ACCENT = 'var(--accent)'
export const ACCENT_SOFT = 'var(--accent-soft-bg)'

export const fieldLabelStyle: CSSProperties = {
  display: 'flex',
  flexDirection: 'column',
  gap: 4,
  fontSize: 12,
  color: 'var(--text-secondary)',
}

export const fieldInputStyle: CSSProperties = {
  ...inputStyle,
  width: '100%',
  boxSizing: 'border-box',
}

export const primaryButtonStyle: CSSProperties = {
  background: ACCENT,
  borderColor: ACCENT,
  color: '#fff',
  fontWeight: 600,
}
