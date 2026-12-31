import { defineConfig, devices } from '@playwright/test'
import path from 'node:path'
import { BOOTSTRAP_ADMIN_PASSWORD, PORT, USER_FOLDERS_LIBRARY, dataDir, e2eDir, manifestPath, repoRoot, runDir, storageStatePath } from './paths'

export default defineConfig({
  testDir: e2eDir,
  fullyParallel: true,
  // 既定ではCPUコア数の半分しか使わない。待ち時間の多いテストなので全コア分並べる。
  workers: '100%',
  forbidOnly: !!process.env.CI,
  retries: process.env.CI ? 2 : 0,
  // 'list'は実行中の進捗をターミナルに出すためのもの。'html'はテスト後に
  // 各テストの詳細・トレース・スクリーンショットを見られるレポートを
  // playwright-report/ に生成する(`npx playwright show-report`で開く)。
  // devcontainer内にはブラウザが無いため自動オープンはさせない
  // (`open: 'never'`)。CIでは'github'も加え、失敗したテストをアノテーションとして
  // 出す(ジョブのログやレポートを開かなくても、PR画面やAPIから原因が分かるように)。
  reporter: process.env.CI
    ? [['github'], ['list'], ['html', { open: 'never' }]]
    : [['list'], ['html', { open: 'never' }]],
  use: {
    baseURL: `http://127.0.0.1:${PORT}`,
    // PWAのService Workerが読み込みの途中で有効になると、以後のAPIのリクエストは
    // `page.route`を通らず、応答を差し替えるテストがまれに失敗する。
    serviceWorkers: 'block',
    trace: 'on-first-retry',
    screenshot: 'only-on-failure',
  },
  projects: [
    // 他のテストの前に一度だけログインし、storageStateを保存する
    // (auth.spec.tsのように未ログイン状態が前提のテストはここに依存しない)。
    { name: 'setup', testMatch: /auth\.setup\.ts/, use: { ...devices['Desktop Chrome'] } },
    {
      name: 'chromium',
      testMatch: /.*\.spec\.ts/,
      testIgnore: /mobile\.spec\.ts/,
      use: { ...devices['Desktop Chrome'], storageState: storageStatePath },
      dependencies: ['setup'],
    },
    // スマホ幅(useIsMobileのブレークポイント以下)専用のレイアウトを
    // 検証するプロジェクト。他のspecは幅の広いデスクトップ前提で書かれて
    // いる(例: 検索欄が常時展開)ため一緒には流さず、mobile.spec.tsだけを
    // 対象にする。実機(iPhone 15 Pro Max)に合わせ、エンジンも本物の
    // WebKitを使う(`npx playwright install webkit`済み)。これにより
    // レイアウトだけでなく、iOS Safari固有の挙動(フォーカス時の自動拡大
    // 防止など)もある程度自動テストで拾えるようになる。
    {
      name: 'mobile',
      testMatch: /mobile\.spec\.ts/,
      use: { ...devices['iPhone 15 Pro Max'], storageState: storageStatePath },
      dependencies: ['setup'],
    },
  ],
  webServer: {
    // fetchtrove-web 単体だけをビルド・起動する(プラグインcdylibは
    // ビルドしない=検索/ダウンロードを使うテストは書けないが、現状の
    // テストが対象とするライブラリ画面はプラグイン無しでも動く。
    // 検索系のテストを追加する際は `cargo build -p scraper-generic ...`
    // 等を先に挟むこと)。
    // ビルド成果物は開発用(target/debug)を使い回す(下記 CARGO_TARGET_DIR 参照)。
    // `cargo build --workspace`(scripts/build.sh)の後なら、作り直すのは
    // ワークスペース内の一部のクレートだけで、外部の依存クレートは再利用される。
    // DB等のデータは開発サーバーと分離する(下記 FETCHTROVE_DATA_DIR 参照)。
    command: `cargo run --manifest-path "${manifestPath}" -p fetchtrove-web`,
    cwd: runDir,
    url: `http://127.0.0.1:${PORT}/`,
    // 開発用のビルドがまだ無い(Windowsでは専用のビルドがまだ無い)と、
    // 依存クレートをゼロからビルドするため長くかかる。10分で足りない場合は、
    // 先に`cargo build -p fetchtrove-web`を済ませておくこと。
    timeout: 600_000,
    reuseExistingServer: !process.env.CI,
    env: {
      PORT: String(PORT),
      // Windowsでは起動中の実行ファイルを上書きできず、手動で立ち上げている
      // 開発サーバーとビルドが衝突するため、専用のディレクトリに分ける。
      // 他のOSでは衝突しないので、依存クレートを二重にビルドしないよう分けない。
      ...(process.platform === 'win32' ? { CARGO_TARGET_DIR: path.join(repoRoot, 'target', 'e2e') } : {}),
      // フロントエンドはrust-embedがデバッグビルド時に実行時ディスク読み
      // する(main.rsのFrontendAssets参照)ため、`FETCHTROVE_WEB_DIST`は
      // 不要(常にソースツリー上の`fetchtrove-web-ui/dist`を見る)。
      // `.cargo/config.toml`の既定値(`.dev-data`)を使うと、手動で
      // 立ち上げている開発サーバーとDB/ログ/初回パスワードファイルを
      // 共有してしまう(bootstrap管理者が既に存在しBOOTSTRAP_ADMIN_PASSWORD
      // が効かなくなる、WALファイルを同時に触るなど)ため、e2e専用の
      // ディレクトリに分離する。
      FETCHTROVE_DATA_DIR: dataDir,
      FETCHTROVE_LIBRARY_ROOTS: ['output', USER_FOLDERS_LIBRARY].join(path.delimiter),
      // 初回起動時のbootstrap管理者を固定パスワードで作る(auth.setup.tsが
      // 決定論的にログインできるようにするため)。ローカルDBが既に存在する
      // 2回目以降の実行では(usersテーブルが空でないため)この値は使われず、
      // 既存の管理者パスワードがそのまま有効。
      FETCHTROVE_BOOTSTRAP_ADMIN_PASSWORD: BOOTSTRAP_ADMIN_PASSWORD,
    },
  },
})
