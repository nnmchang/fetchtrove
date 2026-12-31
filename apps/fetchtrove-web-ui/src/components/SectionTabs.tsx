import { useEffect, useRef } from 'react'
import { NavLink, useLocation } from 'react-router-dom'
import { useAuthState } from '../authManager'
import { buildNavSections, findSection } from '../navSections'

/**
 * サイドバーでまとめたセクション内のページを切り替えるタブ。セクションに
 * ページが1つしか無い場合や、どのセクションにも属さないページ(ホーム・
 * ビューア等)では何も出さない。
 */
export default function SectionTabs() {
  const { user } = useAuthState()
  const { pathname } = useLocation()
  const section = findSection(buildNavSections(user?.permissions ?? []), pathname)
  const tabsRef = useRef<HTMLDivElement>(null)
  // 狭い画面では開いているタブが隠れるため、横に送って見せる。`scrollIntoView`は外側の
  // 画面まで縦に動かすことがあるので使わない。
  useEffect(() => {
    const tabs = tabsRef.current
    const active = tabs?.querySelector('[aria-current="page"]')
    if (!tabs || !active) return
    const outer = tabs.getBoundingClientRect()
    const inner = active.getBoundingClientRect()
    tabs.scrollLeft += inner.left + inner.width / 2 - (outer.left + outer.width / 2)
  }, [pathname])
  if (!section || section.pages.length < 2) return null

  return (
    <div
      ref={tabsRef}
      aria-label={`${section.label}のページ`}
      style={{
        flexShrink: 0,
        display: 'flex',
        gap: 4,
        padding: '8px 12px 0',
        borderBottom: '1px solid var(--border)',
        overflowX: 'auto',
        background: 'var(--bg)',
      }}
    >
      {section.pages.map(({ to, label }) => (
        <NavLink
          key={to}
          to={to}
          end
          style={({ isActive }) => ({
            padding: '8px 14px',
            fontSize: 13,
            whiteSpace: 'nowrap',
            textDecoration: 'none',
            color: isActive ? 'var(--text)' : 'var(--text-tertiary)',
            fontWeight: isActive ? 600 : 400,
            borderBottom: `2px solid ${isActive ? 'var(--accent)' : 'transparent'}`,
            marginBottom: -1,
          })}
        >
          {label}
        </NavLink>
      ))}
    </div>
  )
}
