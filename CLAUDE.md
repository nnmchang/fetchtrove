# 応答言語

このプロジェクトでのやり取りでは、常に日本語で応答すること。

# Gitブランチ命名規則

このリポジトリでブランチを作成する際は、以下の規則に従うこと。

## 基本フォーマット

```
<prefix>/<issue-number>-<description>
```

Issue番号等を使用しない場合は `<prefix>/<description>` とする。

## プレフィックス一覧

| プレフィックス | 役割・分類 | 命名例 |
|---|---|---|
| `feature/` | 新機能の開発・追加 | `feature/user-authentication`, `feature/#12-add-cart-page` |
| `fix/` | バグ修正(通常リリース向け) | `fix/header-layout-break`, `fix/#45-login-error` |
| `hotfix/` | 本番環境の緊急バグ修正 | `hotfix/security-vulnerability`, `hotfix/#99-payment-gateway` |
| `refactor/` | 挙動変更を伴わないコードのリファクタリング | `refactor/auth-service-logic`, `refactor/clean-up-imports` |
| `docs/` | ドキュメント類(README、API仕様書等)の作成・修正 | `docs/update-readme`, `docs/api-endpoints` |
| `chore/` | ビルド設定、依存パッケージ更新、環境構築等 | `chore/update-dependencies`, `chore/eslint-config` |
| `test/` | テストコードの追加・修正・更新 | `test/user-model-unit-tests`, `test/e2e-checkout-flow` |
| `release/` | リリース準備・バージョン切り出し | `release/v1.2.0`, `release/2026-09-01` |

## 命名のルール・注意事項

- **小文字の英数字とハイフンを使用する。** 単語間はハイフン(`-`、ケバブケース)で区切る。
  - NG例: `feature/UserLogin`, `fix/header_layout`, `feature/機能追加`
- **簡潔で具体的な名称にする。** 変更内容がひと目でわかるよう、2〜4単語程度の英単語で記述する。
  - NG例: `feature/add`, `fix/bug`
- **チケット/Issue番号があれば付与する(推奨)。** JIRA、GitHub Issues、Backlog等の課題番号がある場合は、プレフィックス直後に付与する。
  - 例: `feature/PROJ-101-add-user-profile`

## 運用例

- 新機能「ユーザープロフィール画面」の開発 → `feature/#102-user-profile-page`
- ログイン画面のバリデーションバグの修正 → `fix/#204-login-validation-error`
- 本番環境の決済連携エラーの緊急対応 → `hotfix/#911-payment-api-timeout`
- npmパッケージのアップデート → `chore/update-npm-packages`

# Playwrightでの画面確認

UI変更の動作確認のためPlaywrightでスクリーンショットを撮る場合は、
`page.screenshot({ path: ... })` のように必ずファイルとして保存すること。
インメモリの結果(base64等)だけで済ませず、保存先のパスをユーザーに
提示できるようにする。保存先はスクラッチパッドディレクトリ(セッション
固有の一時ディレクトリ)を使い、リポジトリ内には置かない。
