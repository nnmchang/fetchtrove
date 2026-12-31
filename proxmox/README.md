# Proxmox VEのLXCコンテナで動かす

[`fetchtrove.sh`](fetchtrove.sh)をProxmox VEのホストで実行すると、Debian 13のLXCコンテナを作り、その中に`fetchtrove-web`をsystemdのサービスとして導入する。[community-scripts](https://community-scripts.org/)と同じように、1行のコマンドで導入し、コンテナの中の`update`で更新する(独立したスクリプトで、community-scriptsのプロジェクトとは無関係)。

コンテナの中ではビルドせず、GitHub Releasesの配布物(`fetchtrove-<バージョン>-linux-x64.tar.gz`)を、チェックサムを確かめて展開する。

## 必要なもの

- Proxmox VE(x86_64)。Debian 13のテンプレートを使える版
- Linux版の配布物を含むリリース

## 導入

Proxmox VEのホストのシェル(Web UIの「シェル」など)で、rootとして実行する。

```sh
bash -c "$(curl -fsSL https://raw.githubusercontent.com/nnmchang/fetchtrove/master/proxmox/fetchtrove.sh)"
```

設定の一覧が表示されるので、確認して`y`で進める。終わると、管理者アカウントを作るURL(24時間有効・1回限り)が表示される。期限が切れた場合は、コンテナの中で`systemctl restart fetchtrove`を実行すると、新しいURLが`/var/lib/fetchtrove/INITIAL_SETUP_URL.txt`に書かれる(`localhost`はコンテナのIPアドレスに読み替える)。

## 設定を変えて導入する

`bash -c`の前に変数を付ける。

```sh
var_ram=4096 var_output_dir=/tank/comics bash -c "$(curl ...)"
```

| 変数 | 既定値 | 内容 |
|---|---|---|
| `var_ctid` | 空いている次の番号 | コンテナID |
| `var_hostname` | `fetchtrove` | ホスト名 |
| `var_cpu` / `var_ram` / `var_swap` | `2` / `2048` / `512` | コア数 / メモリ(MiB) / スワップ(MiB) |
| `var_disk` | `20` | ディスク(GB)。収集物をコンテナの中に置くなら、その分も見込む |
| `var_container_storage` | 1つならそれ、複数なら選択 | コンテナのディスクを置くストレージ |
| `var_template_storage` | 同上 | テンプレートを置くストレージ |
| `var_brg` / `var_vlan` | `vmbr0` / なし | ブリッジ / VLANタグ |
| `var_net` / `var_gateway` | `dhcp` / なし | IPアドレス(固定なら`192.168.1.50/24`の形) / ゲートウェイ |
| `var_output_dir` | なし(コンテナのディスク内) | 収集物の保存先にする、ホストのフォルダ |
| `var_unprivileged` | `1` | `0`なら特権コンテナにする |
| `var_release` | `latest` | 導入するリリースのタグ |
| `var_repo` | `nnmchang/fetchtrove` | 配布元のリポジトリ(フォーク用) |

`var_repo`に非公開のリポジトリを指定する場合は、読み取り用(Contents: Read-only)のトークンを、導入と更新の前に環境変数`GITHUB_TOKEN`に入れておく(コンテナのディスクには保存しない)。

### 収集物をホストのフォルダに保存する

`var_output_dir`のフォルダは、コンテナの`/var/lib/fetchtrove/output`として見える。

- 無ければ、アプリが書き込める所有者で作る
- **既にあるフォルダの所有者は変えない**。書き込めない場合は導入中に警告が出るので、ホスト側で`chown -R 101000:101000 <フォルダ>`を実行する(非特権コンテナでは、アプリのUID 1000がホストの101000に当たる)
- Proxmoxのバックアップ(vzdump)には含まれない

## 更新

コンテナの中(`pct enter <コンテナID>`)で実行する。設定とデータは引き継がれる。

```sh
update            # 最新のリリースへ
update v1.2.0     # タグを指定する場合
```

更新すると、新しい版がDBの形式を変えることがある。元に戻せるよう、先にホストで`pct snapshot <コンテナID> before-update`を取っておくとよい(ホストのフォルダを共有しているコンテナではスナップショットを取れないため、`vzdump`でバックアップする)。

## コンテナの中の配置

| パス | 内容 |
|---|---|
| `/opt/fetchtrove` | 本体・CLI・プラグイン(更新のたびに丸ごと入れ替わる) |
| `/var/lib/fetchtrove` | DB・ログ・外部ツール(yt-dlp/ffmpeg) |
| `/var/lib/fetchtrove/output` | 収集物 |
| `/etc/fetchtrove/fetchtrove.env` | 設定(ポートや[環境変数](../docs/configuration.md#環境変数))。変更後は`systemctl restart fetchtrove` |

ログは`journalctl -u fetchtrove`で見られる。

ログイン機能は平文HTTP前提なので、信頼できないネットワークに直接晒さないこと([セキュリティ上の注意](../README.md#セキュリティ上の注意))。
