/** 状態を色付きの小さなラベルで示すバッジ。スクレイプ画面・タスク画面で使う。 */
export default function Badge({ label, color }: { label: string; color: string }) {
  return (
    <span
      style={{
        fontSize: 11,
        color: '#fff',
        background: color,
        padding: '2px 8px',
        borderRadius: 10,
        whiteSpace: 'nowrap',
        flexShrink: 0,
      }}
    >
      {label}
    </span>
  )
}
