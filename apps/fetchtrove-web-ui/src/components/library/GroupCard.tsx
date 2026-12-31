import { ExternalLink, Folder } from 'lucide-react'
import { memo, useState } from 'react'
import type { LibraryGroup } from '../../types'
import type { CardLayout } from './cardLayout'
import { groupDetail, groupLabel, type Grouping } from '../../libraryGroups'

/**
 * 一覧グリッドの、作者・クリエイターのフォルダ1つ分のカード。作品カード
 * (`WorkCard`)と同じ寸法で並べ、サムネイルには最も新しい作品のものを使う。
 */
const GroupCard = memo(function GroupCard({
  group,
  grouping,
  onOpen,
  layout,
}: {
  group: LibraryGroup
  grouping: Grouping | null
  onOpen: (group: LibraryGroup) => void
  layout: CardLayout
}) {
  const label = groupLabel(group, grouping)
  const detail = groupDetail(group, grouping)
  return (
    <div
      role="button"
      tabIndex={0}
      aria-label={`${label}のフォルダ(${group.count}作品)`}
      onClick={() => onOpen(group)}
      onKeyDown={(e) => {
        if (e.key === 'Enter' || e.key === ' ') {
          e.preventDefault()
          onOpen(group)
        }
      }}
      style={{
        display: 'flex',
        flexDirection: 'column',
        width: layout.cardWidth,
        flexShrink: 0,
        height: layout.rowHeight - 16,
        border: '1px solid var(--border)',
        borderRadius: 8,
        overflow: 'hidden',
        background: 'var(--surface)',
        cursor: 'pointer',
      }}
    >
      <div
        style={{
          height: layout.thumbnailHeight,
          flexShrink: 0,
          background: 'var(--surface-alt)',
          position: 'relative',
          display: 'flex',
          alignItems: 'center',
          justifyContent: 'center',
        }}
      >
        <GroupImage group={group} />
        <span
          style={{
            position: 'absolute',
            top: 6,
            left: 6,
            display: 'flex',
            alignItems: 'center',
            gap: 4,
            fontSize: 11,
            fontWeight: 600,
            color: '#fff',
            background: 'rgba(0, 0, 0, 0.6)',
            padding: '2px 7px 2px 5px',
            borderRadius: 10,
            pointerEvents: 'none',
          }}
        >
          <Folder size={12} />
          {group.count}
        </span>
        {group.creatorUrl && (
          // カード全体がフォルダを開くボタンなので、リンクのクリックはカードに伝えない。
          <a
            href={group.creatorUrl}
            target="_blank"
            rel="noopener noreferrer"
            title="クリエイターのページ"
            aria-label={`${label}のクリエイターのページ`}
            onClick={(e) => e.stopPropagation()}
            onKeyDown={(e) => e.stopPropagation()}
            style={{
              position: 'absolute',
              top: 6,
              right: 6,
              display: 'flex',
              alignItems: 'center',
              justifyContent: 'center',
              width: 24,
              height: 24,
              color: '#fff',
              background: 'rgba(0, 0, 0, 0.6)',
              borderRadius: 12,
            }}
          >
            <ExternalLink size={13} />
          </a>
        )}
      </div>
      <div style={{ padding: 10, overflow: 'hidden' }}>
        <div
          style={{
            fontSize: 13,
            fontWeight: 600,
            lineHeight: 1.3,
            display: '-webkit-box',
            WebkitLineClamp: 2,
            WebkitBoxOrient: 'vertical',
            overflow: 'hidden',
            overflowWrap: 'anywhere',
          }}
        >
          {label}
        </div>
        {detail && (
          <div
            title={detail}
            style={{
              fontSize: 11,
              color: 'var(--text-tertiary)',
              marginTop: 2,
              whiteSpace: 'nowrap',
              overflow: 'hidden',
              textOverflow: 'ellipsis',
            }}
          >
            {detail}
          </div>
        )}
        <div style={{ fontSize: 11, color: 'var(--text-tertiary)', marginTop: 2 }}>{group.count}作品</div>
      </div>
    </div>
  )
})

export default GroupCard

/** フォルダの画像。クリエイターのアイコンを優先し、無い(読み込めない)ときは最も新しい
 * 作品のサムネイル、それも無ければフォルダのマークにする。 */
function GroupImage({ group }: { group: LibraryGroup }) {
  const candidates = [group.iconUrl, group.thumbnailUrl].filter((url): url is string => !!url)
  const [failed, setFailed] = useState(0)
  const src = candidates[failed]
  if (!src) return <Folder size={36} color="var(--text-tertiary)" />
  return (
    <img
      key={src}
      src={src}
      alt=""
      loading="lazy"
      decoding="async"
      onError={() => setFailed((n) => n + 1)}
      style={{ width: '100%', height: '100%', objectFit: 'cover' }}
    />
  )
}
