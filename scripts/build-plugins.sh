#!/bin/bash
# スクレイパープラグイン(`.wasm`)をプラグインディレクトリ(既定: target/plugins)へ集める。
#
# このリポジトリにあるもの(crates/plugins/*。汎用の scraper-generic)を wasm32-unknown-unknown
# 向けにビルドする。ホストの依存グラフには含まれず、`cargo build --workspace`ではホスト向けにしか
# ビルドされないため、ここで別途ビルドする。ほかのプラグインは管理画面から導入する。
#
# fetchtrove-webの既定の探索先は`.cargo/config.toml`で target/plugins に向けてある。
#
# 使い方: scripts/build-plugins.sh [出力先ディレクトリ] [--debug]
#   --debug: Rustのプラグインをデバッグビルドにする。
set -euo pipefail

SCRIPT_DIR="$(cd "$(dirname "$0")" && pwd)"
REPO_ROOT="$(cd "${SCRIPT_DIR}/.." && pwd)"

OUT_DIR="${REPO_ROOT}/target/plugins"
PROFILE_FLAG="--release"
PROFILE_DIR="release"

while [ $# -gt 0 ]; do
  case "$1" in
    --debug) PROFILE_FLAG=""; PROFILE_DIR="debug" ;;
    -*) echo "[plugins] 不明なオプションです: $1" >&2; exit 1 ;;
    *) OUT_DIR="$1" ;;
  esac
  shift
done
mkdir -p "${OUT_DIR}"
OUT_DIR="$(cd "${OUT_DIR}" && pwd)"

TARGET="wasm32-unknown-unknown"
# 実際に使う`rustc`にターゲットがあるかを調べる。Homebrew等で入れたRustがPATHの先にあると、
# rustup側にターゲットがあっても使われないため、rustupの一覧だけでは判断できない。
has_target() {
  [ -d "$(rustc --print sysroot)/lib/rustlib/${TARGET}" ]
}
if ! has_target && command -v rustup >/dev/null 2>&1; then
  if ! rustup target list --installed | grep -qx "${TARGET}"; then
    echo "[plugins] ${TARGET} ターゲットを導入しています..."
    rustup target add "${TARGET}"
  fi
  if ! has_target; then
    echo "[plugins] PATHのRust($(command -v rustc))は${TARGET}に対応していないため、プラグインのビルドにはrustup側のRustを使います"
    # `rustup which cargo`のフォルダ(ツールチェーン本体)は使わない。macOSでは、そこの`cargo`を
    # 直接使うとrust-lldがlibLLVM.dylibを見つけられない。rustupと同じフォルダにある入口の
    # `cargo`を使う(Homebrewの`rustup`はリンクなので、実体のフォルダをたどる)。
    rustup_bin="$(command -v rustup)"
    while [ -L "${rustup_bin}" ]; do
      link="$(readlink "${rustup_bin}")"
      case "${link}" in
        /*) rustup_bin="${link}" ;;
        *) rustup_bin="$(dirname "${rustup_bin}")/${link}" ;;
      esac
    done
    PATH="$(cd "$(dirname "${rustup_bin}")" && pwd):${PATH}"
    export PATH
  fi
fi
if ! has_target; then
  echo "[plugins] 使用中のRust($(command -v rustc))に${TARGET}ターゲットがありません。rustup(https://rustup.rs)でRustを導入してください" >&2
  exit 1
fi

# 途中で失敗したときに、前回の一式を壊さない(すべて揃ってから入れ替える)。
STAGE_DIR="$(mktemp -d)"
trap 'rm -rf "${STAGE_DIR:?}"' EXIT

PACKAGES=()
FILES=()
for manifest in "${REPO_ROOT}"/crates/plugins/*/Cargo.toml; do
  package="$(basename "$(dirname "${manifest}")")"
  PACKAGES+=("-p" "${package}")
  FILES+=("${package//-/_}.wasm")
done

echo "[plugins] 本体に含まれるプラグインをビルドしています(${PROFILE_DIR})..."
(cd "${REPO_ROOT}" && cargo build ${PROFILE_FLAG} --target "${TARGET}" "${PACKAGES[@]}")
for file in "${FILES[@]}"; do
  cp "${REPO_ROOT}/target/${TARGET}/${PROFILE_DIR}/${file}" "${STAGE_DIR}/"
done

rm -f "${OUT_DIR:?}"/*.wasm
cp "${STAGE_DIR}"/*.wasm "${OUT_DIR}/"

echo "[plugins] ${OUT_DIR} に配置しました:"
ls -1 "${OUT_DIR}"/*.wasm
