/** 導入・更新・削除の途中経過と結果。 */
export default function Notice({ notice }: { notice: { text: string; error: boolean } }) {
  return (
    <div
      aria-live="polite"
      style={{
        fontSize: 13,
        color: notice.error ? 'var(--danger)' : 'var(--text)',
        overflowWrap: 'anywhere',
        whiteSpace: 'pre-line',
      }}
    >
      {notice.text}
    </div>
  )
}
