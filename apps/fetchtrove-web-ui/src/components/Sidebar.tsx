import { Library, Plus } from 'lucide-react'
import { useEffect, useState, type CSSProperties, type ReactNode } from 'react'
import { Link, useLocation, useNavigate } from 'react-router-dom'
import { PLUGINS_CHANGED_EVENT } from '../pluginInstall'
import { listSites } from '../api'
import { useAuthState } from '../authManager'
import { folderHref, sourceGroupHref, useLibraryState } from '../libraryManager'
import { CLEAR_CONDITIONS } from '../libraryUrl'
import { buildNavSections, findSection } from '../navSections'
import { useTaskManagerState } from '../taskManager'
import type { SourceGroup } from '../types'
import { loadUserFolders, useUserFolders } from '../userFolders'
import CreateFolderModal from './library/CreateFolderModal'

// ビューアは作品一覧から作品を選んで開くものであり、パス無しで単独の
// 行き先として意味を持たない(直接そこへ遷移する手段が無い)ため、
// サイドバーの並列項目としては置かない。
// ログアウトも同様にここには置かない: 他のナビゲーションと同格の
// タップ対象になり誤操作しやすいため、「設定」タブの中に置く。
// 項目はセクション単位(navSections.ts)で、セクションを選ぶとその先頭
// ページへ移動する。セクション内の各ページへはSectionTabsで切り替える。
export default function Sidebar({ isMobile }: { isMobile: boolean }) {
  const { running } = useTaskManagerState()
  const { user } = useAuthState()
  const lib = useLibraryState()
  const { pathname } = useLocation()
  const activeTaskCount = [...running.values()].filter((r) => r.active).length
  const sections = buildNavSections(user?.permissions ?? [])
  const current = findSection(sections, pathname)
  const items = sections.map((s) => ({ to: s.pages[0].to, label: s.label, icon: s.icon, isActive: s === current }))

  // 「作品一覧」の子メニュー(取得元グループ)は、ロード済みプラグインが
  // 対応するサイトから作る。作品一覧の索引から集めるとライブラリの
  // スキャンを待つ分だけ表示が遅れるため。マウント時と、管理画面で
  // プラグインを導入・削除したときに取る。
  const [sites, setSites] = useState<SourceGroup[]>([])
  useEffect(() => {
    const load = () => {
      listSites()
        .then(setSites)
        .catch(() => {})
    }
    load()
    window.addEventListener(PLUGINS_CHANGED_EVENT, load)
    return () => window.removeEventListener(PLUGINS_CHANGED_EVENT, load)
  }, [])
  // 専用のプラグインが1つも無ければ、保存済みの作品の取得元を出す
  // (プラグインが無くても、保存済みの作品を取得元で絞り込めるように)。
  const sourceGroups = sites.length > 0 ? sites : lib.sources

  // ユーザーがライブラリの中に作ったフォルダ。取得元と同じように開ける。
  const { folders } = useUserFolders()
  // 選択中のものをもう一度押すと解除する。別の画面から押したときは、解除せずに開く。
  const isLibraryOpen = pathname === '/library'
  useEffect(() => {
    void loadUserFolders(lib.dir)
  }, [lib.dir])
  const canEditFolders = user?.permissions.includes('tasks') ?? false
  const [creatingFolder, setCreatingFolder] = useState(false)
  const navigate = useNavigate()

  const pulseStyle = (
    <style>{`
      @keyframes fetchtrove-pulse {
        0%, 100% { opacity: 1; }
        50% { opacity: 0.3; }
      }
    `}</style>
  )

  // 画面が狭い(スマホ)場合は縦の固定サイドバーだと閲覧領域を圧迫しすぎる
  // ため、画面下部のタブバー(アイコン+短いラベル)に切り替える。
  // 「実行中」は各アイテムのアイコン右上に点滅ドットで示すだけにし、
  // 横幅の制約が厳しいタブバーでは文章を出さない。
  if (isMobile) {
    return (
      <nav
        style={{
          width: '100%',
          flexShrink: 0,
          background: '#1a1a1f',
          color: '#e5e5ea',
          display: 'flex',
          flexDirection: 'column',
          borderTop: '1px solid #2a2a31',
          paddingBottom: 'env(safe-area-inset-bottom)',
        }}
      >
        <Link
          to="/home"
          style={{
            display: 'flex',
            alignItems: 'center',
            gap: 6,
            fontWeight: 600,
            fontSize: 12,
            padding: '6px 10px 2px',
            color: 'inherit',
            textDecoration: 'none',
          }}
        >
          <Library size={14} color="#8b5cf6" />
          FetchTrove
        </Link>
        <div style={{ display: 'flex' }}>
          {items.map(({ to, label, icon: Icon, isActive }) => {
            const showDot = to === '/tasks' && activeTaskCount > 0
            return (
              <Link
                key={to}
                to={to}
                aria-current={isActive ? 'page' : undefined}
                style={{
                  flex: 1,
                  minWidth: 0,
                  display: 'flex',
                  flexDirection: 'column',
                  alignItems: 'center',
                  justifyContent: 'center',
                  gap: 3,
                  padding: '8px 4px',
                  color: isActive ? '#fff' : '#8b8b93',
                  textDecoration: 'none',
                }}
              >
                <span style={{ position: 'relative' }}>
                  <Icon size={18} />
                  {showDot && (
                    <span
                      style={{
                        position: 'absolute',
                        top: -2,
                        right: -4,
                        width: 6,
                        height: 6,
                        borderRadius: '50%',
                        background: '#8b5cf6',
                        animation: 'fetchtrove-pulse 1.2s ease-in-out infinite',
                      }}
                    />
                  )}
                </span>
                <span style={{ fontSize: 10, whiteSpace: 'nowrap', overflow: 'hidden', textOverflow: 'ellipsis', maxWidth: '100%' }}>
                  {label}
                </span>
              </Link>
            )
          })}
        </div>
        {pulseStyle}
      </nav>
    )
  }

  return (
    <nav
      style={{
        width: 180,
        flexShrink: 0,
        height: '100%',
        background: '#1a1a1f',
        color: '#e5e5ea',
        display: 'flex',
        flexDirection: 'column',
        padding: '16px 10px',
      }}
    >
      <Link
        to="/home"
        style={{
          display: 'flex',
          alignItems: 'center',
          gap: 8,
          fontWeight: 600,
          fontSize: 15,
          padding: '4px 10px 16px',
          color: 'inherit',
          textDecoration: 'none',
        }}
      >
        <Library size={18} color="#8b5cf6" />
        FetchTrove
      </Link>
      {/* フォルダが多くても、下のユーザー名の欄を画面の外へ押し出さない。 */}
      <div style={{ flex: 1, minHeight: 0, overflowY: 'auto', scrollbarWidth: 'thin', scrollbarColor: '#3a3a42 transparent' }}>
      {items.map(({ to, label, icon: Icon, isActive }) => (
        <div key={to} style={{ marginBottom: 4 }}>
          <Link
            to={to}
            aria-current={isActive ? 'page' : undefined}
            style={{
              display: 'flex',
              alignItems: 'center',
              gap: 10,
              padding: '10px 12px',
              borderRadius: 8,
              background: isActive ? '#8b5cf6' : 'transparent',
              color: isActive ? '#fff' : '#c7c7cf',
              fontSize: 14,
              textDecoration: 'none',
            }}
          >
            <Icon size={16} />
            {label}
          </Link>
          {to === '/tasks' && activeTaskCount > 0 && (
            <RunningIndicator>実行中のタスク {activeTaskCount}件</RunningIndicator>
          )}
          {to === '/library' && sourceGroups.length > 0 && (
            <div style={{ marginTop: 2, display: 'flex', flexDirection: 'column', gap: 1 }}>
              {sourceGroups.map((group) => {
                const active = lib.sourceGroupFilter?.host === group.host
                return (
                  <Link
                    key={group.host}
                    to={sourceGroupHref(active && isLibraryOpen ? null : group.host)}
                    state={active && isLibraryOpen ? CLEAR_CONDITIONS : undefined}
                    style={subLinkStyle(active)}
                  >
                    {group.label}
                  </Link>
                )
              })}
            </div>
          )}
          {to === '/library' && (folders.length > 0 || canEditFolders) && (
            <div style={{ marginTop: 6, display: 'flex', flexDirection: 'column', gap: 1 }}>
              <div style={{ display: 'flex', alignItems: 'center', minHeight: 24, padding: '0 6px 0 34px', fontSize: 11, color: '#8b8b93' }}>
                フォルダ
                {canEditFolders && (
                  <button
                    onClick={() => setCreatingFolder(true)}
                    aria-label="フォルダを作る"
                    title="フォルダを作る"
                    style={{
                      marginLeft: 'auto',
                      display: 'flex',
                      padding: 5,
                      border: 'none',
                      borderRadius: 6,
                      background: 'transparent',
                      color: '#c7c7cf',
                      cursor: 'pointer',
                    }}
                  >
                    <Plus size={14} />
                  </button>
                )}
              </div>
              {folders.map((folder) => {
                const active = lib.folderFilter === folder
                return (
                  <Link
                    key={folder}
                    to={folderHref(active && isLibraryOpen ? null : folder)}
                    state={active && isLibraryOpen ? CLEAR_CONDITIONS : undefined}
                    title={folder}
                    style={subLinkStyle(active)}
                  >
                    {folder}
                  </Link>
                )
              })}
            </div>
          )}
        </div>
      ))}
      </div>
      {user && (
        <div
          style={{
            flexShrink: 0,
            paddingTop: 12,
            borderTop: '1px solid #2a2a31',
            fontSize: 12,
            color: '#c7c7cf',
            overflow: 'hidden',
            textOverflow: 'ellipsis',
            whiteSpace: 'nowrap',
          }}
        >
          {user.username}
          {user.isAdmin && <span style={{ color: '#8b8b93' }}> (管理者)</span>}
        </div>
      )}
      {creatingFolder && (
        <CreateFolderModal
          dir={lib.dir}
          onCreated={(name) => {
            setCreatingFolder(false)
            void loadUserFolders(lib.dir)
            void navigate(folderHref(name))
          }}
          onClose={() => setCreatingFolder(false)}
        />
      )}
      {pulseStyle}
    </nav>
  )
}

/** 「ライブラリ」の下に並べる、取得元・フォルダのリンク。 */
function subLinkStyle(active: boolean): CSSProperties {
  return {
    flexShrink: 0,
    padding: '6px 12px 6px 34px',
    borderRadius: 6,
    fontSize: 12.5,
    color: active ? '#fff' : '#9a9aa3',
    background: active ? 'rgba(139,92,246,0.35)' : 'transparent',
    textDecoration: 'none',
    overflow: 'hidden',
    textOverflow: 'ellipsis',
    whiteSpace: 'nowrap',
  }
}

/** サイドバーの項目直下に表示する「実行中」の小さな点滅ドット付き表示。 */
function RunningIndicator({ children }: { children: ReactNode }) {
  return (
    <div
      style={{
        margin: '2px 12px 0',
        fontSize: 11,
        color: '#c4b5fd',
        display: 'flex',
        alignItems: 'center',
        gap: 5,
      }}
    >
      <span
        style={{
          width: 6,
          height: 6,
          borderRadius: '50%',
          background: '#8b5cf6',
          flexShrink: 0,
          animation: 'fetchtrove-pulse 1.2s ease-in-out infinite',
        }}
      />
      <span>{children}</span>
    </div>
  )
}
