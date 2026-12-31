# FetchTrove のRustワークスペース(cargo/clippy/rustfmt)とフロントエンド
# (Node/npm)の両方をビルド・テストできる開発環境。Rust/Node.js本体および
# Claude Code CLI自体は、ここではなくdevcontainer.jsonの`features`
# (ghcr.io/devcontainers/features/rust、.../node、
# ghcr.io/anthropics/devcontainer-features/claude-code)経由で導入する。
# 自前でcurl|sh/apt-get installを書くより、非rootユーザーへの配置や
# PATH設定まで含めてメンテされた公式インストーラーに任せられるため。
#
# コードベース自体はWindows専用ではない(`#![windows_subsystem]`は
# 他OSでは無視される属性、プラグインの動的ライブラリ拡張子判定も
# `std::env::consts::DLL_EXTENSION`でOS非依存)ため、Linuxベースの
# このイメージ上でも `cargo build`/`cargo test`/`npm run build` は
# そのまま通る想定(ただし実際にLinux上でのクロスビルドを検証したのは
# このコンテナが初めて)。
FROM mcr.microsoft.com/devcontainers/base:noble

# ファイアウォール設定(init-firewall.sh)とRust/Nodeのビルドに要る
# システムパッケージ。Rust/Node本体、GitHub CLI(gh)はいずれもfeature側
# (ghcr.io/devcontainers/features/rust、.../node、.../github-cli)が
# 導入するため、ここでは両方に共通する/どのfeatureにも含まれない
# パッケージだけを入れる。
RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    pkg-config \
    libsqlite3-dev \
    iptables \
    ipset \
    iproute2 \
    dnsutils \
    dnsmasq \
    aggregate \
    jq \
    git \
    less \
    procps \
    ca-certificates \
    curl \
    && rm -rf /var/lib/apt/lists/*

# Playwright(e2eテスト、apps/fetchtrove-web-ui/e2e)のブラウザ本体は
# featureではなく`postStartCommand`の`setup-playwright.sh`で導入する
# (`npm ci`より前に動くfeatureのインストール処理では、
# `package-lock.json`に固定された`@playwright/test`のバージョンと
# ブラウザ本体のバージョンを一致させられないため)。

# bashの履歴をdevcontainer.jsonの名前付きボリューム(/commandhistory)に
# 向け、コンテナ再作成後も残るようにする。ここでディレクトリをvscode所有で
# 作っておくことで、ボリュームの初回マウント時にその所有権ごと引き継がれる。
RUN mkdir /commandhistory \
    && touch /commandhistory/.bash_history \
    && chown -R vscode:vscode /commandhistory \
    && echo "export PROMPT_COMMAND='history -a' && export HISTFILE=/commandhistory/.bash_history" >> /home/vscode/.bashrc

USER vscode

WORKDIR /workspaces
