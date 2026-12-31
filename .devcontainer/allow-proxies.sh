#!/bin/bash
# FetchTrove に設定したプロキシ(設定画面の手動のプロキシ・WebShareから取得した
# プロキシ・環境変数FETCHTROVE_PROXY)への通信を、ファイアウォール
# (init-firewall.sh の allowed-domains ipset)で許可する。
#
# プロキシ経由の通信では、このコンテナが直接つなぐ相手はプロキシだけなので、
# スクレイピング対象のサイトではなくプロキシのIPを許可すればよい。WebShareの
# プロキシは任意のIPなのでドメインの許可リストでは扱えず、DBに保存された一覧から
# 1件ずつ登録する。プロキシの一覧が変わったら(設定画面で保存した・WebShareの
# 一覧が更新された)、このスクリプトを再実行すること:
#
#   sudo bash .devcontainer/allow-proxies.sh
#
# init-firewall.sh の最後からも呼ばれる(ipsetは再適用のたびに作り直されるため)。
# ホスト名で指定したプロキシは、その時点の名前解決の結果を登録する。
set -euo pipefail

if [ "$(id -u)" -ne 0 ]; then
  echo "[allow-proxies] root で実行してください(sudo bash $0)。" >&2
  exit 1
fi
if ! ipset list allowed-domains >/dev/null 2>&1; then
  echo "[allow-proxies] allowed-domains ipset がありません(init-firewall.sh が未適用)。何もしません。"
  exit 0
fi

REPO_ROOT=$(cd "$(dirname "$0")/.." && pwd)
DATA_DIR="${FETCHTROVE_DATA_DIR:-${REPO_ROOT}/.dev-data}"
DB="${DATA_DIR}/fetchtrove-web.db"
# 旧名のDBがあれば、本体(db.rsのdb_path)と同じくそれを使う。
if [ ! -e "${DB}" ] && [ -e "${DATA_DIR}/comic-scraper-web.db" ]; then
  DB="${DATA_DIR}/comic-scraper-web.db"
fi

# DBの一覧と環境変数から、プロキシのホスト名/IPだけを取り出す(認証情報は出力しない)。
HOSTS=$(DB="${DB}" python3 - <<'EOF'
import os, re, sqlite3, urllib.parse

entries = []
db = os.environ["DB"]
if os.path.exists(db):
    try:
        con = sqlite3.connect(f"file:{db}?mode=ro", uri=True)
        cols = [r[1] for r in con.execute("PRAGMA table_info(app_settings)")]
        wanted = [c for c in ("proxy_url", "webshare_proxies") if c in cols]
        if wanted:
            for row in con.execute(f"SELECT {', '.join(wanted)} FROM app_settings"):
                for value in row:
                    entries += (value or "").splitlines()
    except sqlite3.Error as e:
        print(f"# DBを読めませんでした: {e}")
entries += re.split(r"[,\n]", os.environ.get("FETCHTROVE_PROXY", ""))

hosts = set()
for entry in (e.strip() for e in entries):
    if not entry or entry.startswith("#"):
        continue
    if "://" not in entry:
        # host:port / host:port:user:pass
        entry = "http://" + ":".join(entry.split(":")[:2])
    host = urllib.parse.urlsplit(entry).hostname
    if host:
        hosts.add(host)
print("\n".join(sorted(hosts)))
EOF
)

added=0
for host in ${HOSTS}; do
  case "${host}" in \#*) continue ;; esac
  if [[ "${host}" =~ ^[0-9.]+$ || "${host}" == *:* ]]; then
    ips="${host}"
  else
    ips=$(dig +short A "${host}" | grep -E '^[0-9.]+$' || true)
  fi
  for ip in ${ips}; do
    ipset add allowed-domains "${ip}" -exist
    added=$((added + 1))
  done
done
echo "[allow-proxies] プロキシ ${added} 件の宛先を許可しました。"
