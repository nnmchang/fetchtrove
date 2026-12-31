#!/bin/bash
# ビルド(scripts/build.sh) → バックエンド(fetchtrove-web、ポート8787)を
# バックグラウンドで起動 → フロントエンドのVite開発サーバー(ポート5173、
# HMR付き)を起動、を1コマンドにまとめたもの。ブラウザは
# http://localhost:5173 を開く(8787には`/api`をViteがプロキシする。
# vite.config.tsのserver.proxy参照)。
#
# フロントエンドの自動再ビルドは`vite build --watch`ではなく、あえて
# `npm run dev`(Vite開発サーバー)を使う。このdevcontainer(9p/drvfs
# バインドマウント)では、ホスト(Windows)側での保存がinotifyイベントとして
# コンテナ内のchokidar/Rollupのwatcherへ届かないことがあり、
# `vite build --watch`は実機検証の結果ファイル変更を検知できなかった。
# `npm run dev`側は同じ問題に対してvite.config.tsのserver.watchで
# 既にポーリング監視(REMOTE_CONTAINERS環境変数で判定)に切り替える対応が
# 入っており、実際にHMRが機能することを確認済み。
#
# プラグインはビルドも取得もしない(target/pluginsやWeb UIから導入済みのものがあれば使う)。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/.."
WEB_UI_DIR="${REPO_ROOT}/apps/fetchtrove-web-ui"

# バックエンドはバックグラウンドで動くため、ポートが使用中で終了しても気付きにくい
# (Docker版が動いていると、画面だけがそちらへつながってしまう)。ビルドの前に確かめる。
BACKEND_PORT="${PORT:-8787}"
if (exec 3<>"/dev/tcp/127.0.0.1/${BACKEND_PORT}") 2>/dev/null; then
  echo "[dev] ポート${BACKEND_PORT}は使用中です。Docker版が動いている場合は、docker compose stop で止めてから実行してください" >&2
  exit 1
fi

bash "${SCRIPT_DIR}/build.sh"

echo "[dev] バックエンド(Webサーバー、ポート8787)をバックグラウンドで起動します..."
(cd "${REPO_ROOT}" && cargo run --bin fetchtrove-web) &
BACKEND_PID=$!
trap 'kill "${BACKEND_PID}" 2>/dev/null || true' EXIT

echo "[dev] フロントエンド開発サーバー(Vite、ポート5173、Ctrl+Cで終了)を起動します..."
echo "[dev] ブラウザは http://localhost:5173 を開いてください。"
(cd "${WEB_UI_DIR}" && npm run dev)
