# 本番配布用(Docker/Docker Compose)のマルチステージビルド。
#
# fetchtrove-web はコンパイル時にrust_embedで
# apps/fetchtrove-web-ui/dist を要求する(main.rsのFrontendAssets参照)。
# distが無いとcargo build自体がコンパイルエラーになるため、
# 必ずフロントエンド→Rustの順にビルドする(scripts/build.shと同じ理由)。
#
# スクレイパーは独立したwasmプラグインで、fetchtrove-webの依存グラフには含まれず
# 実行時に読み込まれる。scripts/build-plugins.shで汎用プラグイン(crates/plugins/*)だけを
# ビルドし、最終イメージへコピーする。ほかのプラグインは管理画面から導入する。

# ---- フロントエンド(React + Vite)のビルド ----
FROM node:22-bookworm-slim AS frontend-builder
WORKDIR /app/apps/fetchtrove-web-ui
COPY apps/fetchtrove-web-ui/package.json apps/fetchtrove-web-ui/package-lock.json ./
RUN npm ci
COPY apps/fetchtrove-web-ui/ ./
RUN npm run build

# ---- Rustワークスペース(Webサーバー・CLI)と汎用プラグイン(wasm)のビルド ----
# `rust:1-bookworm`のような浮動タグだと、Docker側にキャッシュされた古いイメージ
# (古いrustc)がそのまま使われ、依存クレートのMSRV(sqlx/sea-orm等は1.94以上)を
# 満たせずビルドが失敗することがあるため、開発環境と同じバージョンに固定する。
FROM rust:1.99-bookworm AS rust-builder
RUN apt-get update && apt-get install -y --no-install-recommends \
    pkg-config \
    libsqlite3-dev \
    git \
    && rm -rf /var/lib/apt/lists/*
WORKDIR /app
COPY . .
COPY --from=frontend-builder /app/apps/fetchtrove-web-ui/dist ./apps/fetchtrove-web-ui/dist
RUN rustup target add wasm32-unknown-unknown \
    && cargo build --workspace --release \
    && bash scripts/build-plugins.sh /app/plugins

# ---- 実行イメージ ----
FROM debian:bookworm-slim
RUN apt-get update && apt-get install -y --no-install-recommends \
    libsqlite3-0 \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /app
COPY --from=rust-builder /app/target/release/fetchtrove-web ./fetchtrove-web
RUN mkdir -p ./plugins
COPY --from=rust-builder /app/plugins/*.wasm ./plugins/

# DB/ログ/初回セットアップURL/収集物は/data配下にまとめ、
# docker-compose側でボリューム永続化する(docs/configuration.md参照)。
ENV FETCHTROVE_DATA_DIR=/data
ENV FETCHTROVE_PLUGINS_DIR=/app/plugins
ENV FETCHTROVE_LIBRARY_ROOTS=/data/output
ENV PORT=8787

EXPOSE 8787
VOLUME ["/data"]

ENTRYPOINT ["./fetchtrove-web"]
