#!/bin/bash
# 依存クレート/npmパッケージの更新後に、docs/THIRD-PARTY-LICENSES-*.md を
# 再生成する。
#
# cargo-about(EmbarkStudios/cargo-about#314)はこのワークスペースの
# 非ASCIIメタデータ(crateのdescriptionフィールドの日本語)でpanicするため
# 使えない。代わりに `cargo license` と `license-checker` の出力を元に、
# python3スクリプトでMarkdownを組み立てる。
#
# 必要ツール: cargo-license(`cargo install cargo-license --locked`)、
# npx(license-checkerは初回実行時に自動取得される)、python3。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="${SCRIPT_DIR}/.."
WEB_UI_DIR="${REPO_ROOT}/apps/fetchtrove-web-ui"
DOCS_DIR="${REPO_ROOT}/docs"
WORK_DIR="$(mktemp -d)"
trap 'rm -rf "${WORK_DIR}"' EXIT

# SPDXの識別子ごとのライセンス全文(Rust側の複数クレートで共有される)。
# 出典: https://github.com/spdx/license-list-data
SPDX_IDS=(MIT Apache-2.0 BSD-2-Clause BSD-3-Clause ISC Zlib Unlicense 0BSD
          Unicode-3.0 MPL-2.0 BSL-1.0 LGPL-2.1-or-later CDLA-Permissive-2.0
          LLVM-exception)
mkdir -p "${WORK_DIR}/spdx-texts"
for id in "${SPDX_IDS[@]}"; do
  curl -fsSL -o "${WORK_DIR}/spdx-texts/${id}.txt" \
    "https://raw.githubusercontent.com/spdx/license-list-data/main/text/${id}.txt"
done

# --- Rust側(cargo workspace全体) ---
(cd "${REPO_ROOT}" && cargo license --json --avoid-dev-deps) \
  > "${WORK_DIR}/cargo-licenses-nodev.json"
python3 "${SCRIPT_DIR}/gen-third-party-licenses-rust.py" \
  "${WORK_DIR}" "${DOCS_DIR}/THIRD-PARTY-LICENSES-RUST.md"

# --- フロントエンド側(npm) ---
(cd "${WEB_UI_DIR}" && npx --yes license-checker --json) \
  > "${WORK_DIR}/npm-licenses-full.json"
(cd "${WEB_UI_DIR}" && npx --yes license-checker --production --json) \
  > "${WORK_DIR}/npm-licenses-prod.json"
python3 "${SCRIPT_DIR}/gen-third-party-licenses-npm.py" \
  "${WORK_DIR}" "${DOCS_DIR}/THIRD-PARTY-LICENSES-NPM.md"

echo "更新完了:"
echo "  ${DOCS_DIR}/THIRD-PARTY-LICENSES-RUST.md"
echo "  ${DOCS_DIR}/THIRD-PARTY-LICENSES-NPM.md"
