import react from '@vitejs/plugin-react'
import { defineConfig, type Plugin } from 'vite'
import { VitePWA } from 'vite-plugin-pwa'

// 過去に同じオリジン(localhost:5173等)でビルド版を開いて登録された
// Service Workerは、dev中は更新されずに古いプリキャッシュのHTML/JS/CSSを
// 返し続ける(通常リロードでは古い画面、SWを経由しないハードリロードで
// だけ最新になる)。そのSWの更新確認(`/sw.js`の再取得)に対し、devでは
// キャッシュを消して自分自身を登録解除するSWを返し、開いているタブを
// 再読み込みさせて最新のdev版に切り替える。
const DEV_SELF_DESTROYING_SW = `
self.addEventListener('install', () => self.skipWaiting())
self.addEventListener('activate', (event) => {
  event.waitUntil((async () => {
    await Promise.all((await caches.keys()).map((key) => caches.delete(key)))
    await self.registration.unregister()
    const clients = await self.clients.matchAll({ type: 'window' })
    clients.forEach((client) => client.navigate(client.url))
  })())
})
`

const devSwKiller: Plugin = {
  name: 'dev-sw-killer',
  apply: 'serve',
  configureServer(server) {
    server.middlewares.use((req, res, next) => {
      if (req.url?.split('?')[0] !== '/sw.js') return next()
      res.setHeader('Content-Type', 'text/javascript')
      res.setHeader('Cache-Control', 'no-cache')
      res.end(DEV_SELF_DESTROYING_SW)
    })
  },
}

// https://vite.dev/config/
export default defineConfig({
  // 設定画面に「このビルドはいつのものか」を表示するための埋め込み値。
  // SW更新確認と組み合わせて、更新後に本当に新しいビルドになったかを
  // 目視確認できるようにする。
  define: {
    __BUILD_TIME__: JSON.stringify(new Date().toISOString()),
  },
  plugins: [
    react(),
    devSwKiller,
    VitePWA({
      // 新しいSWが出たら次回起動時ではなく即座に切り替える
      // (古いJS/CSSのプリキャッシュが残り続けないように)。
      registerType: 'autoUpdate',
      // favicon.svgから通常アイコン・マスカブルアイコン・Apple touch iconを
      // まとめて生成する(手動でPNGを何種類も用意しなくて済む)。
      pwaAssets: {
        image: 'public/favicon.svg',
      },
      manifest: {
        name: 'FetchTrove',
        short_name: 'FetchTrove',
        description: '漫画・イラストなど画像作品のスクレイピング・閲覧・管理を行うツール',
        theme_color: '#8b5cf6',
        background_color: '#f5f5f7',
        display: 'standalone',
        start_url: '/',
      },
      workbox: {
        // index.htmlはプリキャッシュしない。プリキャッシュしたindex.htmlを
        // ナビゲーションに返すと、再ビルド後の通常リロードで古いSWが古い
        // HTML(=古いハッシュのJS/CSS)を返し、SWを経由しないハード
        // リロードでしか最新にならない。JS/CSSはファイル名にハッシュが
        // 付くのでプリキャッシュしても古い物が混ざることはない。
        globPatterns: ['**/*.{js,css}'],
        // vite-plugin-pwaは既定でプリキャッシュのindex.htmlを返す
        // NavigationRouteを足すため、無効化して下のNetworkFirstに任せる。
        navigateFallback: null,
        runtimeCaching: [
          {
            // ナビゲーションは常にサーバーから最新のindex.htmlを取り、
            // つながらない時だけ最後に取得したものを返す(オフラインでも
            // /library 等の直接アクセスが白画面にならないように)。
            // SPAなのでどのURLでも中身は同じindex.htmlのため、キャッシュの
            // キーは1つにまとめる(未訪問のURLでもオフライン時に開ける)。
            // 別ページのSwagger UIを同じキーで保存しないよう除外する。
            urlPattern: ({ request, url }) =>
              request.mode === 'navigate' && !/^\/(api|api-docs|swagger-ui)(\/|$)/.test(url.pathname),
            handler: 'NetworkFirst',
            options: {
              cacheName: 'app-shell',
              cacheableResponse: { statuses: [200] },
              plugins: [{ cacheKeyWillBeUsed: async () => '/index.html' }],
            },
          },
        ],
      },
    }),
  ],
  server: {
    proxy: {
      '/api': {
        target: 'http://127.0.0.1:8787',
        changeOrigin: true,
        // タスクの進捗のWebSocket(`/api/tasks/events`)も中継する。
        ws: true,
      },
    },
    // VS CodeのDev Containers(WSL2上のDockerバインドマウント)では、
    // ホスト(Windows)側での保存がinotifyイベントとしてコンテナ内の
    // chokidarへ届かないことがあり、ファイルを編集してもHMRは元より
    // 素の再読み込みでも変更が反映されない(実機で確認済み: 保存後に
    // `/src/...`へ直接リクエストしても古い内容のままだった)。
    // ネイティブ環境(Windowsで直接`npm run dev`する場合等)ではinotifyが
    // 正常に効くため、ポーリングは無用なCPU負荷になる。`REMOTE_CONTAINERS`
    // (VS Code Dev Containersが設定する環境変数)で判定し、devcontainer内
    // でだけポーリング監視に切り替える。
    watch: process.env.REMOTE_CONTAINERS ? { usePolling: true, interval: 300 } : undefined,
  },
})
