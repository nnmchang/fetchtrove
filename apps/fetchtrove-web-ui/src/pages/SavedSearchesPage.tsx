import { Bookmark, Pencil, Trash2 } from 'lucide-react'
import { useEffect, useMemo, useState, type CSSProperties } from 'react'
import { Link } from 'react-router-dom'
import {
  applyLibraryUrlState,
  deleteFavorite,
  reloadFavorites,
  renameFavorite,
  useLibraryState,
} from '../libraryManager'
import { DEFAULT_LIBRARY_URL_STATE, libraryHref } from '../libraryUrl'
import { filterSavedSearches, savedSearchQuery, savedSearchUrlState, type SavedSearchSort } from '../savedSearches'
import { inputStyle, pageContentStyle, selectStyle, smallButtonStyle } from '../styles'
import type { SearchFavorite, SortKey } from '../types'

const SORT_KEY_LABELS: Record<SortKey, string> = {
  title: 'タイトル',
  author: '作者',
  pageCount: 'ページ数',
  path: 'ファイルパス',
  publishedAt: '掲載日',
  rating: 'レーティング',
  relevance: '関連度',
}

/**
 * 作品一覧の検索条件に名前を付けて保存したもの(保存した検索)の一覧。
 * 作品一覧の検索欄の下に並べると数が増えたときに探しにくいため、
 * 名前での絞り込み・並び替え・名前の変更・削除はこの画面で行う。
 * 保存は作品一覧の「この条件を保存」から行う。
 */
export default function SavedSearchesPage() {
  useEffect(() => {
    document.title = '保存した検索 - FetchTrove'
  }, [])

  const { favorites } = useLibraryState()
  const [loaded, setLoaded] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [filter, setFilter] = useState('')
  const [sort, setSort] = useState<SavedSearchSort>('newest')

  useEffect(() => {
    reloadFavorites()
      .catch((e) => setError((e as Error).message))
      .finally(() => setLoaded(true))
  }, [])

  const visible = useMemo(() => filterSavedSearches(favorites, filter, sort), [favorites, filter, sort])

  const run = (action: Promise<void>) => {
    setError(null)
    action.catch((e) => setError((e as Error).message))
  }

  return (
    <div style={{ height: '100%', overflow: 'auto', background: 'var(--bg)', padding: 16 }}>
      <div style={pageContentStyle}>
        <div style={{ display: 'flex', alignItems: 'center', gap: 8 }}>
          <span style={iconBadgeStyle}>
            <Bookmark size={15} />
          </span>
          <h1 style={{ fontSize: 15, fontWeight: 600, margin: 0 }}>保存した検索</h1>
          {loaded && (
            <span data-testid="saved-search-count" style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
              {favorites.length}件
            </span>
          )}
        </div>
        <div style={{ fontSize: 12, color: 'var(--text-tertiary)' }}>
          作品一覧の検索条件(検索語・フォルダ・並び替え)に名前を付けて保存したものです。名前を押すと、その条件で作品一覧を開きます。新しく保存するには、作品一覧で条件を指定して「この条件を保存」を使ってください。
        </div>

        {error && <div style={{ color: 'var(--danger)', fontSize: 13 }}>{error}</div>}
        {!loaded && <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>読み込み中...</div>}

        {loaded && favorites.length === 0 && (
          <div style={{ ...noticeStyle, color: 'var(--text-secondary)' }}>
            まだありません。<Link to="/library">作品一覧</Link>で条件を指定して保存してください。
          </div>
        )}

        {favorites.length > 0 && (
          <>
            <div style={{ display: 'flex', gap: 6, flexWrap: 'wrap', alignItems: 'center' }}>
              <input
                aria-label="名前・検索語で絞り込み"
                value={filter}
                onChange={(e) => setFilter(e.target.value)}
                placeholder="名前・検索語で絞り込み"
                style={{ ...inputStyle, flex: '1 1 220px', minWidth: 0, fontSize: 13 }}
              />
              <select
                aria-label="並び替え"
                value={sort}
                onChange={(e) => setSort(e.target.value as SavedSearchSort)}
                style={selectStyle}
              >
                <option value="newest">新しい順</option>
                <option value="oldest">古い順</option>
                <option value="name">名前順</option>
              </select>
            </div>
            {visible.length === 0 ? (
              <div style={{ fontSize: 13, color: 'var(--text-tertiary)' }}>一致するものはありません</div>
            ) : (
              <ul data-testid="saved-search-list" style={listStyle}>
                {visible.map((fav) => (
                  <SavedSearchRow
                    key={fav.id}
                    fav={fav}
                    onRename={(name) => run(renameFavorite(fav.id, name))}
                    onDelete={() => {
                      if (window.confirm(`「${fav.name}」を削除しますか?`)) run(deleteFavorite(fav.id))
                    }}
                  />
                ))}
              </ul>
            )}
          </>
        )}
      </div>
    </div>
  )
}

function SavedSearchRow({
  fav,
  onRename,
  onDelete,
}: {
  fav: SearchFavorite
  onRename: (name: string) => void
  onDelete: () => void
}) {
  const [editing, setEditing] = useState(false)
  const [nameInput, setNameInput] = useState(fav.name)
  const urlState = savedSearchUrlState(fav)
  const query = savedSearchQuery(fav)

  const commitRename = () => {
    const name = nameInput.trim()
    if (name && name !== fav.name) onRename(name)
    setEditing(false)
  }

  const details = [
    fav.dir !== DEFAULT_LIBRARY_URL_STATE.dir ? `フォルダ: ${fav.dir}` : null,
    `並び替え: ${SORT_KEY_LABELS[fav.sortKey] ?? fav.sortKey}${fav.sortKey === 'relevance' ? '' : fav.sortOrder === 'asc' ? ' ↑' : ' ↓'}`,
    `保存日: ${new Date(fav.createdAt * 1000).toLocaleDateString()}`,
  ].filter(Boolean)

  return (
    <li data-testid="saved-search-row" style={rowStyle}>
      <div style={{ flex: 1, minWidth: 0, display: 'flex', flexDirection: 'column', gap: 4 }}>
        {editing ? (
          <input
            aria-label="新しい名前"
            autoFocus
            value={nameInput}
            onChange={(e) => setNameInput(e.target.value)}
            onKeyDown={(e) => {
              if (e.key === 'Enter') commitRename()
              if (e.key === 'Escape') {
                setNameInput(fav.name)
                setEditing(false)
              }
            }}
            onBlur={commitRename}
            style={{ ...inputStyle, fontSize: 14, padding: '4px 8px' }}
          />
        ) : (
          <Link
            to={libraryHref(urlState)}
            // 条件の無い`/library`へは直前の表示を続ける仕様のため(LibraryPage)、
            // 遷移前にストアへ反映しておき、どの条件でも保存した通りに開く。
            onClick={() => applyLibraryUrlState(urlState)}
            style={{ fontSize: 14, fontWeight: 600, color: 'var(--text)', textDecoration: 'none', overflowWrap: 'anywhere' }}
          >
            {fav.name}
          </Link>
        )}
        <code style={{ fontSize: 12, color: query ? 'var(--text-secondary)' : 'var(--text-tertiary)', overflowWrap: 'anywhere' }}>
          {query || '(検索語なし)'}
        </code>
        <div style={{ fontSize: 11, color: 'var(--text-tertiary)' }}>{details.join(' · ')}</div>
      </div>
      <div style={{ display: 'flex', gap: 4, flexShrink: 0 }}>
        <button
          onClick={() => {
            setNameInput(fav.name)
            setEditing(true)
          }}
          aria-label={`${fav.name}の名前を変更`}
          title="名前を変更"
          style={iconButtonStyle}
        >
          <Pencil size={14} />
        </button>
        <button onClick={onDelete} aria-label={`${fav.name}を削除`} title="削除" style={iconButtonStyle}>
          <Trash2 size={14} />
        </button>
      </div>
    </li>
  )
}

const iconBadgeStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'center',
  justifyContent: 'center',
  width: 26,
  height: 26,
  borderRadius: 7,
  background: 'var(--accent-soft-bg)',
  color: 'var(--accent-strong)',
  flexShrink: 0,
}

const noticeStyle: CSSProperties = {
  padding: 12,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  fontSize: 13,
}

const listStyle: CSSProperties = {
  listStyle: 'none',
  margin: 0,
  padding: 0,
  border: '1px solid var(--border)',
  borderRadius: 10,
  background: 'var(--surface)',
  overflow: 'hidden',
}

const rowStyle: CSSProperties = {
  display: 'flex',
  alignItems: 'flex-start',
  gap: 8,
  padding: '10px 12px',
  borderTop: '1px solid var(--border)',
  marginTop: -1,
}

const iconButtonStyle: CSSProperties = {
  ...smallButtonStyle,
  display: 'flex',
  alignItems: 'center',
  padding: 6,
}
