import type { CSSProperties } from 'react'
import { buttonStyle } from '../../styles'

export const saveButtonStyle = (disabled: boolean): CSSProperties => ({
  ...buttonStyle,
  background: 'var(--accent)',
  borderColor: 'var(--accent)',
  color: '#fff',
  fontWeight: 600,
  opacity: disabled ? 0.6 : 1,
})

export const cardStyle: CSSProperties = {
  padding: 14,
  border: '1px solid var(--border)',
  borderRadius: 12,
  background: 'var(--surface)',
  display: 'flex',
  flexDirection: 'column',
  gap: 10,
}
