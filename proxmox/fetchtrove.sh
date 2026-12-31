#!/usr/bin/env bash
# fetchtrove-web を Proxmox VE の LXC コンテナとして導入・更新するスクリプト。
# 使い方と設定できる変数は proxmox/README.md を参照。
#
# 1つのファイルを、引数で3つの場面に使い分ける:
#   (なし)     Proxmoxホストで実行する。コンテナを作り、中で install を実行する
#   install    コンテナの中で実行する(ホスト側の処理が呼ぶ)
#   update     コンテナの中で実行する(/usr/bin/update が呼ぶ)
#   configure  コンテナの中で実行する。サービス定義などを書く。install/update が、
#              「導入した版に同梱されたこのファイル」を呼ぶので、更新時にも新しい版の
#              サービス定義が使われる
#
# 実行中にこのファイル自身が置き換わるため(update)、処理はすべて関数の中に書き、
# 末尾の main の呼び出しまで読み終えてから動き始めるようにしている。
set -Eeuo pipefail

APP=fetchtrove
APP_DIR=/opt/fetchtrove
DATA_DIR=/var/lib/fetchtrove
OUTPUT_DIR="$DATA_DIR/output"
ENV_DIR=/etc/fetchtrove
ENV_FILE="$ENV_DIR/fetchtrove.env"
SERVICE=fetchtrove
APP_USER=fetchtrove
# ホストのフォルダを共有するとき、ホスト側での所有者を決められるよう固定する
# (非特権コンテナでは、ホストから見ると 100000 を足した 101000 になる)。
APP_UID=1000
PORT_DEFAULT=8787
ASSET_SUFFIX=-linux-x64.tar.gz

msg_info() { printf ' \033[33m➤\033[0m %s\n' "$*"; }
msg_ok() { printf ' \033[32m✔\033[0m %s\n' "$*"; }
msg_warn() { printf ' \033[33m!\033[0m %s\n' "$*" >&2; }
die() {
  printf ' \033[31m✘\033[0m %s\n' "$*" >&2
  exit 1
}

# ---- GitHub Releases(ホスト・コンテナ共通) ----

# トークンはプロセス一覧(ps)に出ないよう、引数ではなくファイル記述子で渡す。
# curl は別ホストへのリダイレクトには Authorization を送らない。
gh_curl() {
  if [[ -n "${GITHUB_TOKEN:-}" ]]; then
    curl -fsSL --retry 3 --connect-timeout 15 \
      -H @<(printf 'Authorization: Bearer %s\n' "$GITHUB_TOKEN") "$@"
  else
    curl -fsSL --retry 3 --connect-timeout 15 "$@"
  fi
}

# release_json <owner/repo> <タグ|latest>
release_json() {
  local path=latest
  [[ "$2" == latest ]] || path="tags/$2"
  gh_curl -H 'Accept: application/vnd.github+json' \
    "https://api.github.com/repos/$1/releases/$path" ||
    die "リリース($1 の $2)を取得できません。リポジトリが非公開の場合は、読み取り権限のあるトークンを環境変数 GITHUB_TOKEN に設定してください。"
}

check_inputs() {
  [[ "$1" =~ ^[A-Za-z0-9._-]+/[A-Za-z0-9._-]+$ ]] || die "リポジトリの指定が不正です: $1"
  [[ "$2" =~ ^[A-Za-z0-9._-]+$ ]] || die "リリースの指定が不正です: $2"
}

# ==== Proxmoxホスト側 ====

# コンテナへ渡すための、このスクリプト自身の内容。
# `bash -c "$(curl ...)"` ではファイルが無いので、bashが保持している文字列を使う。
self_source() {
  if [[ -n "${BASH_EXECUTION_STRING:-}" ]]; then
    printf '%s\n' "$BASH_EXECUTION_STRING"
  elif [[ -f "$0" ]]; then
    cat "$0"
  else
    # shellcheck disable=SC2016 # 案内文としてそのまま表示する
    die 'この方法では実行できません。bash -c "$(curl ...)" の形か、ファイルに保存して実行してください。'
  fi
}

# pick_storage <content種別> <指定値> <説明>
pick_storage() {
  local content=$1 wanted=$2 label=$3 names=() name
  mapfile -t names < <(pvesm status -content "$content" | awk 'NR > 1 && $3 == "active" { print $1 }')
  ((${#names[@]} > 0)) || die "${label}に使えるストレージがありません(content: $content)。"

  if [[ -n "$wanted" ]]; then
    for name in "${names[@]}"; do
      if [[ "$name" == "$wanted" ]]; then
        printf '%s' "$name"
        return
      fi
    done
    die "ストレージ「$wanted」は${label}に使えません。候補: ${names[*]}"
  fi
  if ((${#names[@]} == 1)) || [[ ! -t 0 ]]; then
    printf '%s' "${names[0]}"
    return
  fi
  printf '%sのストレージを選んでください:\n' "$label" >&2
  local PS3='番号: '
  select name in "${names[@]}"; do
    [[ -n "$name" ]] && break
  done
  [[ -n "${name:-}" ]] || die '中止しました。'
  printf '%s' "$name"
}

host_create() {
  command -v pct >/dev/null && command -v pvesm >/dev/null ||
    die 'Proxmox VEのホストのシェルで実行してください。'
  ((EUID == 0)) || die 'rootで実行してください。'
  [[ "$(dpkg --print-architecture)" == amd64 ]] || die '配布しているのはx86_64(amd64)版だけです。'

  local repo=${var_repo:-nnmchang/fetchtrove} release=${var_release:-latest}
  local hostname=${var_hostname:-fetchtrove}
  local cpu=${var_cpu:-2} ram=${var_ram:-2048} swap=${var_swap:-512} disk=${var_disk:-20}
  local bridge=${var_brg:-vmbr0} net=${var_net:-dhcp} gateway=${var_gateway:-} vlan=${var_vlan:-}
  local unprivileged=${var_unprivileged:-1} shared=${var_output_dir:-}
  check_inputs "$repo" "$release"
  [[ -z "$shared" || ("$shared" == /* && "$shared" != *,*) ]] ||
    die "var_output_dir は絶対パスで指定してください(カンマは使えません): $shared"

  local self
  self=$(self_source)

  # コンテナを作ったあとで失敗しないよう、配布物があることを先に確かめる
  # (Proxmoxのホストにはjqが無いので、名前の有無だけを見る)。
  msg_info 'リリースを確認しています'
  local json
  json=$(release_json "$repo" "$release")
  grep -qE "\"name\": *\"[^\"]*${ASSET_SUFFIX//./\\.}\"" <<<"$json" ||
    die "リリース($release)にLinux版(*$ASSET_SUFFIX)がありません。"
  msg_ok 'リリースを確認しました'

  local ctid=${var_ctid:-}
  [[ -n "$ctid" ]] || ctid=$(pvesh get /cluster/nextid)
  [[ "$ctid" =~ ^[0-9]+$ ]] || die "コンテナIDが不正です: $ctid"
  local storage template_storage
  storage=$(pick_storage rootdir "${var_container_storage:-}" 'コンテナのディスク')
  template_storage=$(pick_storage vztmpl "${var_template_storage:-}" 'テンプレート')

  cat <<EOF

  $APP を次の設定で作成します(変数 var_* で変更できます)
    コンテナID     $ctid ($hostname)
    CPU / メモリ   $cpu コア / $ram MiB
    ディスク       $disk GB ($storage)
    ネットワーク   $bridge${vlan:+ (VLAN $vlan)} / $net${gateway:+ (gw $gateway)}
    収集物の保存先 ${shared:-コンテナのディスク内}${shared:+ (ホストのフォルダ)}

EOF
  if [[ -t 0 ]]; then
    local answer
    read -r -p '続けますか? [y/N] ' answer
    [[ "$answer" =~ ^[yY]([eE][sS])?$ ]] || die '中止しました。何も変更していません。'
  fi

  msg_info 'Debian 13のテンプレートを用意しています'
  pveam update >/dev/null || msg_warn 'テンプレート一覧を更新できませんでした。手元の一覧を使います。'
  local template
  template=$(pveam available -section system | awk '$2 ~ /^debian-13-standard_.*_amd64\./ { print $2 }' | sort -V | tail -n 1)
  [[ -n "$template" ]] || die 'Debian 13のテンプレートが見つかりません(Proxmox VEを更新してください)。'
  local downloaded
  downloaded=$(pveam list "$template_storage" | awk '{ print $1 }')
  if ! grep -qxF "$template_storage:vztmpl/$template" <<<"$downloaded"; then
    pveam download "$template_storage" "$template" >/dev/null || die 'テンプレートをダウンロードできませんでした。'
  fi
  msg_ok "テンプレート: $template"

  if [[ -n "$shared" && ! -d "$shared" ]]; then
    mkdir -p "$shared"
    # 既存のフォルダの所有者は変えない。新しく作ったときだけアプリのユーザーに合わせる。
    if [[ "$unprivileged" == 1 ]]; then
      chown "$((100000 + APP_UID)):$((100000 + APP_UID))" "$shared"
    else
      chown "$APP_UID:$APP_UID" "$shared"
    fi
    msg_ok "ホストにフォルダを作りました: $shared"
  fi

  msg_info "コンテナ $ctid を作成しています"
  local net0="name=eth0,bridge=$bridge,ip=$net"
  [[ -z "$gateway" ]] || net0+=",gw=$gateway"
  [[ -z "$vlan" ]] || net0+=",tag=$vlan"
  local options=(
    --hostname "$hostname" --ostype debian --unprivileged "$unprivileged"
    --cores "$cpu" --memory "$ram" --swap "$swap" --rootfs "$storage:$disk"
    --net0 "$net0" --onboot 1 --timezone host
    # Debian 13のsystemdは、入れ子が許可されていないと一部のサービスが起動しない。
    --features nesting=1
    --tags "$APP"
  )
  [[ -z "$shared" ]] || options+=(--mp0 "$shared,mp=$OUTPUT_DIR")
  pct create "$ctid" "$template_storage:vztmpl/$template" "${options[@]}" >/dev/null ||
    die 'コンテナを作成できませんでした(上のメッセージを確認してください)。'
  msg_ok "コンテナ $ctid を作成しました"

  # ここから先で失敗しても、調べられるようコンテナは消さずに残す。
  trap 'msg_warn "導入に失敗しました。コンテナ '"$ctid"' は残しています。調べる: pct enter '"$ctid"' / 消す: pct stop '"$ctid"'; pct destroy '"$ctid"'"' EXIT

  pct start "$ctid"
  msg_info 'ネットワークの準備を待っています'
  local i ready=
  for ((i = 0; i < 30; i++)); do
    if pct exec "$ctid" -- getent hosts deb.debian.org >/dev/null 2>&1; then
      ready=1
      break
    fi
    sleep 2
  done
  [[ -n "$ready" ]] || die 'コンテナから名前解決できません。ブリッジ・IPアドレス・DNSの設定を確認してください。'
  msg_ok 'ネットワークにつながりました'

  local tmp
  tmp=$(mktemp)
  printf '%s\n' "$self" >"$tmp"
  pct push "$ctid" "$tmp" /root/fetchtrove-install.sh
  rm -f "$tmp"
  # トークンは標準入力で渡し、コンテナのディスクにもプロセス一覧にも残さない。
  printf '%s' "${GITHUB_TOKEN:-}" |
    pct exec "$ctid" -- bash /root/fetchtrove-install.sh install "$repo" "$release"
  pct exec "$ctid" -- rm -f /root/fetchtrove-install.sh

  trap - EXIT
  msg_ok "完了しました。コンテナに入る: pct enter $ctid / 更新する: コンテナの中で update"
}

# ==== コンテナ側 ====

require_container_root() {
  ((EUID == 0)) || die 'rootで実行してください。'
  [[ -d /run/systemd/system ]] || die 'systemdが動いているコンテナの中で実行してください。'
}

# deploy <owner/repo> <タグ|latest>: 配布物を取得・検証して $APP_DIR を入れ替える。
# 入れ替えたかどうかは DEPLOYED に入れる(戻り値で返すと、呼び出し側で `||` や `if` を
# 使うことになり、関数の中の失敗が set -e で止まらなくなるため)。
DEPLOYED=
deploy() {
  local repo=$1 json tag asset name url digest work
  json=$(release_json "$repo" "$2")
  tag=$(jq -r '.tag_name' <<<"$json")
  if [[ -f "$APP_DIR/VERSION" && "$(<"$APP_DIR/VERSION")" == "$tag" ]]; then
    msg_ok "すでに $tag です"
    return
  fi

  asset=$(jq -c --arg suffix "$ASSET_SUFFIX" 'first(.assets[] | select(.name | endswith($suffix))) // empty' <<<"$json")
  [[ -n "$asset" ]] || die "リリース($tag)にLinux版(*$ASSET_SUFFIX)がありません。"
  name=$(jq -r '.name' <<<"$asset")
  url=$(jq -r '.url' <<<"$asset")
  digest=$(jq -r '.digest // empty' <<<"$asset")

  # 入れ替えをmvだけで済ませるため、同じファイルシステムの隣に展開する。
  work="$APP_DIR.new"
  rm -rf "$work"
  mkdir -p "$work"
  msg_info "$name をダウンロードしています"
  # 非公開リポジトリでも取得できるよう、ブラウザ用のURLではなくAPIのURLを使う。
  gh_curl -H 'Accept: application/octet-stream' -o "$work/package.tar.gz" "$url" ||
    die 'ダウンロードに失敗しました。'
  [[ "$digest" == sha256:* ]] || die '配布物のチェックサムを取得できませんでした。'
  sha256sum --quiet -c - <<<"${digest#sha256:}  $work/package.tar.gz" ||
    die '配布物のチェックサムが一致しません。'
  tar -xzf "$work/package.tar.gz" -C "$work" --strip-components=1 --no-same-owner
  rm -f "$work/package.tar.gz"
  [[ -x "$work/fetchtrove-web" && -f "$work/fetchtrove.sh" ]] || die '配布物の中身が想定と違います。'
  printf '%s\n' "$tag" >"$work/VERSION"
  printf '%s\n' "$repo" >"$work/REPO"

  systemctl stop "$SERVICE" 2>/dev/null || true
  rm -rf "$APP_DIR"
  mv "$work" "$APP_DIR"
  DEPLOYED=1
  msg_ok "$tag を配置しました"
}

# 導入・更新のたびに実行しても同じ結果になるように書く。
container_configure() {
  require_container_root
  id "$APP_USER" >/dev/null 2>&1 ||
    useradd --uid "$APP_UID" --user-group --home-dir "$DATA_DIR" --no-create-home --shell /usr/sbin/nologin "$APP_USER"
  # セッションやプロキシのパスワードを含むDBを置くため、データの置き場は所有者だけに見せる。
  install -d -m 0700 -o "$APP_USER" -g "$APP_USER" "$DATA_DIR"
  # 保存先はホストの共有フォルダのことがあるので、既にあれば所有者・権限を変えない。
  [[ -d "$OUTPUT_DIR" ]] || install -d -m 0755 -o "$APP_USER" -g "$APP_USER" "$OUTPUT_DIR"
  # マウント先として先に作られたrootのフォルダでは書けないため、ここで気付けるようにする。
  runuser -u "$APP_USER" -- test -w "$OUTPUT_DIR" ||
    msg_warn "保存先 $OUTPUT_DIR に書き込めません。共有元のフォルダをホスト側で chown -R $((100000 + APP_UID)):$((100000 + APP_UID)) してください(特権コンテナでは $APP_UID:$APP_UID)。"

  # 利用者が編集するファイルなので、更新では上書きしない。
  install -d -m 0755 "$ENV_DIR"
  if [[ ! -f "$ENV_FILE" ]]; then
    install -m 0600 /dev/null "$ENV_FILE"
    cat >"$ENV_FILE" <<EOF
# fetchtrove-web の設定。変更後は systemctl restart $SERVICE で反映する。
# 指定できる変数は、リポジトリの docs/configuration.mdを参照。
PORT=$PORT_DEFAULT
# ライブラリとして許可するフォルダ(「:」区切りで複数指定できる)
FETCHTROVE_LIBRARY_ROOTS=$OUTPUT_DIR
# 同時に動かすタスク数の上限
#SCRAPER_MAX_RUNNING_TASKS=8
EOF
  fi

  # タスクの保存先の既定値は相対パスの「output」なので、作業フォルダをデータの
  # 置き場にして $OUTPUT_DIR に解決させる。
  cat >"/etc/systemd/system/$SERVICE.service" <<EOF
[Unit]
Description=FetchTrove web server
Wants=network-online.target
After=network-online.target

[Service]
User=$APP_USER
Group=$APP_USER
WorkingDirectory=$DATA_DIR
Environment=FETCHTROVE_DATA_DIR=$DATA_DIR
Environment=FETCHTROVE_PLUGINS_DIR=$APP_DIR/plugins
EnvironmentFile=$ENV_FILE
ExecStart=$APP_DIR/fetchtrove-web
Restart=on-failure
RestartSec=5
TimeoutStopSec=30
NoNewPrivileges=true

[Install]
WantedBy=multi-user.target
EOF

  cat >/usr/bin/update <<EOF
#!/bin/sh
exec bash $APP_DIR/fetchtrove.sh update "\$@"
EOF
  chmod 0755 /usr/bin/update

  systemctl daemon-reload
  systemctl enable --quiet "$SERVICE"
  systemctl restart "$SERVICE"
}

configured_port() {
  local port
  port=$(sed -n 's/^PORT=\([0-9][0-9]*\)$/\1/p' "$ENV_FILE" | tail -n 1)
  printf '%s' "${port:-$PORT_DEFAULT}"
}

# 初回はプラグイン(wasm)のコンパイルがあるため、起動までしばらく待つ。
wait_until_up() {
  local i url
  url="http://127.0.0.1:$(configured_port)/"
  msg_info '起動を待っています'
  for ((i = 0; i < 60; i++)); do
    if curl -fs --noproxy '*' --max-time 5 -o /dev/null "$url"; then
      msg_ok '起動しました'
      return
    fi
    sleep 2
  done
  journalctl -u "$SERVICE" -n 30 --no-pager >&2 || true
  die "起動を確認できませんでした。ログ: journalctl -u $SERVICE"
}

container_install() {
  require_container_root
  check_inputs "$1" "$2"
  GITHUB_TOKEN=$(cat)
  msg_info '必要なパッケージを導入しています'
  export DEBIAN_FRONTEND=noninteractive
  apt-get -qq update
  apt-get -qq -y install ca-certificates curl jq >/dev/null
  msg_ok 'パッケージを導入しました'

  deploy "$1" "$2"
  bash "$APP_DIR/fetchtrove.sh" configure
  wait_until_up

  local ip setup
  ip=$(hostname -I | awk '{ print $1 }')
  msg_ok "URL: http://$ip:$(configured_port)/"
  setup=$(grep -oE 'http://localhost:[0-9]+/setup/[^[:space:]]+' "$DATA_DIR/INITIAL_SETUP_URL.txt" 2>/dev/null || true)
  if [[ -n "$setup" ]]; then
    printf '\n  次のURLを開いて管理者アカウントを作成してください(24時間有効・1回限り):\n\n    %s\n\n' "${setup/localhost/$ip}"
  fi
}

container_update() {
  require_container_root
  [[ -f "$APP_DIR/REPO" ]] || die "$APP が導入されていません。"
  local repo release=${1:-latest}
  repo=$(<"$APP_DIR/REPO")
  check_inputs "$repo" "$release"
  deploy "$repo" "$release"
  [[ -n "$DEPLOYED" ]] || return 0
  bash "$APP_DIR/fetchtrove.sh" configure
  wait_until_up
}

main() {
  case "${1:-}" in
  '') host_create ;;
  install) container_install "${2:?owner/repo}" "${3:?release}" ;;
  update) container_update "${2:-}" ;;
  configure) container_configure ;;
  *) die "不明な引数です: $1" ;;
  esac
}

main "$@"
