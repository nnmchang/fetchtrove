# 開発

## 構成

Cargoワークスペースと、Webサーバーに埋め込まれるReactのフロントエンドからなる。

| パス | 役割 |
|---|---|
| `apps/fetchtrove-web` | Webサーバー(axum)。API・認証・タスク管理・OPDSの配信 |
| `apps/fetchtrove-web-ui` | フロントエンド(React・TypeScript・Vite) |
| `crates/fetchtrove` | 収集・書き出し・ライブラリの索引などの中核と、CLI(`fetchtrove`) |
| `crates/scraper-plugin-protocol` | プラグインの共通部品。本体とプラグインの間のプロトコルと、プラグイン向けの解析SDK |
| `crates/plugins/scraper-generic` | ページ内の画像を集める汎用プラグイン |

プラグインはページを解析してURLを返すだけで、通信・リトライ・一覧の巡回・ダウンロードは本体が行う。詳細は`crates/scraper-plugin-protocol/src/lib.rs`の先頭のドキュメントを参照。設計の理由と分かっている制約は[設計メモ](design.md)にまとめている。

## 必要なもの

- Rust(stable)と`wasm32-unknown-unknown`ターゲット
- Node.js 22とnpm
- git(バージョンの表示に使う。無くてもビルドできる)

RustとNode.jsは[mise](https://mise.jdx.dev)でまとめて導入できる(`mise trust && mise install`)。VS Codeのdevcontainer(`.devcontainer/`)も使える。devcontainerは外向きの通信を許可リストで制限しているので、収集先のドメインは`.devcontainer/extra-domains.txt`に足す。

## 起動

```sh
./scripts/dev.sh
```

本体をビルドしてバックエンド(ポート8787)を起動し、フロントエンドの開発サーバー(ポート5173)を立ち上げる。ブラウザで`http://localhost:5173`を開く。

- DB・ログは`.dev-data/`に置く。初回のセットアップ用URLも、ここの`INITIAL_SETUP_URL.txt`に書かれる
- プラグインはビルドしない。汎用プラグインを使うには、`bash scripts/build-plugins.sh`で`target/plugins`に用意する

別々に動かす場合:

```sh
cargo run --bin fetchtrove-web                  # バックエンド
cd apps/fetchtrove-web-ui && npm run dev        # フロントエンド
cargo run --bin fetchtrove -- <URL> -o out.cbz --plugins-dir target/plugins   # CLI
```

## ビルド

```sh
./scripts/build.sh
```

フロントエンド、本体の順にビルドする。Webサーバーはコンパイル時にフロントエンドの`dist`を必要とするので、この順番は変えられない。`--release`でビルドすると`dist`が実行ファイルに埋め込まれ、1つのファイルで配布できる。

## テストとLint

```sh
# Rust
cargo fmt --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# フロントエンド
cd apps/fetchtrove-web-ui
npm run lint
npm run test:unit
npm run test:e2e   # Playwright, ビルド込み
```

一部のテストだけを動かすときは、`-p`でクレートを絞らず、`cargo test --workspace -- <テスト名の一部>`のように名前で絞る。`-p`を付けると依存クレートの機能(feature)の組み合わせが変わり、`wasmtime`などの大きな依存クレートまで別にビルドされる。

CI(`.github/workflows/ci.yml`)は、Rustとフロントエンドの検査をWindowsで、E2EをLinuxで動かす。E2Eは、PRと手動実行のときだけ動く。

## リリース

`v*`のタグをpushすると、`.github/workflows/release.yml`がWindows版とLinux版をビルドし、GitHub Releasesに載せる。

依存パッケージのライセンス一覧(`docs/THIRD-PARTY-LICENSES-*.md`)は、`scripts/update-third-party-licenses.sh`で作り直せる。
