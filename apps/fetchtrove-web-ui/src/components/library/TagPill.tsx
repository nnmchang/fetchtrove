import { toggleTagSearch } from '../../libraryManager'
import { normalizeForSearch } from '../../searchQuery'

/**
 * クリックで検索語に`tag:`の語を足し引きできるタグピル。絞り込みに使っている
 * タグ(`activeTags`。検索語の`tag:`の値)を含むタグは強調表示する。カード・
 * 詳細パネルの両方で使う。
 */
export default function TagPill({ tag, activeTags }: { tag: string; activeTags: string[] }) {
  // 検索と同じく部分一致(全角・半角、大文字・小文字は区別しない)で判定する。
  const isActive = activeTags.some((f) => normalizeForSearch(tag).includes(normalizeForSearch(f)))
  const isExactlyActive = activeTags.includes(tag)
  return (
    <button
      onClick={(e) => {
        // カードを開くクリックへ伝播させない。そのタグちょうどの語が検索語に
        // あればクリックで外し、無ければ足す。
        e.stopPropagation()
        toggleTagSearch(tag)
      }}
      title={isExactlyActive ? `「${tag}」の絞り込みを解除` : `「${tag}」で絞り込む`}
      style={{
        fontSize: 10,
        color: isActive ? 'var(--accent-soft-text)' : 'var(--text-secondary)',
        background: isActive ? 'var(--accent-soft-bg)' : 'var(--surface-alt)',
        fontWeight: isActive ? 600 : 400,
        padding: '1px 6px',
        borderRadius: 8,
        whiteSpace: 'nowrap',
        border: isActive ? '1px solid var(--accent-strong)' : 'none',
        cursor: 'pointer',
      }}
    >
      {tag}
    </button>
  )
}
