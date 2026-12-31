# FetchTrove

漫画・イラスト・動画を集めて、自分のサーバーに保存し、ブラウザで読むためのツール。手元のファイルの整理にも、Webサイトからの収集にも使える。

![作品一覧の画面](docs/images/library.png)

## できること

- **読む**: ページ送り・見開き・ギャラリー表示のビューアと、動画の再生。スマートフォンにも対応
- **整理する**: 全文検索、タグ、評価、読書の進捗、シリーズ、フォルダ、ゴミ箱
- **追加する**: 画像・動画・cbzをドロップするだけで、作品として保存
- **集める**: URLを登録しておき、新しい作品だけを取得。対応サイトはプラグインで増やせる
- **ほかのアプリで読む**: OPDSに対応したリーダーアプリから開ける
- **みんなで使う**: ユーザーごとのアカウントと権限。AuthentikでのSSOにも対応

漫画は`cbz`、イラスト・動画はふつうのフォルダで保存するので、ほかのアプリでもそのまま開ける。

## 使い始める

### Docker

```sh
git clone https://github.com/nnmchang/fetchtrove.git
cd fetchtrove
docker compose up -d --build
```

初回はビルドに時間がかかる。起動したら、管理者アカウントを作るためのURLを確かめて、ブラウザで開く。

```sh
docker compose exec web cat /data/INITIAL_SETUP_URL.txt
```

作品は`./output`、DBとログは`./.dev-data`に保存する。場所とポートは[設定](docs/configuration.md#docker-composeの設定)で変えられる。

### Proxmox VE

LXCコンテナの作成から起動までを行うスクリプトがある。[proxmox/README.md](proxmox/README.md)を参照。

### Windows・Linux

ビルド済みの実行ファイルは[Releases](https://github.com/nnmchang/fetchtrove/releases)で配布する。展開して`fetchtrove-web`を起動し、同じフォルダにできる`INITIAL_SETUP_URL.txt`のURLを開く。

ソースからビルドする場合は[開発](docs/development.md)を参照。

## プラグイン

サイトからの収集は、WebAssemblyのプラグインが受け持つ。本体に入っているのは、プラグインの共通部品と、ページ内の画像を集める汎用プラグインだけ。ほかのプラグインは、管理画面「プラグイン」で、GitHubリポジトリか`.wasm`ファイルから導入する。

プラグインが無くても、閲覧・管理と手元のファイルの追加はできる。詳しくは[使い方](docs/usage.md#プラグインを導入する)を参照。

## セキュリティ上の注意

通信は暗号化されない(HTTP)。パスワードもそのまま流れるので、**インターネットに直接公開しない**。家庭内のLANやVPNの中で使うか、HTTPSのリバースプロキシを前に置く。

DBには、プロキシのパスワードやアクセストークンが平文で入る。データフォルダとそのバックアップは、ほかの人が読めない場所に置く([データディレクトリの権限](docs/configuration.md#データディレクトリの権限))。

## 利用にあたって

収集するときは、各サイトの利用規約と著作権を守り、相手のサーバーに負担をかけない間隔に設定する。

## ドキュメント

- [使い方](docs/usage.md)
- [設定](docs/configuration.md)(環境変数・プロキシ・保存先)
- [API](docs/api.md)
- [開発](docs/development.md)
- [設計メモ](docs/design.md)

不具合の報告や要望は[Issues](https://github.com/nnmchang/fetchtrove/issues)へ。

## ライセンス

[MIT](LICENSE-MIT)と[Apache License 2.0](LICENSE-APACHE)のデュアルライセンス。どちらかを選んで利用できる。依存パッケージのライセンスは、[Rust](docs/THIRD-PARTY-LICENSES-RUST.md)と[npm](docs/THIRD-PARTY-LICENSES-NPM.md)の一覧を参照。
