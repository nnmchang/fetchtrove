import { ArrowDown, ArrowUp, ChevronsUpDown } from 'lucide-react'
import type { CSSProperties, MouseEvent, ReactNode } from 'react'
import type { SortDir, SortKey } from './types'

/** テーブルヘッダーの通常セル。 */
export function Th({ children, style }: { children: ReactNode; style?: CSSProperties }) {
  return (
    <th
      style={{
        padding: '8px 10px',
        fontSize: 11,
        fontWeight: 600,
        color: 'var(--text-tertiary)',
        textAlign: 'left',
        whiteSpace: 'nowrap',
        ...style,
      }}
    >
      {children}
    </th>
  )
}

/** クリックでソートを切り替えるテーブルヘッダーセル。 */
export function SortableTh({
  label,
  sortKey,
  activeKey,
  dir,
  onSort,
}: {
  label: string
  sortKey: SortKey
  activeKey: SortKey
  dir: SortDir
  onSort: (key: SortKey) => void
}) {
  const active = sortKey === activeKey
  return (
    <Th>
      <button
        onClick={() => onSort(sortKey)}
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 4,
          border: 'none',
          background: 'transparent',
          padding: 0,
          font: 'inherit',
          color: active ? 'var(--text)' : 'inherit',
          cursor: 'pointer',
        }}
      >
        {label}
        {active ? dir === 'asc' ? <ArrowUp size={12} /> : <ArrowDown size={12} /> : <ChevronsUpDown size={12} style={{ opacity: 0.4 }} />}
      </button>
    </Th>
  )
}

/** テーブルの通常セル。 */
export function Td({
  children,
  style,
  onClick,
}: {
  children: ReactNode
  style?: CSSProperties
  onClick?: (e: MouseEvent<HTMLTableCellElement>) => void
}) {
  return (
    <td onClick={onClick} style={{ padding: '10px', verticalAlign: 'middle', ...style }}>
      {children}
    </td>
  )
}
