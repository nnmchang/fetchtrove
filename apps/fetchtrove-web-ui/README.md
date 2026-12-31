# FetchTroveのフロントエンド

React・TypeScript・Viteで作ったWeb UI。ビルドした`dist`は、Webサーバー(`apps/fetchtrove-web`)に埋め込まれる。

| コマンド | 用途 |
|---|---|
| `npm run dev` | 開発サーバー(ポート5173)。`/api`は8787のバックエンドへ中継する |
| `npm run build` | 型チェックとビルド |
| `npm run lint` | oxlint |
| `npm run test:unit` | 単体テスト(Vitest) |
| `npm run test:e2e` | E2Eテスト(Playwright) |

全体の手順は[docs/development.md](../../docs/development.md)を参照。
