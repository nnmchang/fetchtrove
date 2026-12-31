import { useEffect, useState } from 'react'
import { Navigate, Route, Routes, useLocation } from 'react-router-dom'
import { bootstrapAuth, useAuthState } from './authManager'
import ImpersonationBanner from './components/ImpersonationBanner'
import PageEditFailureNotice from './components/PageEditFailureNotice'
import SectionTabs from './components/SectionTabs'
import Sidebar from './components/Sidebar'
import AdminLibraryRescanPage from './pages/AdminLibraryRescanPage'
import AdminPluginsPage from './pages/AdminPluginsPage'
import AdminToolsPage from './pages/AdminToolsPage'
import AdminUsersPage from './pages/AdminUsersPage'
import ExternalLinksPage from './pages/ExternalLinksPage'
import HomePage from './pages/HomePage'
import LibraryPage from './pages/LibraryPage'
import LoginPage from './pages/LoginPage'
import LogsPage from './pages/LogsPage'
import RelatedMapPage from './pages/RelatedMapPage'
import SavedSearchesPage from './pages/SavedSearchesPage'
import SeriesPage from './pages/SeriesPage'
import SettingsPage from './pages/SettingsPage'
import SetupPage from './pages/SetupPage'
import TaskDashboardPage from './pages/TaskDashboardPage'
import TasksPage from './pages/TasksPage'
import TrashPage from './pages/TrashPage'
import ViewerPage from './pages/ViewerPage'
import { installFileDropGuard } from './fileDrop'
import { useIsMobile } from './useIsMobile'

export default function App() {
  const { status, user } = useAuthState()
  const isMobile = useIsMobile()
  const location = useLocation()
  /** ビューアの最大化中か。解除は`ViewerPage`が、画面を離れるときも含めて行う。 */
  const [viewerMaximized, setViewerMaximized] = useState(false)

  useEffect(() => {
    // `bootstrapAuth`は内部でtry/catch済み(失敗時は`status: 'anonymous'`に
    // 倒すだけ)。エフェクト自体は`async`にできないため`void`で
    // 意図的なfire-and-forgetであることを明示する。
    void bootstrapAuth()
  }, [])
  useEffect(installFileDropGuard, [])

  // 招待URL(アカウント作成用の使い捨てURL)は未ログインの状態から開かれる
  // 前提なので、ログイン状態のチェックより前段で出す(通常のRoutesの外)。
  if (location.pathname.startsWith('/setup/')) {
    return <SetupPage />
  }

  if (status === 'loading') {
    return (
      <div style={{ height: '100%', display: 'flex', alignItems: 'center', justifyContent: 'center', color: 'var(--text-tertiary)' }}>
        読み込み中...
      </div>
    )
  }

  // 未ログインならSidebar/ルーターごとログイン画面に差し替える
  // (ログイン前に単独で意味のある行き先が無いため)。
  if (status === 'anonymous') {
    return <LoginPage />
  }

  return (
    <div style={{ display: 'flex', flexDirection: 'column', height: '100%' }}>
      {user?.impersonatedBy && (
        <ImpersonationBanner impersonatedBy={user.impersonatedBy} targetUsername={user.username} />
      )}
      <PageEditFailureNotice />
      <div style={{ flex: 1, minHeight: 0, display: 'flex', flexDirection: isMobile ? 'column-reverse' : 'row' }}>
        {/* 戻したときに読み込み直さないよう、外さずに隠す。 */}
        <div style={{ display: viewerMaximized ? 'none' : 'contents' }}>
          <Sidebar isMobile={isMobile} />
        </div>
        <main style={{ flex: 1, minWidth: 0, minHeight: 0, overflow: 'hidden', display: 'flex', flexDirection: 'column' }}>
          <SectionTabs />
          <div style={{ flex: 1, minHeight: 0, overflow: 'hidden' }}>
            <Routes>
              <Route path="/" element={<Navigate to="/home" replace />} />
              <Route path="/home" element={<HomePage />} />
              <Route path="/library" element={<LibraryPage />} />
              <Route path="/library/series" element={<SeriesPage />} />
              {user?.permissions.includes('personal_library') && (
                <Route path="/library/saved-searches" element={<SavedSearchesPage />} />
              )}
              <Route
                path="/library/trash"
                element={user?.permissions.includes('tasks') ? <TrashPage /> : <Navigate to="/library" replace />}
              />
              <Route path="/related-map" element={<RelatedMapPage />} />
              <Route path="/external-links" element={<ExternalLinksPage />} />
              <Route path="/tasks" element={<TasksPage />} />
              {user?.permissions.includes('tasks') && <Route path="/tasks/dashboard" element={<TaskDashboardPage />} />}
              <Route path="/settings" element={<SettingsPage />} />
              <Route path="/viewer" element={<ViewerPage maximized={viewerMaximized} onMaximizedChange={setViewerMaximized} />} />
              {user?.permissions.includes('admin_users') && <Route path="/admin/users" element={<AdminUsersPage />} />}
              {user?.permissions.includes('admin_logs') && <Route path="/admin/logs" element={<LogsPage />} />}
              {user?.permissions.includes('admin_library') && (
                <Route path="/admin/library-rescan" element={<AdminLibraryRescanPage />} />
              )}
              {user?.permissions.includes('admin_settings') && <Route path="/admin/tools" element={<AdminToolsPage />} />}
              {user?.permissions.includes('admin_settings') && (
                <Route path="/admin/plugins" element={<AdminPluginsPage />} />
              )}
              <Route path="*" element={<Navigate to="/tasks" replace />} />
            </Routes>
          </div>
        </main>
      </div>
    </div>
  )
}
