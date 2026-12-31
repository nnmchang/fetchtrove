#!/bin/bash
# ビルド済みのLinux版(target/release と target/plugins)を、配布用の
# dist-package/fetchtrove-<バージョン>-linux-x64.tar.gz にまとめる。
# 先に cargo build --release と scripts/build-plugins.sh を済ませておくこと。
#
# 使い方: scripts/package-linux.sh <バージョン>
set -euo pipefail

VERSION="${1:?使い方: scripts/package-linux.sh <バージョン>}"
cd "$(dirname "$0")/.."

NAME="fetchtrove-${VERSION}-linux-x64"
PKG_DIR="dist-package/${NAME}"

rm -rf "${PKG_DIR}"
mkdir -p "${PKG_DIR}/plugins" "${PKG_DIR}/docs"
install -m 0755 target/release/fetchtrove-web target/release/fetchtrove "${PKG_DIR}/"
install -m 0644 target/plugins/*.wasm "${PKG_DIR}/plugins/"
# コンテナの中での更新(update)に使う。
install -m 0644 proxmox/fetchtrove.sh LICENSE LICENSE-MIT LICENSE-APACHE "${PKG_DIR}/"
# LICENSEがdocs/のライセンス一覧を参照しているので、同じ配置で入れる。
install -m 0644 docs/THIRD-PARTY-LICENSES-*.md "${PKG_DIR}/docs/"

tar -czf "${PKG_DIR}.tar.gz" -C dist-package "${NAME}"
echo "[package] ${PKG_DIR}.tar.gz"
