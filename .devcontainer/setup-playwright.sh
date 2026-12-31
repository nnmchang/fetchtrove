#!/bin/bash
# PlaywrightでUIの実機確認(スクリーンショット・クリック操作等)ができるように、
# ブラウザ本体(Chrome for Testing)と実行に必要な共有ライブラリ/フォントを
# 用意する。`postStartCommand`から`npm ci`の後に呼ばれる想定
# (`apps/fetchtrove-web-ui/node_modules/.bin/playwright`が要るため)。
#
# 通信先(cdn.playwright.dev / storage.googleapis.com / archive.ubuntu.com /
# security.ubuntu.com)は`init-firewall.sh`のALLOWED_DOMAINSに追加済み。
#
# 何度実行しても安全: 共有ライブラリは`dpkg -s`で導入済みか確認してから
# 必要な場合だけ`apt-get install`し、ブラウザ本体はPlaywright自身が既存
# リビジョンを検出してダウンロードをスキップする。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
cd "${SCRIPT_DIR}/../apps/fetchtrove-web-ui"

# Chrome for Testing(フルデスクトップ版)の実行に要る共有ライブラリ。
# 実機で `ldd chrome | grep "not found"` を空にすることを確認済みの一覧。
REQUIRED_LIBS=(
  libnss3
  libnspr4
  libatk1.0-0t64
  libatk-bridge2.0-0t64
  libcups2t64
  libdbus-1-3
  libxkbcommon0
  libatspi2.0-0t64
  libx11-6
  libxcomposite1
  libxdamage1
  libxext6
  libxfixes3
  libxrandr2
  libgbm1
  libpango-1.0-0
  libcairo2
  libasound2t64
)

if ! dpkg -s libnss3 >/dev/null 2>&1; then
  echo "[playwright-setup] Chromium実行に必要な共有ライブラリを導入しています..."
  sudo apt-get update
  sudo apt-get install -y --no-install-recommends "${REQUIRED_LIBS[@]}"
else
  echo "[playwright-setup] 共有ライブラリは導入済みです。スキップします。"
fi

# 日本語UIのスクリーンショットが文字化け(tofu)しないようにする。
if ! fc-list 2>/dev/null | grep -qi "Noto Sans CJK"; then
  echo "[playwright-setup] 日本語フォント(fonts-noto-cjk)を導入しています..."
  sudo apt-get update
  sudo apt-get install -y --no-install-recommends fonts-noto-cjk
else
  echo "[playwright-setup] 日本語フォントは導入済みです。スキップします。"
fi

echo "[playwright-setup] Playwrightのブラウザ本体(Chromium)を確認/導入しています..."
# cdn.playwright.dev / storage.googleapis.com はCDN(anycast)で接続のたびに
# 別IPが返るため、init-firewall.shが起動時に一度だけ解決して固定したIPでは
# 実際のダウンロード先が許可リスト外になり弾かれてしまう(このコンテナに
# IPv6経路が無い点も絡み、IPv6アドレスへの接続がENETUNREACHになる場合もある)。
# ダウンロードの間だけOUTPUTを一時的に緩め、成否によらず必ずinit-firewall.shで
# 元の許可リスト方式に戻す。
FIREWALL_SCRIPT="${SCRIPT_DIR}/init-firewall.sh"
trap 'sudo bash "${FIREWALL_SCRIPT}"' EXIT
sudo iptables -P OUTPUT ACCEPT
NODE_OPTIONS="${NODE_OPTIONS:-} --dns-result-order=ipv4first" npx playwright install chromium
trap - EXIT
sudo bash "${FIREWALL_SCRIPT}"

echo "[playwright-setup] 完了しました。"
