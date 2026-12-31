import fs from 'node:fs'
import path from 'node:path'
import { fileURLToPath } from 'node:url'

export const e2eDir = path.dirname(fileURLToPath(import.meta.url))
export const frontendDir = path.resolve(e2eDir, '..')
export const repoRoot = path.resolve(frontendDir, '../..')

// ディレクトリを再帰コピーする。`fs.cpSync(..., { recursive: true })`は
// このワークスペースのbindマウント上では`EACCES`で失敗する(コピー先の
// ファイルが`--w-------`という異常なパーミッションで作成された直後に
// 発生する。cpSyncが内部で使う高速コピー経路がこのマウントと相性が悪い
// と見られる)。`fs.copyFileSync`も環境によっては`EPERM`になる(同じく
// 高速コピー経路を使うため)ので、読み込んで書き出す素朴な方法で手動で走査する。
function copyDirSync(src: string, dest: string) {
  fs.mkdirSync(dest, { recursive: true })
  for (const entry of fs.readdirSync(src, { withFileTypes: true })) {
    const srcPath = path.join(src, entry.name)
    const destPath = path.join(dest, entry.name)
    if (entry.isDirectory()) {
      copyDirSync(srcPath, destPath)
    } else {
      fs.writeFileSync(destPath, fs.readFileSync(srcPath))
    }
  }
}

// テスト実行用の作業ディレクトリ。fixtures/ をコピーして使うことで、
// scan_dir_indexed が書き込むキャッシュファイル(.comic-scraper-library-index.json
// 等)がgit管理下のfixturesを汚さないようにする。
//
// webServer(cwdにrunDirを指定)の起動とglobalSetupの実行順序は保証されない
// (Playwright自身が両者を並行に開始する)。それに任せてmkdir/コピーすると、
// - runDir自体が無い状態でwebServerがspawnされ`spawn /bin/sh ENOENT`になる
// - webServer(fetchtrove-web)がfixturesコピーの完了前に`output/`を
//   触り始め、コピー側が失敗する
// という2種類の競合が起きうる。そのためmkdir/コピーは両方とも、この
// モジュールが最初にロードされた時点(=playwright.config.tsの評価時、
// webServerがspawnされるより確実に前)で同期的に済ませてしまう
// (globalSetupは使わず、既存の`.tmp-run`削除だけがEPERMになりうる点も
// 踏まえ、既存ファイルは上書きのみで削除はしない)。
//
// このモジュールはワーカーも読み込む(playwright.config.tsと一部のspecから)。
// ワーカーはテストの実行中にも起動し直されるので、そこで上書きすると、サーバーが
// 書きかけのファイルを読んで失敗する。コピーするのは最初のプロセスだけにする。
// `--ui`でもコピーは起動したときの1回だけなので、fixturesを変えたら起動し直す。
export const runDir = path.join(e2eDir, '.tmp-run')
// 作品を増やす・移すテスト(user-folders.spec.ts)専用のライブラリ。索引は祖先のフォルダの分も
// 更新されるため、他のテストが件数を見る`output`の下には置かない。
export const USER_FOLDERS_LIBRARY = 'user-folders-library'
if (process.env.TEST_WORKER_INDEX === undefined) {
  copyDirSync(path.join(e2eDir, 'fixtures'), runDir)
  fs.mkdirSync(path.join(runDir, USER_FOLDERS_LIBRARY), { recursive: true })
}

// e2e専用のDB/ログ/初回パスワードファイルの保存先。指定しないと
// `.cargo/config.toml`の既定値(`.dev-data`、リポジトリルート直下)に
// フォールバックし、手動で立ち上げている開発サーバーとDBを共有してしまう
// (bootstrap管理者が既に存在するとBOOTSTRAP_ADMIN_PASSWORDが効かず
// auth.setup.tsのログインが失敗する)。
export const dataDir = path.join(runDir, 'dev-data')

export const manifestPath = path.join(repoRoot, 'Cargo.toml')
export const PORT = 8788

// bootstrap admin(初回起動時に自動作成される管理者)を決定論的にログイン
// させるための固定パスワード。webServerのenvにも同じ値を渡す
// (main.rsのFETCHTROVE_BOOTSTRAP_ADMIN_PASSWORD参照)。
export const BOOTSTRAP_ADMIN_PASSWORD = 'e2e-test-admin-password'

// auth.setup.ts がログイン後に保存し、他のテストプロジェクトがそのまま
// ログイン状態として再利用するstorageStateの保存先。
export const storageStatePath = path.join(e2eDir, '.tmp-run', 'storageState.json')
