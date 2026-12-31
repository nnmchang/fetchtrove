import { StrictMode } from 'react'
import { createRoot } from 'react-dom/client'
import { BrowserRouter } from 'react-router-dom'
import './index.css'
import App from './App.tsx'
import { initTheme } from './themeManager'

// レンダリング前に反映することで、保存済みが暗いテーマのときに一瞬だけ
// 明るいテーマがちらつく(FOUC)のを防ぐ。
initTheme()

// Service Workerの`registerType: 'autoUpdate'`は新しいSWを裏で
// skipWaiting/clientsClaimさせるだけで、既に開いているタブの表示内容までは
// 更新しない。そのため「ビルドし直したのに古い見た目のまま」になり得る
// (静的配信のno-cache方針と食い違う)。controllerchangeで一度だけ
// 自動リロードし、新しいSWが取得した最新のHTML/JS/CSSを確実に反映させる。
//
// ただし「このタブが初めてSWの管理下に入った瞬間」(=このページ自体は
// 既にネットワークから読み込んだ最新の内容であり、古いキャッシュの問題は
// 起きていない)まで無条件にリロードすると、初回アクセス時にフォーム入力中
// でも予期せず画面が巻き戻ってしまう(実際にe2eテストのログインフォーム
// 入力中に発生し、送信前にリロードされて失敗する不具合として顕在化した)。
// 「開いた時点で既に別バージョンのSWに制御されていた」場合のみを対象にし、
// 初回の登録では何もしない。
if ('serviceWorker' in navigator) {
  const hadControllerOnLoad = !!navigator.serviceWorker.controller
  let reloading = false
  navigator.serviceWorker.addEventListener('controllerchange', () => {
    if (!hadControllerOnLoad || reloading) return
    reloading = true
    window.location.reload()
  })
}

createRoot(document.getElementById('root')!).render(
  <StrictMode>
    <BrowserRouter>
      <App />
    </BrowserRouter>
  </StrictMode>,
)
