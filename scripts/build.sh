#!/bin/bash
# フロントエンド(dist)のビルド → Rustワークスペース(Webサーバー・CLI)の
# ビルド、をまとめて行う(起動はしない)。プラグインは含まない。
# `scripts/dev.sh`からビルド部分だけを切り出したもの。
#
# 必ずこの順序で実行する必要がある:
#   - fetchtrove-webはコンパイル時にrust_embedで
#     apps/fetchtrove-web-ui/distを要求する(main.rsのFrontendAssets)。
#     distが無いとcargo build自体がコンパイルエラーになるため、
#     フロントエンドのビルドを必ず先に済ませる。
#   - スクレイパーは独立したwasmプラグインで、実行時に読み込まれる。無くても
#     起動できるため、ここではビルドしない。汎用プラグインが必要なら
#     scripts/build-plugins.shで用意する。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/.."
WEB_UI_DIR="${REPO_ROOT}/apps/fetchtrove-web-ui"

if [ ! -d "${WEB_UI_DIR}/node_modules" ]; then
  echo "[build] フロントエンドの依存パッケージを導入しています..."
  (cd "${WEB_UI_DIR}" && npm ci)
else
  echo "[build] フロントエンドの依存パッケージは導入済みです。スキップします。"
fi

echo "[build] フロントエンドをビルドしています(dist)..."
(cd "${WEB_UI_DIR}" && npm run build)

echo "[build] 本体(Webサーバー・CLI)をビルドしています..."
(cd "${REPO_ROOT}" && cargo build -p fetchtrove-web -p fetchtrove)

echo "[build] 完了しました。"
