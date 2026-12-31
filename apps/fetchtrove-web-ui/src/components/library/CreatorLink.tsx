import { ExternalLink } from 'lucide-react'

/** 取得元のクリエイターのページを新しいタブで開くリンク(`https://creators.example/alpha/user/123`)。 */
export default function CreatorLink({ url }: { url: string }) {
  return (
    <a
      href={url}
      target="_blank"
      rel="noopener noreferrer"
      title={url}
      style={{
        display: 'inline-flex',
        alignItems: 'center',
        gap: 4,
        fontSize: 12,
        color: 'var(--accent)',
        textDecoration: 'none',
        whiteSpace: 'nowrap',
        flexShrink: 0,
      }}
    >
      <ExternalLink size={12} />
      クリエイターのページ
    </a>
  )
}
