import { Library, ListChecks, Settings, Shield } from 'lucide-react'

export type NavPage = { to: string; label: string }
export type NavSection = {
  label: string
  icon: typeof ListChecks
  pages: NavPage[]
}

/**
 * サイドバー(スマホでは下部タブバー)に並べる項目。ページを1つずつ並べると
 * 項目が増えすぎるため、関連するページを「セクション」にまとめ、サイドバー
 * にはセクションだけを出す。セクション内のページ切り替えは本文上部の
 * タブ(SectionTabs)で行う。権限の無いページは除き、空になったセクションは
 * 出さない。
 */
export function buildNavSections(permissions: string[]): NavSection[] {
  const can = (p: string) => permissions.includes(p)
  const sections: NavSection[] = [
    {
      label: 'タスク',
      icon: ListChecks,
      pages: can('tasks')
        ? [
            { to: '/tasks', label: 'タスク' },
            { to: '/tasks/dashboard', label: '稼働状況' },
          ]
        : [],
    },
    {
      label: 'ライブラリ',
      icon: Library,
      pages: [
        { to: '/library', label: '作品一覧' },
        { to: '/library/series', label: 'シリーズ' },
        ...(can('personal_library') ? [{ to: '/library/saved-searches', label: '保存した検索' }] : []),
        { to: '/related-map', label: '関連マップ' },
        { to: '/external-links', label: '外部リンク' },
        ...(can('tasks') ? [{ to: '/library/trash', label: 'ゴミ箱' }] : []),
      ],
    },
    {
      label: '設定',
      icon: Settings,
      pages: [{ to: '/settings', label: '設定' }],
    },
    {
      label: '管理',
      icon: Shield,
      pages: [
        ...(can('admin_users') ? [{ to: '/admin/users', label: 'ユーザー管理' }] : []),
        ...(can('admin_logs') ? [{ to: '/admin/logs', label: 'ログ' }] : []),
        ...(can('admin_library') ? [{ to: '/admin/library-rescan', label: '一覧の更新' }] : []),
        ...(can('admin_settings')
          ? [
              { to: '/admin/tools', label: '外部ツール' },
              { to: '/admin/plugins', label: 'プラグイン' },
            ]
          : []),
      ],
    },
  ]
  return sections.filter((s) => s.pages.length > 0)
}

/** 現在のパスが属するセクション(どこにも属さなければnull)。 */
export function findSection(sections: NavSection[], pathname: string): NavSection | null {
  return sections.find((s) => s.pages.some((p) => p.to === pathname)) ?? null
}
