/** ファイルをドラッグしている間、落とすとどうなるかを重ねて示す。親要素は`position: relative`にする。 */
export default function DropOverlay({ label }: { label: string }) {
  return (
    <div
      style={{
        position: 'absolute',
        inset: 0,
        zIndex: 2,
        pointerEvents: 'none',
        display: 'flex',
        alignItems: 'center',
        justifyContent: 'center',
        padding: 16,
        textAlign: 'center',
        border: '2px dashed var(--accent)',
        borderRadius: 8,
      }}
    >
      <span
        style={{
          padding: '8px 14px',
          borderRadius: 8,
          background: 'var(--accent)',
          color: '#fff',
          fontSize: 13,
          fontWeight: 600,
        }}
      >
        {label}
      </span>
    </div>
  )
}
