#!/bin/bash
# 隔離環境のネットワーク送信を、開発ツールチェーン(npm/cargo/git/gh)と
# Claude Code自体が必要とする最小限のホストだけに絞る(既定拒否+許可リスト方式)。
#
# ⚠️ これは「コーディングエージェントが動くコンテナの通信」を絞るための
# ものであり、FetchTrove本体が収集対象サイトへ通信するユースケースは対象外。
# 実際のスクレイピング動作をこのコンテナ内で確認したい場合は、対象ドメインを
# .devcontainer/extra-domains.txt(git管理外。1行に1ドメイン、`#`以降は
# コメント)に書いてこのスクリプトを実行し直すか、このスクリプトの適用自体を
# スキップすること(postCreateCommandを外せば未適用のまま起動できる)。
# 書いたドメインはサブドメインも許可される。サイトごとに必要なドメインは、
# それぞれのプラグインのREADMEを参照。
#
# ⚠️ 実行には NET_ADMIN/NET_RAW capability が要る(devcontainer.jsonの
# runArgsで付与済み)。
#
# DNSはdnsmasq経由に統一している(コンテナのresolv.confを127.0.0.1へ向け、
# dnsmasqがALLOWED_DOMAINSを解決するたびにipsetへ動的にIPを追加する)。
# `dig`で起動時に一度だけ名前解決してipsetへ登録する素朴な方式だと、
# VS Code拡張機能マーケットプレイス(marketplace.visualstudio.com)のように
# ダウンロード先がpublisherごとに異なるCDNサブドメイン(*.vsassets.io)へ
# リダイレクトされるケースに対応できず、また他の許可ドメインもCDNのIP
# ローテーションで起動後に到達不能になり得る。dnsmasqの`ipset=`ディレクティブは
# 指定ドメイン自身だけでなく任意のサブドメインにもマッチし、名前解決の
# たびにipsetへ追加するため、この2つの問題を両方解決できる。
# (Docker Desktop for Mac以外の環境でコンテナのDNSが127.0.0.11のような
# Dockerのループバック内蔵リゾルバを指している場合、上流DNSへの転送に
# Docker側のnatルールが必要になることがある。本スクリプトはnatテーブルを
# 丸ごとflushするため、そうした環境では動作しない可能性がある — 実際に
# 検証済みなのはDocker Desktop for Mac(コンテナのresolv.confが実IPを指す
# 構成)のみ。)
set -euo pipefail

echo "[firewall] 既存ルールをリセットしています..."
iptables -F
iptables -X
iptables -t nat -F
iptables -t nat -X
iptables -t mangle -F
iptables -t mangle -X
ipset destroy allowed-domains 2>/dev/null || true

# resolv.confを上書きする前に、Dockerが元々設定していた上流DNSサーバーを
# 控えておく(dnsmasqの転送先として使う)。
#
# ⚠️ 本スクリプトは末尾で/etc/resolv.confを127.0.0.1(dnsmasq自身)に
# 書き換えるため、再実行時(setup-playwright.sh等から複数回呼ばれる場合)
# にresolv.confから読もうとすると127.0.0.1を自分自身の上流として設定して
# しまい、名前解決が全滅する自己参照バグになる。そのため初回実行時にだけ
# 本来の上流DNSをファイルへ保存し、以降はそのファイルを優先して使う。
UPSTREAM_DNS_FILE=/run/firewall-upstream-dns
CURRENT_NAMESERVER=$(grep -m1 '^nameserver' /etc/resolv.conf | awk '{print $2}' || true)
if [ "${CURRENT_NAMESERVER}" = "127.0.0.1" ] && [ -s "${UPSTREAM_DNS_FILE}" ]; then
  UPSTREAM_DNS=$(cat "${UPSTREAM_DNS_FILE}")
else
  UPSTREAM_DNS="${CURRENT_NAMESERVER}"
fi
if [ -z "${UPSTREAM_DNS}" ]; then
  echo "[firewall] エラー: 上流DNSサーバーを取得できませんでした。" >&2
  exit 1
fi
echo "${UPSTREAM_DNS}" > "${UPSTREAM_DNS_FILE}"
echo "[firewall] 上流DNSサーバー: ${UPSTREAM_DNS}"

echo "[firewall] 既定を拒否に設定しています..."
iptables -P INPUT DROP
iptables -P FORWARD DROP
iptables -P OUTPUT DROP

# ループバック・確立済み接続は常に許可する。DNS(53番ポート)は個別には
# 許可しない — dnsmasqがlo経由(127.0.0.1)でしか listen しないため、
# ループバック許可だけでコンテナ内プロセスからの名前解決は成立する。
iptables -A INPUT -i lo -j ACCEPT
iptables -A OUTPUT -o lo -j ACCEPT
iptables -A INPUT -m state --state ESTABLISHED,RELATED -j ACCEPT

ipset create allowed-domains hash:net

# dnsmasq自身が上流DNSサーバーへ問い合わせできるよう、そのIPを許可リストに
# 加える(ドメイン名を経由しない、IP直指定の通信のため)。
ipset add allowed-domains "${UPSTREAM_DNS}" 2>/dev/null || true

# 開発ツールチェーンが実際に必要とする通信先。
#   - registry.npmjs.org                         : npm install / npm ci
#   - crates.io / static.crates.io / index.crates.io : cargo build
#   - static.rust-lang.org                       : `rustup target add`・
#     `rustup update`等でのツールチェーン/コンポーネント取得。stableの更新後に
#     scripts/build-plugins.shがwasm32-unknown-unknownターゲットを入れ直す
#     際に必要になる。
#   - github.com / api.github.com / raw.githubusercontent.com /
#     codeload.github.com / objects.githubusercontent.com /
#     release-assets.githubusercontent.com                      : git・gh、
#     およびGitHub releasesのアセットダウンロード
#     (release-assets.githubusercontent.comは2024年以降のリリースアセット
#     配布先で、objects.githubusercontent.comとは別ドメイン)
#   - api.anthropic.com / sentry.io                              : Claude Code本体
#   - cdn.playwright.dev / storage.googleapis.com                : `playwright install`が
#     取得するブラウザ本体(Chrome for Testing)のダウンロード先。cdn.playwright.dev
#     自体は307で storage.googleapis.com (Google Cloud Storage) へリダイレクトする
#     ため両方必要(実機確認済み)。E2Eテスト(apps/fetchtrove-web-ui/e2e/)や
#     UIの実機確認にPlaywrightを使う場合に必要。
#   - archive.ubuntu.com / security.ubuntu.com / ports.ubuntu.com : Playwrightが
#     ダウンロードしたChromeの実行に必要な共有ライブラリ(libnss3・GTK関連等)を
#     `apt-get install`で導入するために必要。Ubuntuパッケージリポジトリ全体への
#     到達を許可することになる点に注意(ブラウザ専用CDNより広い変更)。
#     archive/securityはamd64、ports.ubuntu.comはarm64(Apple Silicon等)ホスト上の
#     コンテナがパッケージ取得に使うため、両アーキテクチャ分を許可する。
#   - marketplace.visualstudio.com / vsassets.io  : devcontainer.jsonの
#     customizations.vscode.extensionsで指定したVS Code拡張機能を、コンテナ
#     作成時にVS Code Dev Containersがインストールするために必要。
#     marketplace.visualstudio.comは検索・メタデータ取得用、実際の.vsix
#     ダウンロードはpublisherごとに異なるCDNサブドメイン
#     (例: ms-vscode-remote.gallerycdn.vsassets.io)にリダイレクトされる
#     ため、vsassets.io配下を丸ごと許可する必要がある(下のdnsmasq設定で
#     ワイルドカード的にサブドメインへ対応させている)。
#   - alldebrid.com / debrid.it                                    : デブリッド
#     サービスAllDebrid経由での外部リンク(Mega等)のダウンロード
#     (crates/fetchtrove/src/debrid.rs参照)。alldebrid.comはAPI
#     (api.alldebrid.com)、debrid.itは解除後に発行されるダウンロードURLの配信元。
#   - webshare.io                                                  : WebShareの
#     API(proxy.webshare.io。契約しているプロキシの一覧の取得)と、バックボーン
#     接続のプロキシ(p.webshare.io)。プロキシリストの個々のプロキシ(任意のIP)は
#     ドメインでは許可できないため、allow-proxies.shがDBの一覧から登録する。
ALLOWED_DOMAINS=(
  "registry.npmjs.org"
  "crates.io"
  "static.crates.io"
  "index.crates.io"
  "static.rust-lang.org"
  "github.com"
  "api.github.com"
  "raw.githubusercontent.com"
  "codeload.github.com"
  "objects.githubusercontent.com"
  "release-assets.githubusercontent.com"
  "api.anthropic.com"
  "sentry.io"
  "cdn.playwright.dev"
  "storage.googleapis.com"
  "archive.ubuntu.com"
  "security.ubuntu.com"
  "ports.ubuntu.com"
  "marketplace.visualstudio.com"
  "vsassets.io"
  "alldebrid.com"
  "debrid.it"
  "webshare.io"
)

# 手元だけで追加したいドメイン(収集対象サイトなど)。
EXTRA_DOMAINS_FILE="$(dirname "$0")/extra-domains.txt"
if [ -f "${EXTRA_DOMAINS_FILE}" ]; then
  while read -r domain _ || [ -n "${domain}" ]; do
    domain="${domain%$'\r'}"
    case "${domain}" in
      "" | "#"*) ;;
      *[!A-Za-z0-9.-]*) echo "[firewall] 警告: extra-domains.txtの不正な行を無視します: ${domain}" >&2 ;;
      *) ALLOWED_DOMAINS+=("${domain}") ;;
    esac
  done < "${EXTRA_DOMAINS_FILE}"
fi

echo "[firewall] dnsmasqを設定しています..."
DNSMASQ_CONF=/etc/dnsmasq.d/firewall-allowlist.conf
DNSMASQ_PIDFILE=/run/dnsmasq-firewall.pid
mkdir -p /etc/dnsmasq.d

if [ -f "${DNSMASQ_PIDFILE}" ]; then
  kill "$(cat "${DNSMASQ_PIDFILE}")" 2>/dev/null || true
  rm -f "${DNSMASQ_PIDFILE}"
fi

{
  echo "listen-address=127.0.0.1"
  echo "bind-interfaces"
  echo "port=53"
  echo "no-resolv"
  echo "server=${UPSTREAM_DNS}"
  echo "cache-size=1000"
  for domain in "${ALLOWED_DOMAINS[@]}"; do
    # 指定ドメイン自身と、その任意のサブドメインへの名前解決結果を
    # allowed-domains ipsetへ自動追加する(dnsmasqの仕様)。
    echo "ipset=/${domain}/allowed-domains"
  done
} > "${DNSMASQ_CONF}"

# GitHubは公開IP範囲を持っているため、`gh`が使えれば個別のA解決より
# 正確・網羅的に取れる(認証済みトークンが無い場合は静かにスキップする)。
if command -v gh >/dev/null 2>&1 && [ -n "${GH_TOKEN:-}${GITHUB_TOKEN:-}" ]; then
  gh api meta --jq '.web[],.api[],.git[]' 2>/dev/null | aggregate -q | while read -r cidr; do
    ipset add allowed-domains "${cidr}" 2>/dev/null || true
  done
fi

# Dockerのブリッジネットワーク(devcontainer機能自体・ホストとの通信)は許可する。
HOST_IP=$(ip route | awk '/default/ {print $3; exit}')
if [ -n "${HOST_IP}" ]; then
  HOST_NETWORK=$(echo "${HOST_IP}" | sed -E 's/\.[0-9]+$/.0\/24/')
  ipset add allowed-domains "${HOST_NETWORK}" 2>/dev/null || true
fi

iptables -A OUTPUT -m set --match-set allowed-domains dst -j ACCEPT
iptables -A INPUT -m set --match-set allowed-domains src -m state --state ESTABLISHED -j ACCEPT

echo "[firewall] dnsmasqを起動しています..."
dnsmasq --conf-file="${DNSMASQ_CONF}" --pid-file="${DNSMASQ_PIDFILE}"
sleep 1
if ! kill -0 "$(cat "${DNSMASQ_PIDFILE}")" 2>/dev/null; then
  echo "[firewall] エラー: dnsmasqの起動に失敗しました。" >&2
  exit 1
fi

# コンテナ内の全プロセスがdnsmasq経由で名前解決するようにする。
echo "nameserver 127.0.0.1" > /etc/resolv.conf

# FetchTroveに設定したプロキシ(任意のIP)への通信を許可する。失敗しても
# 開発環境の他の通信には影響しないので、ファイアウォールの適用自体は続ける。
bash "$(dirname "$0")/allow-proxies.sh" || echo "[firewall] 警告: プロキシの許可に失敗しました(allow-proxies.sh)。" >&2

echo "[firewall] 動作確認しています..."
if curl -s --max-time 5 https://example.com >/dev/null 2>&1; then
  echo "[firewall] エラー: 許可リスト外のホストに到達できてしまっています(遮断が効いていません)。" >&2
  exit 1
fi
if ! curl -s --max-time 5 https://registry.npmjs.org >/dev/null 2>&1; then
  echo "[firewall] エラー: 許可したはずのホストに到達できません。" >&2
  exit 1
fi
echo "[firewall] 設定完了: 許可リスト外への通信を遮断し、開発に必要な通信のみ許可しています。"
