//! ホストが一手に引き受けるHTTP取得。
//!
//! プラグインはHTMLの解析だけを行い、実際のリクエストはすべてここを通る。
//! 「ドメイン別の同時実行数制限(セマフォ) → ドメイン別スロットリング →
//! 送信(429/5xx/接続エラー時はリトライ) → ステータス確認」という一連の流れを
//! 1箇所に集約しているため、どのプラグインの、どのワーカースレッドからの
//! リクエストでも同じドメインへのアクセスは一本化されて制御される
//! (以前はプラグイン(dll)ごとに別々の状態を持っていたため、同じドメインを
//! 複数のプラグインが扱うと制御が分断されていた)。
//!
//! # 429(Too Many Requests)などへの対応
//!
//! 429/5xx・タイムアウト・接続エラーは最大[`MAX_RETRIES`]回リトライする。待ち時間は
//! `Retry-After`(秒数・HTTP日付のどちらも)があればそれに従い、無ければ指数バックオフ。
//! `Retry-After`が[`MAX_RETRY_AFTER`]を超える場合は、ワーカーを長時間止めないよう、
//! リトライせず諦める。待ち時間は**「次に送信してよい時刻」**として記録するため、
//! 同じ相手への他のスレッドのリクエストも同じだけ待つ(1つのスレッドが429を受けたあとも、
//! 他のスレッドが叩き続けることが無い)。待機中は中断要求を確認する。
//!
//! # プロキシ
//!
//! [`HttpOptions`]で明示的に指定できる(環境変数`FETCHTROVE_PROXY`/
//! `FETCHTROVE_NO_PROXY`、CLIは`--proxy`/`--no-proxy`)。指定が無ければ、標準の環境変数
//! (`HTTP_PROXY`/`HTTPS_PROXY`/`ALL_PROXY`/`NO_PROXY`)に従う。
//!
//! プロキシは複数指定でき(WebShareのプロキシリストのように、出口のIPがそれぞれ異なる
//! もの)、リクエストごとに使い分ける。相手サイトは送信元のIPごとに制限をかけるため、
//! リクエスト間隔と429のクールダウンは**(プロキシ, ホスト)の組ごと**に管理し、
//! そのホストへ一番早く送れるプロキシを選ぶ。一方、5xx(相手サーバーの過負荷)の
//! クールダウンはホスト全体にかけ、同時実行数の上限も既定ではホスト全体の合計にする
//! (プロキシを増やしても相手への負荷が際限なく増えないように。
//! [`HttpOptions::per_proxy_concurrency`]で組ごとにもできる)。接続できない・認証に
//! 失敗する(407)プロキシは、しばらく選ばないようにする。1つのダウンロードの続きの
//! 取得(`Range`)は、署名付きURLが送信元のIPに結び付いていることがあるため、最初と
//! 同じプロキシで行う。
//!
//! デブリッドサービス(AllDebrid等のプレミアムリンクジェネレータ)の通信
//! ([`Fetcher::direct_client`]・[`Fetcher::download_to_file_parallel`])は、プロキシを
//! 一切通さず直接行う。これらのサービスはプロキシ・VPN・データセンターのIPからの
//! 利用を禁止・制限しており、アカウントを複数のIPから使うと共有を疑われるため。
//!
//! # 全体の同時リクエスト数
//!
//! 相手ごとの制限とは別に、こちら側(回線・プロキシの帯域、受信した本文を書き出す
//! ディスク)のため、全ホスト合計の同時リクエスト数に上限を設ける(既定は
//! [`DEFAULT_MAX_REQUESTS`]。環境変数`SCRAPER_MAX_REQUESTS`で起動時の値を、
//! [`Fetcher::set_max_requests`]で実行中に変えられる)。プロキシを増やすと送れる数は
//! 増えるが、受信した本文はすべて同じディスクへ書き出すため、上限が無いとディスクの
//! 書き込みが追いつかず、書き込み待ちで読み出しが止まった接続がタイムアウトして
//! リトライが重なる。本文を受信し終えるまで枠を使い、ホストの枠を確保してから全体の
//! 枠を待つ(全体の枠を持ったまま、混んでいるホストの空きを待って他のホストへの送信を
//! 塞がないように)。

use std::collections::{HashMap, VecDeque};
use std::net::IpAddr;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use reqwest::blocking::{Client, Response};

use crate::concurrency::{self, DomainLimits, DomainRule, Permit, Semaphore};
use crate::model::ScraperError;

const USER_AGENT: &str = "fetchtrove/0.1 (+https://github.com/)";
// タイムアウトを設定しないと、応答しない/極端に遅いサイトを指定された際に
// 呼び出したワーカースレッドが無期限にブロックし、以降の検索/ダウンロードが
// 一切進まなくなってしまう。
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// 同一ドメインへのリクエスト間隔の既定値(ミリ秒)。相手サイトに負荷を
/// かけすぎないための保守的な値。`SCRAPER_THROTTLE_MS` 環境変数で上書きでき
/// (`0` を指定するとスロットルを無効化する)、起動後も
/// [`Fetcher::set_min_interval_ms`] で動的に変更できる。
const DEFAULT_MIN_INTERVAL_MS: u64 = 1000;
/// 全ホスト合計の同時リクエスト数の上限の既定値(モジュールドキュメント参照)。
pub const DEFAULT_MAX_REQUESTS: usize = 16;
/// 全ホスト合計の同時リクエスト数の上限として設定できる最大値。
pub const MAX_MAX_REQUESTS: usize = 1024;
/// 429/5xx・タイムアウト・接続エラー時の最大リトライ回数。
const MAX_RETRIES: u32 = 4;
/// 指数バックオフの基準値(1回目の待機時間)。
const BASE_BACKOFF: Duration = Duration::from_millis(500);
/// バックオフの待機時間の上限(`Retry-After` 指定がない場合)。
const MAX_BACKOFF: Duration = Duration::from_secs(20);
/// `Retry-After`で待ってよい上限。これより長い待機を要求されたらリトライせず諦める。
const MAX_RETRY_AFTER: Duration = Duration::from_secs(120);
/// 待機中に中断要求を確認する間隔。
const CANCEL_POLL: Duration = Duration::from_millis(200);
/// [`Fetcher::download_to_file`]で本文の受信が途切れたとき、続きから取り直す回数の
/// 上限(続けて1バイトも進まなかった回数。受信が進めば数え直す)。
const MAX_RESUMES: u32 = 5;
/// [`Fetcher::download_to_file_parallel`]で、1回の要求で取得する塊の大きさ。
/// 小さいほど止まりやすい区間に全体が引きずられにくいが、要求の回数が増える。
#[cfg(not(test))]
const CHUNK_BYTES: u64 = 8 * 1024 * 1024;
/// テストでは小さな本文でも分割させる。
#[cfg(test)]
const CHUNK_BYTES: u64 = 8;
/// [`Fetcher::download_to_file_parallel`]で、1つのファイルを分ける塊の数の上限
/// (大きなファイルは塊を[`CHUNK_BYTES`]より大きくして、この数に収める)。
/// AllDebridの配信URLは、1本あたり約100回要求すると以後`404`を返す(実測)ため、
/// つなぎ直しの分の余裕を残して十分少なくする。
const MAX_CHUNKS: u64 = 40;

/// `total`バイトのファイルを分ける塊の大きさ。[`CHUNK_BYTES`]以上で、塊の数が
/// [`MAX_CHUNKS`]を超えない大きさ。
fn chunk_bytes(total: u64) -> u64 {
    CHUNK_BYTES.max(total.div_ceil(MAX_CHUNKS))
}
/// [`Fetcher::download_to_file_parallel`]の各接続で、これだけ何も届かなければ止まった
/// とみなして接続し直す(読み出し1回ごとの待ち時間の上限)。デブリッドサービスの配信
/// サーバーは、応答の先頭だけ返して本文を送ってこない接続がしばしばあり、つなぎ直すと
/// 流れ出すことが多いため、通常の[`REQUEST_TIMEOUT`]より短くする。
#[cfg(not(test))]
const CHUNK_STALL_TIMEOUT: Duration = Duration::from_secs(10);
#[cfg(test)]
const CHUNK_STALL_TIMEOUT: Duration = Duration::from_millis(500);
/// [`Fetcher::download_to_file_parallel`]で、全部の接続を合わせてこれだけ1バイトも
/// 受信できなければ諦める(個々の接続は、全体として進んでいる間は何度でもつなぎ直す)。
#[cfg(not(test))]
const NO_PROGRESS_LIMIT: Duration = Duration::from_secs(180);
#[cfg(test)]
const NO_PROGRESS_LIMIT: Duration = Duration::from_secs(2);
/// [`Fetcher::download_to_file_parallel`]で、塊の要求に`206`(要求した位置からの部分)
/// 以外の成功応答(`204 No Content`等)が続いたとき、諦めるまでの回数。デブリッド
/// サービスの配信サーバーは、同じ要求にまれに一時的に`204`を返す(要求し直すと
/// 正しく返る)。間を空けて要求し直し、塊を受信できれば数え直す。
const MAX_UNEXPECTED_RESPONSES: u32 = 8;
/// 止まった接続をつなぎ直す前の待ち時間(すぐに同じ要求を繰り返し続けないため)。
const STALL_RECONNECT_DELAY: Duration = Duration::from_millis(300);
const PROGRESS_INTERVAL: Duration = Duration::from_millis(200);
/// プロキシをしばらく選ばないようにする(ベンチに下げる)までの、続けて失敗した回数。
const PROXY_FAILURES_BEFORE_BENCH: u32 = 3;
/// プロキシを選ばないようにする時間の、1回目の長さ(続けて失敗するたびに倍にする)。
const PROXY_BENCH_BASE: Duration = Duration::from_secs(30);
/// プロキシを選ばないようにする時間の上限。
const PROXY_BENCH_MAX: Duration = Duration::from_secs(600);
/// プロキシを通さないホストへの通信の経路のキー(どのプロキシを選んでも同じ送信元になる)。
const DIRECT_ROUTE: &str = "direct";
/// 使用状況([`Fetcher::proxy_usage`])の「直近」の長さ。
const USAGE_WINDOW: Duration = Duration::from_secs(60);
/// 使用状況の受信バイト数を、まとめて記録する時間の幅。
const BYTES_BUCKET: Duration = Duration::from_secs(1);

/// HTTP取得の設定(プロキシ)。
#[derive(Debug, Clone, Default)]
pub struct HttpOptions {
    /// 使うプロキシのURL(`http://`/`https://`/`socks5://`/`socks5h://`。認証は
    /// `http://user:pass@host:port`)。複数あればリクエストごとに使い分ける
    /// (モジュールドキュメント参照)。空なら、標準の環境変数(`HTTP_PROXY`等)に従う。
    pub proxies: Vec<String>,
    /// プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式。例: `localhost,.internal.example`)。
    /// 未指定なら環境変数`NO_PROXY`。`proxies`が指定されている場合のみ意味を持つ。
    pub no_proxy: Option<String>,
    /// 同時実行数の上限([`DomainLimits`])を、(プロキシ, ホスト)の組ごとに適用する。
    /// `false`(既定)なら、どのプロキシから送るかによらずホスト全体の合計に適用する。
    pub per_proxy_concurrency: bool,
}

impl HttpOptions {
    /// 環境変数`FETCHTROVE_PROXY`(複数ならカンマ区切り。[`parse_proxy_list`])/
    /// `FETCHTROVE_NO_PROXY`/`FETCHTROVE_PER_PROXY_CONCURRENCY`(`1`/`true`)から作る
    /// (空文字は未指定)。
    pub fn from_env() -> Self {
        let var = |name: &str| std::env::var(name).ok().filter(|v| !v.trim().is_empty());
        Self {
            proxies: var("FETCHTROVE_PROXY")
                .map(|list| parse_proxy_list(&list))
                .unwrap_or_default(),
            no_proxy: var("FETCHTROVE_NO_PROXY"),
            per_proxy_concurrency: var("FETCHTROVE_PER_PROXY_CONCURRENCY")
                .is_some_and(|v| matches!(v.trim().to_ascii_lowercase().as_str(), "1" | "true" | "yes" | "on")),
        }
    }
}

impl HttpOptions {
    /// プロキシのURLに、ユーザー名・パスワードを組み込む(`http://user:pass@host:port`)。
    /// 認証情報は必要に応じてパーセントエンコードされる。URLが不正ならエラー。
    /// `username`が空ならURLをそのまま返す。
    pub fn proxy_url_with_credentials(
        url: &str,
        username: Option<&str>,
        password: Option<&str>,
    ) -> anyhow::Result<String> {
        let mut parsed =
            reqwest::Url::parse(url.trim()).map_err(|e| anyhow::anyhow!("プロキシのURLが不正です({url}): {e}"))?;
        if let Some(username) = username.filter(|u| !u.is_empty()) {
            parsed
                .set_username(username)
                .map_err(|_| anyhow::anyhow!("このURLにはユーザー名を指定できません"))?;
            if let Some(password) = password.filter(|p| !p.is_empty()) {
                parsed
                    .set_password(Some(password))
                    .map_err(|_| anyhow::anyhow!("このURLにはパスワードを指定できません"))?;
            }
        }
        Ok(parsed.to_string())
    }

    /// この設定でHTTPクライアントを作れるか確認する(不正なプロキシURLならエラー)。
    pub fn validate(&self) -> anyhow::Result<()> {
        ProxyPool::build(self).map(drop)
    }
}

/// プロキシの一覧の文字列(改行・カンマ区切り)を、URLの一覧にする。各項目は
/// `scheme://[user:pass@]host:port`のほか、スキームを省いた`host:port`(`http://`とみなす)と、
/// WebShareのプロキシリストのダウンロード形式`host:port:user:pass`も受け付ける。
/// `#`で始まる行はコメント。重複は取り除く。URLとしての検証はしない(クライアントを
/// 作る時に行う)。
pub fn parse_proxy_list(text: &str) -> Vec<String> {
    let mut proxies: Vec<String> = Vec::new();
    for line in text.lines().map(str::trim).filter(|line| !line.starts_with('#')) {
        for entry in line.split(',').map(str::trim).filter(|e| !e.is_empty()) {
            let url = normalize_proxy_entry(entry);
            if !proxies.contains(&url) {
                proxies.push(url);
            }
        }
    }
    proxies
}

/// [`parse_proxy_list`]の1項目をURLの形にそろえる。
fn normalize_proxy_entry(entry: &str) -> String {
    if entry.contains("://") {
        return entry.to_string();
    }
    if let [host, port, username, password] = entry.split(':').collect::<Vec<_>>()[..]
        && let Ok(url) =
            HttpOptions::proxy_url_with_credentials(&format!("http://{host}:{port}"), Some(username), Some(password))
    {
        return url.trim_end_matches('/').to_string();
    }
    format!("http://{entry}")
}

/// ログに出す用に、プロキシURLから認証情報とパスを取り除く(`http://host:port`の形)。
pub fn redact_proxy(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(parsed) => {
            let port = parsed.port().map(|p| format!(":{p}")).unwrap_or_default();
            format!("{}://{}{port}", parsed.scheme(), parsed.host_str().unwrap_or("?"))
        }
        Err(_) => "(解釈できないURL)".to_string(),
    }
}

/// `host`が、プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式)に当たるか。reqwestの
/// 判定(非公開)と同じ規則で、`*`はすべて、ドメインはそのサブドメインも含み(先頭の`.`・
/// `*.`は無視)、IPアドレスは完全一致かCIDR(`10.0.0.0/8`)。
fn bypasses_proxy(list: &str, host: &str) -> bool {
    let host = host.trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    let ip = host.parse::<IpAddr>().ok();
    list.split(',').map(str::trim).filter(|e| !e.is_empty()).any(|entry| {
        if entry == "*" {
            return true;
        }
        if let Some(ip) = ip {
            return match entry.split_once('/') {
                Some((network, bits)) => match (network.parse::<IpAddr>(), bits.parse::<u32>()) {
                    (Ok(network), Ok(bits)) => cidr_contains(network, bits, ip),
                    _ => false,
                },
                None => entry.trim_start_matches('[').trim_end_matches(']').parse::<IpAddr>() == Ok(ip),
            };
        }
        let domain = entry
            .trim_start_matches("*.")
            .trim_start_matches('.')
            .to_ascii_lowercase();
        host == domain || host.ends_with(&format!(".{domain}"))
    })
}

/// `ip`が`network/bits`の範囲に入るか(IPv4とIPv6は混ぜない)。
fn cidr_contains(network: IpAddr, bits: u32, ip: IpAddr) -> bool {
    let (network, ip, width) = match (network, ip) {
        (IpAddr::V4(n), IpAddr::V4(i)) => (u128::from(u32::from(n)), u128::from(u32::from(i)), 32),
        (IpAddr::V6(n), IpAddr::V6(i)) => (u128::from(n), u128::from(i), 128),
        _ => return false,
    };
    if bits > width {
        return false;
    }
    let shift = width - bits;
    shift >= 128 || (network >> shift) == (ip >> shift)
}

/// `reqwest::blocking::Client`を、どのスレッドで手放しても安全にする入れ物。
///
/// blockingクライアントは内部にtokioのランタイムを持ち、非同期コンテキスト(Webサーバーの
/// ハンドラなど)の中で最後の参照を破棄すると`Cannot drop a runtime in a context where
/// blocking is not allowed`でpanicする。実行時のプロキシ設定変更で古いクライアントを
/// 破棄するのは、まさにその非同期のハンドラの中なので、破棄は専用のスレッドに任せる。
struct SafeClient(Option<Client>);

impl SafeClient {
    fn new(client: Client) -> Self {
        Self(Some(client))
    }

    /// クライアントの複製(安価)。
    fn get(&self) -> Client {
        self.0.as_ref().expect("Dropの間以外は常にSome").clone()
    }
}

impl Drop for SafeClient {
    fn drop(&mut self) {
        if let Some(client) = self.0.take() {
            std::thread::spawn(move || drop(client));
        }
    }
}

/// HTTPクライアントの経路。
enum ClientProxy<'a> {
    /// 標準の環境変数(`HTTP_PROXY`等)に従う。
    FromEnv,
    /// 明示的に指定したプロキシ(標準の環境変数のプロキシより優先する)。
    Explicit { url: &'a str, no_proxy: Option<&'a str> },
    /// プロキシを一切通さない(標準の環境変数のプロキシも使わない)。
    Direct,
}

/// HTTPクライアントを作る。`timeout`は接続・読み出し1回ごとの待ち時間の上限
/// (blocking版の`reqwest`は全体の期限ではなく、操作1回ごとに適用する)。
fn build_client(proxy: ClientProxy, timeout: Duration) -> anyhow::Result<Client> {
    let mut builder = Client::builder()
        .user_agent(USER_AGENT)
        .timeout(timeout)
        .connect_timeout(CONNECT_TIMEOUT);

    if let ClientProxy::Direct = proxy {
        builder = builder.no_proxy();
    }
    if let ClientProxy::Explicit { url, no_proxy } = proxy {
        let redacted = redact_proxy(url);
        // reqwestは未対応のスキーム(`ftp://`等)を作成時には弾かず、リクエスト時に失敗するため、
        // 設定した時点で分かるよう、ここで検証する。
        let scheme = reqwest::Url::parse(url)
            .map_err(|e| anyhow::anyhow!("プロキシのURLが不正です({redacted}): {e}"))?
            .scheme()
            .to_string();
        if !matches!(scheme.as_str(), "http" | "https" | "socks5" | "socks5h") {
            anyhow::bail!(
                "プロキシのURLが不正です({redacted}): スキームは http/https/socks5/socks5h のいずれかにしてください"
            );
        }
        let no_proxy = match no_proxy {
            Some(list) => reqwest::NoProxy::from_string(list),
            None => reqwest::NoProxy::from_env(),
        };
        let proxy = reqwest::Proxy::all(url)
            .map_err(|e| anyhow::anyhow!("プロキシのURLが不正です({redacted}): {e}"))?
            .no_proxy(no_proxy);
        // 明示したプロキシを、標準の環境変数のプロキシより優先する(併用しない)。
        builder = builder.no_proxy().proxy(proxy);
    }
    Ok(builder.build()?)
}

/// プロキシ1つ分(明示的な指定が無ければ、標準の環境変数に従う1つ)のHTTPクライアントと状態。
struct ProxySlot {
    /// リクエスト間隔などを管理するキー(パスワードを除いたURL。ユーザー名だけが違う
    /// プロキシ(WebShareのバックボーン接続)を区別するため、ユーザー名は残す)。
    key: String,
    /// 表示用(認証情報を伏せたもの)。明示的なプロキシでなければ`None`。
    label: Option<String>,
    /// 認証情報を含むURL(外部ツールに渡す用)。明示的なプロキシでなければ`None`。
    url: Option<String>,
    client: SafeClient,
    /// [`Fetcher::download_to_file_parallel`]用の、止まった接続に早く気づけるよう読み出しの
    /// 待ち時間を短くした([`CHUNK_STALL_TIMEOUT`])クライアント。設定は`client`と同じ。
    chunk_client: SafeClient,
    health: Mutex<ProxyHealth>,
}

#[derive(Default)]
struct ProxyHealth {
    /// 続けて失敗した回数(成功したら数え直す)。
    failures: u32,
    /// この時刻までは(他に選べるプロキシがあれば)選ばない。
    benched_until: Option<Instant>,
}

impl ProxySlot {
    fn new(url: Option<&str>, no_proxy: Option<&str>) -> anyhow::Result<Self> {
        let proxy = || match url {
            Some(url) => ClientProxy::Explicit { url, no_proxy },
            None => ClientProxy::FromEnv,
        };
        Ok(Self {
            key: url.map(proxy_key).unwrap_or_else(|| "default".to_string()),
            label: url.map(redact_proxy),
            url: url.map(str::to_string),
            client: SafeClient::new(build_client(proxy(), REQUEST_TIMEOUT)?),
            chunk_client: SafeClient::new(build_client(proxy(), CHUNK_STALL_TIMEOUT)?),
            health: Mutex::default(),
        })
    }

    /// プロキシを一切通さない経路([`ProxyPool::direct`])。
    fn direct() -> anyhow::Result<Self> {
        Ok(Self {
            key: DIRECT_ROUTE.to_string(),
            label: None,
            url: None,
            client: SafeClient::new(build_client(ClientProxy::Direct, REQUEST_TIMEOUT)?),
            chunk_client: SafeClient::new(build_client(ClientProxy::Direct, CHUNK_STALL_TIMEOUT)?),
            health: Mutex::default(),
        })
    }

    fn health(&self) -> std::sync::MutexGuard<'_, ProxyHealth> {
        self.health.lock().expect("ProxyHealthのMutexが破損しています")
    }

    fn benched(&self, now: Instant) -> bool {
        self.health().benched_until.is_some_and(|until| until > now)
    }

    fn succeeded(&self) {
        *self.health() = ProxyHealth::default();
    }

    /// 失敗を記録する。続けて[`PROXY_FAILURES_BEFORE_BENCH`]回失敗したら(`fatal`なら
    /// すぐに)、しばらく選ばないようにする(続けて失敗するほど長く)。
    fn failed(&self, fatal: bool) {
        let mut health = self.health();
        health.failures += 1;
        if fatal {
            health.failures = health.failures.max(PROXY_FAILURES_BEFORE_BENCH);
        }
        if health.failures >= PROXY_FAILURES_BEFORE_BENCH {
            let doublings = health.failures - PROXY_FAILURES_BEFORE_BENCH;
            let bench = PROXY_BENCH_BASE
                .saturating_mul(2u32.saturating_pow(doublings))
                .min(PROXY_BENCH_MAX);
            health.benched_until = Some(Instant::now() + bench);
        }
    }
}

/// プロキシURLから、パスワードだけを取り除く。
fn proxy_key(url: &str) -> String {
    match reqwest::Url::parse(url) {
        Ok(mut parsed) => {
            let _ = parsed.set_password(None);
            parsed.to_string()
        }
        Err(_) => redact_proxy(url),
    }
}

/// 使い分けるプロキシの一覧。設定の変更時は丸ごと作り直して差し替える(進行中の
/// リクエストは、古い一覧のプロキシのまま完走する)。
struct ProxyPool {
    /// 1つ以上。
    slots: Vec<Arc<ProxySlot>>,
    /// プロキシを一切通さない経路。デブリッドサービスの通信([`Fetcher::direct_client`])に
    /// 使う(モジュールドキュメント参照)。使い分けの候補([`Self::routes`])には含めない。
    direct: Arc<ProxySlot>,
    /// プロキシを使わないホストの一覧(明示的なプロキシがある場合だけ)。
    no_proxy: Option<String>,
    per_proxy_concurrency: bool,
}

impl ProxyPool {
    fn build(options: &HttpOptions) -> anyhow::Result<Self> {
        let mut slots: Vec<Arc<ProxySlot>> = Vec::new();
        for url in options.proxies.iter().map(|p| p.trim()).filter(|p| !p.is_empty()) {
            let slot = ProxySlot::new(Some(url), options.no_proxy.as_deref())?;
            if !slots.iter().any(|s| s.key == slot.key) {
                slots.push(Arc::new(slot));
            }
        }
        let explicit = !slots.is_empty();
        if !explicit {
            slots.push(Arc::new(ProxySlot::new(None, None)?));
        }
        let no_proxy = explicit
            .then(|| {
                options.no_proxy.clone().or_else(|| {
                    ["NO_PROXY", "no_proxy"]
                        .iter()
                        .find_map(|name| std::env::var(name).ok().filter(|v| !v.trim().is_empty()))
                })
            })
            .flatten();
        Ok(Self {
            slots,
            direct: Arc::new(ProxySlot::direct()?),
            no_proxy,
            per_proxy_concurrency: options.per_proxy_concurrency,
        })
    }

    fn primary(&self) -> &Arc<ProxySlot> {
        &self.slots[0]
    }

    /// `host`へ送れる経路の候補。`pinned`があればそのプロキシだけ。プロキシを通さない
    /// ホストなら、どれを選んでも同じ直接の通信になるため、先頭の1つだけにする。
    fn routes(&self, pinned: Option<&Arc<ProxySlot>>, host: &str) -> Vec<Route> {
        let bypass = self.no_proxy.as_deref().is_some_and(|list| bypasses_proxy(list, host));
        let route = |slot: &Arc<ProxySlot>| Route {
            slot: Arc::clone(slot),
            key: if bypass {
                DIRECT_ROUTE.to_string()
            } else {
                slot.key.clone()
            },
        };
        match pinned {
            Some(slot) => vec![route(slot)],
            None if bypass => vec![route(self.primary())],
            None => self.slots.iter().map(route).collect(),
        }
    }
}

/// 1回のリクエストの経路: 使うプロキシと、リクエスト間隔などを管理するキー。
#[derive(Clone)]
struct Route {
    slot: Arc<ProxySlot>,
    /// 通常はプロキシのキー。プロキシを通さないホストへの通信なら[`DIRECT_ROUTE`]。
    key: String,
}

/// 送受信1回分の同時実行数の枠(ホストの枠(上限が無ければ`None`)と全体の枠)。
/// dropで返却される。
#[derive(Default)]
struct Permits {
    _host: Option<Permit>,
    _total: Option<Permit>,
}

/// [`Fetcher::reserve`]で確保した、外部ツールの送信1回分の枠。保持している間、
/// そのホストの同時実行数の枠を1つ使う。
pub struct Reservation {
    _permit: Permits,
    /// 選んだ経路のキー(外部ツールの受信を使用状況に数えるため)。
    route_key: String,
    proxy: Option<(String, Option<String>)>,
}

impl Reservation {
    /// 外部ツールに使わせるプロキシ(認証情報を含むURL)と、プロキシを通さないホストの一覧。
    /// `None`なら明示的なプロキシは無い(起動時の環境変数に従う)。ログ等には出さないこと。
    pub fn proxy(&self) -> Option<(String, Option<String>)> {
        self.proxy.clone()
    }
}

/// 経路(プロキシ)1つの使用状況([`Fetcher::proxy_usage`])。プロキシが実際に使われて
/// いるかを稼働状況画面で確かめられるようにする。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProxyUsage {
    /// 表示用のプロキシ(認証情報を伏せたURL)。プロキシを通さない(直接の)通信なら`None`。
    pub proxy: Option<String>,
    /// これまでに送ったリクエストの数(リトライを含む)。
    pub requests_total: u64,
    /// 直近1分に送ったリクエストの数。
    pub requests_last_minute: u64,
    /// これまでに受信した本文のバイト数。
    pub bytes_total: u64,
    /// 直近1分に受信した本文のバイト数。大きなファイルは1回のリクエストで長く受信し
    /// 続けるため、リクエストの数だけでは使われているかが分からない。
    pub bytes_last_minute: u64,
    /// 429(送信元のIPへの制限)を受けた数。
    pub rate_limited: u64,
    /// 接続・認証(407)・ゲートウェイ(502/504)の失敗の数。
    pub errors: u64,
    /// 最後に送信または受信した時刻(unix秒)。
    pub last_used: Option<u64>,
    /// 失敗が続いたため選ばないようにしている場合の、残りの秒数。
    pub benched_secs: Option<u64>,
}

/// [`ProxyUsage`]の元になる集計。プロキシの一覧を作り直しても(WebShareの一覧の
/// 更新など)引き継げるよう、経路のキーごとに[`Fetcher`]が持つ。
#[derive(Default)]
struct RouteStats {
    requests: u64,
    rate_limited: u64,
    errors: u64,
    bytes: u64,
    last_used: Option<SystemTime>,
    /// 直近[`USAGE_WINDOW`]の送信時刻(古い順)。
    recent: VecDeque<Instant>,
    /// 直近[`USAGE_WINDOW`]の受信バイト数(古い順)。読み出しのたびに要素を増やさない
    /// よう、[`BYTES_BUCKET`]ごとにまとめる(要素の時刻はまとめ始めた時刻)。
    recent_bytes: VecDeque<(Instant, u64)>,
}

impl RouteStats {
    fn forget_old(&mut self, now: Instant) {
        let old = |t: &Instant| now.duration_since(*t) > USAGE_WINDOW;
        while self.recent.front().is_some_and(old) {
            self.recent.pop_front();
        }
        while self.recent_bytes.front().is_some_and(|(t, _)| old(t)) {
            self.recent_bytes.pop_front();
        }
    }

    fn bytes_last_minute(&self) -> u64 {
        self.recent_bytes.iter().map(|(_, n)| n).sum()
    }
}

/// 送信1回の結果(使用状況の集計用)。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Sent {
    Ok,
    RateLimited,
    Failed,
}

/// 「次に送信してよい時刻」。異なるドメインへのアクセスは互いに待たせず、同じ
/// ドメインへのアクセスだけ間隔を空けるよう、グローバル単一値ではなくホスト名を
/// キーにしたマップにしている。
#[derive(Default)]
struct Schedule {
    /// (経路のキー, ホスト名)ごと。リクエスト間隔と、429などで待つよう求められた時刻
    /// (その送信元だけのクールダウン)を書き込む。
    by_route: HashMap<(String, String), Instant>,
    /// ホスト名ごと。5xx(相手サーバーの過負荷)で待つよう求められた時刻(どのプロキシ
    /// から送っても待つクールダウン)を書き込む。
    by_host: HashMap<String, Instant>,
}

pub struct Fetcher {
    /// 使い分けるプロキシ。実行時に差し替えられる(プロキシ設定の変更を再起動無しで
    /// 反映するため)。`reqwest`のクライアントは`Clone`が安価なので、リクエストごとに
    /// 複製して使い、進行中のリクエストは古いクライアントのまま完走させる。
    pool: RwLock<Arc<ProxyPool>>,
    limits: DomainLimits,
    /// 全ホスト合計の同時リクエスト数の上限(モジュールドキュメント参照)。
    total: Arc<Semaphore>,
    min_interval_ms: AtomicU64,
    /// ドメインパターンごとのリクエスト間隔(ミリ秒)。マッチするホストでは
    /// `min_interval_ms`の代わりにこちらを使う([`Self::set_domain_rules`])。
    domain_intervals: RwLock<Vec<(String, u64)>>,
    schedule: Mutex<Schedule>,
    /// 同じくらい早く送れるプロキシが複数あるとき、順に回すための数。
    rotation: AtomicUsize,
    /// 経路のキーごとの使用状況。
    usage: Mutex<HashMap<String, RouteStats>>,
}

/// URLのホスト名。
fn host_of(url: &str) -> Result<String, ScraperError> {
    reqwest::Url::parse(url)
        .map_err(|e| ScraperError::Network(format!("URLを解釈できません: {url}: {e}")))?
        .host_str()
        .map(str::to_string)
        .ok_or_else(|| ScraperError::Network(format!("URLにホスト名がありません: {url}")))
}

impl Fetcher {
    /// 環境変数(`FETCHTROVE_PROXY`等)の設定で作る。
    pub fn new(limits: DomainLimits) -> anyhow::Result<Arc<Self>> {
        Self::with_options(limits, HttpOptions::from_env())
    }

    pub fn with_options(limits: DomainLimits, options: HttpOptions) -> anyhow::Result<Arc<Self>> {
        let pool = ProxyPool::build(&options)?;
        let min_interval_ms = std::env::var("SCRAPER_THROTTLE_MS")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_MIN_INTERVAL_MS);
        let max_requests = std::env::var("SCRAPER_MAX_REQUESTS")
            .ok()
            .and_then(|v| v.trim().parse::<usize>().ok())
            .filter(|n| (1..=MAX_MAX_REQUESTS).contains(n))
            .unwrap_or(DEFAULT_MAX_REQUESTS);
        Ok(Arc::new(Self {
            pool: RwLock::new(Arc::new(pool)),
            limits,
            total: Arc::new(Semaphore::new(max_requests)),
            min_interval_ms: AtomicU64::new(min_interval_ms),
            domain_intervals: RwLock::new(Vec::new()),
            schedule: Mutex::new(Schedule::default()),
            rotation: AtomicUsize::new(0),
            usage: Mutex::default(),
        }))
    }

    /// HTTP設定(プロキシ)を差し替える。次のリクエストから反映され、進行中のリクエストは
    /// 影響を受けない。不正な設定ならエラーを返し、今の設定のまま変えない。
    pub fn set_http_options(&self, options: &HttpOptions) -> anyhow::Result<()> {
        let pool = ProxyPool::build(options)?;
        *self.pool.write().expect("poolのRwLockが破損しています") = Arc::new(pool);
        Ok(())
    }

    fn pool(&self) -> Arc<ProxyPool> {
        Arc::clone(&self.pool.read().expect("poolのRwLockが破損しています"))
    }

    /// プロキシを一切通さないHTTPクライアント。スロットル・リトライを通さずに、
    /// ヘッダーやPOSTが必要なデブリッドサービスのAPIを呼ぶために使う(プロキシを
    /// 通さない理由はモジュールドキュメント参照)。
    pub fn direct_client(&self) -> Client {
        self.pool().direct.client.get()
    }

    /// `url`へ1回送るためのHTTPクライアント。ヘッダーを自分で付けたい要求(GitHubのAPI等)の
    /// ために使う。プロキシ設定とリクエスト間隔には従うが、リトライはしない。
    pub fn client_for(&self, url: &str) -> Result<Client, ScraperError> {
        let host = host_of(url)?;
        let route = self.throttle(&self.pool(), None, &host, &|| false)?;
        Ok(route.slot.client.get())
    }

    /// 明示的に指定されたプロキシ(`http://host:port`。認証情報は伏せてある)の一覧。
    pub fn proxies(&self) -> Vec<String> {
        self.pool().slots.iter().filter_map(|slot| slot.label.clone()).collect()
    }

    /// 明示的に指定されたプロキシの、ログ用の要約(複数なら先頭と残りの件数。認証情報は
    /// 伏せてある)。
    pub fn proxy(&self) -> Option<String> {
        match self.proxies().as_slice() {
            [] => None,
            [one] => Some(one.clone()),
            [first, rest @ ..] => Some(format!("{first} ほか{}件", rest.len())),
        }
    }

    /// 今のプロキシそれぞれと、プロキシを通さない(直接の)通信の使用状況。直接の通信は、
    /// 実際に送ったことがあるか、明示的なプロキシが無い場合だけ含める。
    pub fn proxy_usage(&self) -> Vec<ProxyUsage> {
        let pool = self.pool();
        let now = Instant::now();
        let mut usage = self.usage.lock().expect("usageのMutexが破損しています");
        let mut snapshot = |key: &str, proxy: Option<String>, benched_secs: Option<u64>| {
            let stats = usage.entry(key.to_string()).or_default();
            stats.forget_old(now);
            ProxyUsage {
                proxy,
                requests_total: stats.requests,
                requests_last_minute: stats.recent.len() as u64,
                bytes_total: stats.bytes,
                bytes_last_minute: stats.bytes_last_minute(),
                rate_limited: stats.rate_limited,
                errors: stats.errors,
                last_used: stats
                    .last_used
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_secs()),
                benched_secs,
            }
        };
        let mut result: Vec<ProxyUsage> = pool
            .slots
            .iter()
            .map(|slot| {
                let benched = slot
                    .health()
                    .benched_until
                    .filter(|until| *until > now)
                    .map(|until| until.duration_since(now).as_secs().max(1));
                snapshot(&slot.key, slot.label.clone(), benched)
            })
            .collect();
        let explicit = pool.slots.iter().any(|slot| slot.label.is_some());
        let direct = snapshot(DIRECT_ROUTE, None, None);
        if explicit && direct.requests_total > 0 {
            result.push(direct);
        }
        result
    }

    /// 経路`route_key`での送信1回を、使用状況に数える。
    fn record(&self, route_key: &str, sent: Sent) {
        let now = Instant::now();
        let mut usage = self.usage.lock().expect("usageのMutexが破損しています");
        let stats = usage.entry(route_key.to_string()).or_default();
        stats.requests += 1;
        stats.last_used = Some(SystemTime::now());
        stats.recent.push_back(now);
        stats.forget_old(now);
        match sent {
            Sent::Ok => {}
            Sent::RateLimited => stats.rate_limited += 1,
            Sent::Failed => stats.errors += 1,
        }
    }

    /// 経路`route_key`で受信した本文`bytes`バイトを、使用状況に数える。
    fn record_bytes(&self, route_key: &str, bytes: u64) {
        if bytes == 0 {
            return;
        }
        let now = Instant::now();
        let mut usage = self.usage.lock().expect("usageのMutexが破損しています");
        let stats = usage.entry(route_key.to_string()).or_default();
        stats.bytes += bytes;
        stats.last_used = Some(SystemTime::now());
        match stats.recent_bytes.back_mut() {
            Some((since, total)) if now.duration_since(*since) < BYTES_BUCKET => *total += bytes,
            _ => stats.recent_bytes.push_back((now, bytes)),
        }
        stats.forget_old(now);
    }

    /// `host`へのリクエストを、互いを待たせずに同時に進められる数。経路(プロキシ)の数を
    /// 基本に、ホスト全体で数える同時実行数の上限があればそれで抑える
    /// ([`HttpOptions::per_proxy_concurrency`]なら上限は経路ごとなので抑えない)。
    /// 全ホスト合計の上限([`Self::max_requests`])を超えることも無い。
    /// 1つのタスクの中で、作品をいくつ並行にダウンロードするかに使う。
    pub fn parallelism(&self, host: &str) -> usize {
        let pool = self.pool();
        let routes = pool.routes(None, host).len();
        match self.limits.limit_for(host) {
            Some(limit) if !pool.per_proxy_concurrency => routes.min(limit),
            _ => routes,
        }
        .min(self.max_requests())
        .max(1)
    }

    /// 全ホスト合計の同時リクエスト数の上限。
    pub fn max_requests(&self) -> usize {
        self.total.limit()
    }

    /// 全ホスト合計の同時リクエスト数の上限を変える(設定画面での変更を再起動無しで
    /// 反映するため)。`1`〜[`MAX_MAX_REQUESTS`]に丸める。送受信中のリクエストは
    /// そのまま完走し、次に枠を確保するリクエストから反映される。
    pub fn set_max_requests(&self, limit: usize) {
        self.total.set_limit(limit.clamp(1, MAX_MAX_REQUESTS));
    }

    /// `url`のホストへの送信を、このFetcherを通さない外部ツール(yt-dlp)が
    /// 行う前に呼ぶ。プロキシを選んでリクエスト間隔を空け、同時実行数の枠を1つ確保して
    /// 返す(返り値を保持している間、そのホストへの他のリクエストの枠が1つ減る)。
    /// 外部ツールには、返り値の[`Reservation::proxy`]を使わせること。
    pub fn reserve(&self, url: &str, cancel: &dyn Fn() -> bool) -> Result<Reservation, ScraperError> {
        let host = host_of(url)?;
        let pool = self.pool();
        let route = self.throttle(&pool, None, &host, cancel)?;
        self.record(&route.key, Sent::Ok);
        Ok(Reservation {
            _permit: self.acquire(&pool, &route, &host),
            route_key: route.key.clone(),
            proxy: route.slot.url.clone().map(|url| (url, pool.no_proxy.clone())),
        })
    }

    /// [`Self::reserve`]で確保した経路で外部ツールが受信した`bytes`バイトを、
    /// その経路の使用状況に数える。
    pub fn record_reserved_bytes(&self, reservation: &Reservation, bytes: u64) {
        self.record_bytes(&reservation.route_key, bytes);
    }

    /// 同一ドメインへのリクエスト間隔(ミリ秒)を変更する(設定画面での変更を
    /// サーバー再起動無しで反映するため)。
    pub fn set_min_interval_ms(&self, ms: u64) {
        self.min_interval_ms.store(ms, Ordering::Relaxed);
    }

    /// ドメイン別の通信設定(リクエスト間隔・同時実行数)を差し替える(設定画面での
    /// 変更をサーバー再起動無しで反映するため)。次のリクエストから反映される。
    /// 指定の無いホストは、全体のリクエスト間隔([`Self::set_min_interval_ms`])と、
    /// 起動時に指定した同時実行数に従う。不正なルールがあればエラーを返し、何も変えない。
    pub fn set_domain_rules(&self, rules: &[DomainRule]) -> Result<(), String> {
        let rules = rules
            .iter()
            .map(|rule| rule.clone().normalized())
            .collect::<Result<Vec<_>, _>>()?;
        let limits = rules
            .iter()
            .filter_map(|rule| Some((rule.pattern.clone(), rule.concurrency?)))
            .collect();
        self.limits.set_overrides(limits)?;
        *self
            .domain_intervals
            .write()
            .expect("domain_intervalsのRwLockが破損しています") = rules
            .iter()
            .filter_map(|rule| Some((rule.pattern.clone(), rule.min_interval_ms?)))
            .collect();
        Ok(())
    }

    /// `host`へのリクエスト間隔。ドメイン別の設定があればそれを、無ければ全体の設定を使う。
    fn min_interval(&self, host: &str) -> Duration {
        let domain_intervals = self
            .domain_intervals
            .read()
            .expect("domain_intervalsのRwLockが破損しています");
        Duration::from_millis(
            concurrency::lookup(&domain_intervals, host)
                .unwrap_or_else(|| self.min_interval_ms.load(Ordering::Relaxed)),
        )
    }

    /// `host`へ送る経路(プロキシ)を選び、その経路での直前の送信から`min_interval`以上
    /// 空き、かつクールダウン([`Self::cool_down_route`]/[`Self::cool_down_host`])が明ける
    /// まで待機させる。`pinned`があればそのプロキシを使い、無ければ一番早く送れるもの
    /// (同じなら順番に)を選ぶ。しばらく選ばないことにしたプロキシ([`ProxySlot::failed`])は、
    /// 他に選べるものが無い場合だけ選ぶ。
    ///
    /// マップには「最後に送信した時刻」ではなく「次に送信してよい時刻」を予約して
    /// 書き込む。こうすることで、同一ホスト宛てのリクエストを複数スレッドが同時に
    /// 呼んでも、ロックを握っている間に各スレッドが異なる(intervalずつずれた)
    /// 予約時刻を受け取れる。待機中は中断要求を確認する。
    fn throttle(
        &self,
        pool: &ProxyPool,
        pinned: Option<&Arc<ProxySlot>>,
        host: &str,
        cancel: &dyn Fn() -> bool,
    ) -> Result<Route, ScraperError> {
        let interval = self.min_interval(host);
        let candidates = pool.routes(pinned, host);
        let now = Instant::now();
        let (route, scheduled) = {
            let mut schedule = self.schedule.lock().expect("throttleマップのMutexが破損しています");
            let host_ready = schedule.by_host.get(host).copied().map_or(now, |next| next.max(now));
            let any_healthy = candidates.iter().any(|route| !route.slot.benched(now));
            let start = self.rotation.fetch_add(1, Ordering::Relaxed);
            let (route, ready) = (0..candidates.len())
                .map(|i| &candidates[(start + i) % candidates.len()])
                .filter(|route| !any_healthy || !route.slot.benched(now))
                .map(|route| {
                    let next = schedule.by_route.get(&(route.key.clone(), host.to_string())).copied();
                    (route, next.map_or(host_ready, |next| next.max(host_ready)))
                })
                .min_by_key(|(_, ready)| *ready)
                .expect("経路の候補は1つ以上ある");
            schedule
                .by_route
                .insert((route.key.clone(), host.to_string()), ready + interval);
            (route.clone(), ready)
        };
        sleep(scheduled.saturating_duration_since(now), cancel)?;
        Ok(route)
    }

    /// `route`で`host`へ送るための同時実行数の枠。既定ではホスト全体で数え、
    /// [`HttpOptions::per_proxy_concurrency`]なら経路ごとに数える。ホストの枠を確保して
    /// から全体の枠も待つ。
    fn acquire(&self, pool: &ProxyPool, route: &Route, host: &str) -> Permits {
        let host_permit = if pool.per_proxy_concurrency {
            self.limits.acquire_keyed(host, &format!("{}\n{host}", route.key))
        } else {
            self.limits.acquire(host)
        };
        Permits {
            _host: host_permit,
            _total: Some(self.total.acquire()),
        }
    }

    /// `route_key`の経路から`host`宛ての次の送信を、少なくとも`wait`後まで見送らせる
    /// (429などで待つよう求められたとき、同じ経路の他のスレッドのリクエストも待たせるため。
    /// 他のプロキシからは送り続けられる)。
    fn cool_down_route(&self, route_key: &str, host: &str, wait: Duration) {
        let until = Instant::now() + wait;
        let mut schedule = self.schedule.lock().expect("throttleマップのMutexが破損しています");
        let next = schedule
            .by_route
            .entry((route_key.to_string(), host.to_string()))
            .or_insert(until);
        *next = (*next).max(until);
    }

    /// `host`宛ての次の送信を、どのプロキシからでも少なくとも`wait`後まで見送らせる
    /// (相手サーバーの過負荷を表す5xxを受けたとき)。
    fn cool_down_host(&self, host: &str, wait: Duration) {
        let until = Instant::now() + wait;
        let mut schedule = self.schedule.lock().expect("throttleマップのMutexが破損しています");
        let next = schedule.by_host.entry(host.to_string()).or_insert(until);
        *next = (*next).max(until);
    }

    /// URLをGETし、本文を生バイト列で返す。`cancel`が`true`を返したら、待機中でも
    /// [`ScraperError::Cancelled`]で打ち切る。
    pub fn get_bytes(&self, url: &str, cancel: &dyn Fn() -> bool) -> Result<Vec<u8>, ScraperError> {
        // 同時実行数の枠(`_permit`)は本文を読み終えるまで保持する。
        let (resp, _permit, route) = self.send(url, None, None, None, cancel)?;
        let body = resp.bytes().map_err(|e| ScraperError::Network(e.to_string()))?;
        self.record_bytes(&route.key, body.len() as u64);
        Ok(body.to_vec())
    }

    /// URLをGETし、転送をすべてたどった先のURLを返す(本文は受信せずに切る)。
    pub fn resolve_redirects(&self, url: &str, cancel: &dyn Fn() -> bool) -> Result<String, ScraperError> {
        let (resp, _permit, _route) = self.send(url, None, None, None, cancel)?;
        Ok(resp.url().to_string())
    }

    /// URLをGETし、本文を一時ファイルへ少しずつ書き出す(動画のように、メモリに
    /// 載せたくない大きな本文向け)。
    ///
    /// 本文の読み出しは一定量ずつ行い、そのたびに中断要求を確認し、今回読んだ
    /// バイト数と本文全体の長さ(`Content-Length`。分からなければ`None`)を
    /// `on_bytes`へ渡す。blocking版の`reqwest`は[`REQUEST_TIMEOUT`]を
    /// 読み出し1回ごとに適用するため、[`Self::get_bytes`]と違って「本文全体を
    /// 30秒以内に読み切る」必要はなく、「30秒間何も届かなければ失敗」になる。
    /// 一時ファイルは`temp_dir`に作る(`None`ならOSの一時フォルダ)。途中で
    /// 失敗・中断した場合、一時ファイルは削除される。
    ///
    /// 本文の受信が途中で途切れた(止まったまま30秒経った・切断された)場合は、
    /// 受信済みの位置から`Range`で続きを取り直す(デブリッドサービスの配信サーバーの
    /// ように、元のホスターから取り寄せながら中継するため途中で長く止まるサーバーが
    /// ある)。続きを返せない(`206`で続きの位置から返さない)サーバーなら、その時点で
    /// 失敗にする。
    pub fn download_to_file(
        &self,
        url: &str,
        temp_dir: Option<&std::path::Path>,
        cancel: &dyn Fn() -> bool,
        on_bytes: &dyn Fn(u64, Option<u64>),
    ) -> Result<tempfile::TempPath, ScraperError> {
        self.download_to_file_with_referer(url, None, temp_dir, cancel, on_bytes)
    }

    /// [`Self::download_to_file`]と同じだが、`referer`があれば`Referer`ヘッダーとして
    /// 送る(直リンクを禁止していて、自サイトのページからの参照でないと本文を返さない
    /// 配信元向け。続きから取り直す要求にも同じ値を送る)。
    pub fn download_to_file_with_referer(
        &self,
        url: &str,
        referer: Option<&str>,
        temp_dir: Option<&std::path::Path>,
        cancel: &dyn Fn() -> bool,
        on_bytes: &dyn Fn(u64, Option<u64>),
    ) -> Result<tempfile::TempPath, ScraperError> {
        self.download_via(None, url, referer, temp_dir, cancel, on_bytes)
    }

    /// [`Self::download_to_file_with_referer`]の本体。`pinned`があればそのプロキシで取得する。
    fn download_via(
        &self,
        pinned: Option<&Arc<ProxySlot>>,
        url: &str,
        referer: Option<&str>,
        temp_dir: Option<&std::path::Path>,
        cancel: &dyn Fn() -> bool,
        on_bytes: &dyn Fn(u64, Option<u64>),
    ) -> Result<tempfile::TempPath, ScraperError> {
        let (resp, permit, route) = self.send(url, None, referer, pinned, cancel)?;
        self.download_single(url, referer, resp, permit, &route, temp_dir, cancel, on_bytes)
    }

    /// [`Self::download_to_file`]の、複数の接続で並行して取得する版。1本の接続の速さに
    /// 上限があり、しかも接続によっては本文を送ってこないことがある配信サーバー
    /// (デブリッドサービス等)向け。
    ///
    /// 本文を塊([`chunk_bytes`]。[`CHUNK_BYTES`]以上で、数は[`MAX_CHUNKS`]まで)に分け、
    /// 最大`connections`本の接続が、空いたものから順に塊を`Range`(終わりの位置も指定する)で
    /// 取得して一時ファイルの該当位置へ書き込む。[`CHUNK_STALL_TIMEOUT`]の間何も届かない
    /// 接続は、待たずに切ってその塊の続きから要求し直す。全部の接続を合わせて
    /// [`NO_PROGRESS_LIMIT`]の間まったく進まなければ諦める。サーバーが`Range`に対応して
    /// いない・全体の大きさが分からない場合は、分けずに1本で取得する([`Self::download_to_file`])。
    ///
    /// `renew`は、URLが`404`を返すようになったとき(デブリッドサービスの配信URLは、
    /// 要求の回数や時間に上限があり、使い切ると`404`になる)に、同じファイルの新しい
    /// URLを得る関数。呼び出し元のスレッドで呼ぶ。新しいURLで受信済みの位置から続きを
    /// 取得する。新しいURLで1バイトも受信できないまま再び`404`になったら諦める。
    /// `None`なら`404`の時点で失敗にする。
    ///
    /// デブリッドサービスの配信サーバー向けなので、APIの呼び出し([`Self::direct_client`])と
    /// 同じく、プロキシを一切通さずに取得する(モジュールドキュメント参照)。
    pub fn download_to_file_parallel(
        &self,
        url: &str,
        temp_dir: Option<&std::path::Path>,
        connections: usize,
        renew: Option<&dyn Fn() -> Result<String, ScraperError>>,
        cancel: &dyn Fn() -> bool,
        on_bytes: &dyn Fn(u64, Option<u64>),
    ) -> Result<tempfile::TempPath, ScraperError> {
        let slot = Arc::clone(&self.pool().direct);
        let mut url = url.to_string();
        // 先頭の1バイトだけを要求し、`206`で全体の大きさが返れば分けて取得できる。
        // 先にURLを発行してから時間が経っていると、既に使えなくなっていることがあるため、
        // `404`なら1回だけURLを取り直す。
        let mut renewed = false;
        let total = loop {
            let probe = match self.send_on(true, &url, Some((0, Some(1))), None, Some(&slot), cancel) {
                Err(ScraperError::NotFound(_)) if !renewed && renew.is_some() => {
                    url = renew.expect("renewはSome")()?;
                    renewed = true;
                    continue;
                }
                result => result?.0,
            };
            break (probe.status().as_u16() == 206 && content_range_start(&probe) == Some(0))
                .then(|| content_range_total(&probe))
                .flatten();
        };
        let Some(total) = total else {
            return self.download_via(Some(&slot), &url, None, temp_dir, cancel, on_bytes);
        };

        let file = temp_file(temp_dir)?;
        file.as_file().set_len(total).map_err(write_error)?;
        let chunk = chunk_bytes(total);
        let chunks: std::collections::VecDeque<(u64, u64)> = (0..total)
            .step_by(chunk as usize)
            .map(|start| (start, (start + chunk).min(total)))
            .collect();
        let workers = connections.clamp(1, chunks.len().max(1));
        let job = ChunkJob {
            url: Mutex::new(ChunkUrl {
                url,
                generation: 0,
                expired: false,
            }),
            renewable: renew.is_some(),
            slot: &slot,
            file: file.as_file(),
            chunks: Mutex::new(chunks),
            stop: std::sync::atomic::AtomicBool::new(false),
            received: AtomicU64::new(0),
            last_progress: Mutex::new(Instant::now()),
            failure: Mutex::new(None),
        };

        std::thread::scope(|scope| {
            let handles: Vec<_> = (0..workers)
                .map(|_| {
                    let job = &job;
                    scope.spawn(move || {
                        while let Some((start, end)) = job.next_chunk() {
                            if let Err(e) = self.download_chunk(job, start, end) {
                                job.fail(e);
                                break;
                            }
                        }
                    })
                })
                .collect();

            let mut reported = 0;
            // 前回URLを取り直した時点の受信済みバイト数(取り直した後に進んだかを見る)。
            let mut received_at_renewal = None;
            loop {
                let finished = handles.iter().all(|h| h.is_finished());
                if cancel() {
                    job.fail(ScraperError::Cancelled);
                }
                let elapsed = job
                    .last_progress
                    .lock()
                    .expect("last_progressのMutexが破損しています")
                    .elapsed();
                if elapsed >= NO_PROGRESS_LIMIT {
                    job.fail(ScraperError::Network(format!(
                        "{}: {}秒間まったく受信できなかったため中止しました",
                        job.url().0,
                        NO_PROGRESS_LIMIT.as_secs()
                    )));
                }
                let now = job.received.load(Ordering::Relaxed);
                if now > reported {
                    on_bytes(now - reported, Some(total));
                    reported = now;
                }
                if let Some(renew) = renew.filter(|_| !job.stopped() && job.expired()) {
                    let expired_url = job.url().0;
                    if received_at_renewal == Some(now) {
                        job.fail(ScraperError::NotFound(format!(
                            "404 Not Found: {expired_url}(URLを取り直しても受信できませんでした)"
                        )));
                    } else {
                        match renew() {
                            Ok(new_url) => {
                                job.set_url(new_url);
                                received_at_renewal = Some(now);
                            }
                            Err(e) => job.fail(e),
                        }
                    }
                }
                if finished {
                    break;
                }
                std::thread::sleep(PROGRESS_INTERVAL);
            }
        });

        if cancel() {
            return Err(ScraperError::Cancelled);
        }
        if let Some(e) = job.failure.into_inner().expect("failureのMutexが破損しています") {
            return Err(e);
        }
        Ok(file.into_temp_path())
    }

    /// [`Self::download_to_file_parallel`]の1つの塊(`start`バイト目から`end`バイト目の
    /// 手前まで)を取得する。止まった・切れた接続は、受信済みの位置から要求し直す。
    /// URLが`404`を返すようになったら、取り直せる場合は取り直されるのを待って続ける。
    fn download_chunk(&self, job: &ChunkJob, start: u64, end: u64) -> Result<(), ScraperError> {
        let stopped = || job.stopped();
        let mut buf = vec![0u8; 256 * 1024];
        let mut pos = start;
        // 続けて受け取った、想定外の(要求した位置からの`206`でない)成功応答の数。
        let mut unexpected = 0u32;
        loop {
            let (url, generation) = job.url();
            let sent = self.send_on(true, &url, Some((pos, Some(end))), None, Some(job.slot), &stopped);
            let (mut resp, permit, route) = match sent {
                Err(ScraperError::NotFound(_)) if job.renewable => {
                    job.wait_for_new_url(generation)?;
                    continue;
                }
                sent => sent?,
            };
            if resp.status().as_u16() != 206 || content_range_start(&resp) != Some(pos) {
                unexpected += 1;
                if unexpected > MAX_UNEXPECTED_RESPONSES {
                    return Err(ScraperError::Network(format!(
                        "{url}: 分割した区間({pos}〜{end}バイト目)を取得できませんでした(HTTP {}。{MAX_UNEXPECTED_RESPONSES}回要求し直しても変わりませんでした)",
                        resp.status()
                    )));
                }
                drop((resp, permit));
                sleep(backoff_delay(unexpected - 1), &stopped)?;
                continue;
            }
            let _permit = permit;
            loop {
                if job.stopped() {
                    return Err(ScraperError::Cancelled);
                }
                let want = buf.len().min((end - pos) as usize);
                match std::io::Read::read(&mut resp, &mut buf[..want]) {
                    Ok(0) => break,
                    Ok(n) => {
                        write_all_at(job.file, &buf[..n], pos).map_err(write_error)?;
                        self.record_bytes(&route.key, n as u64);
                        pos += n as u64;
                        unexpected = 0;
                        job.add_received(n as u64);
                        if pos >= end {
                            return Ok(());
                        }
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
                    // 止まった(`CHUNK_STALL_TIMEOUT`の間何も届かない)・切れた。
                    Err(_) => break,
                }
            }
            sleep(STALL_RECONNECT_DELAY, &stopped)?;
        }
    }

    /// 送信済みのレスポンス`resp`の本文を、1本の接続のまま一時ファイルへ書き出す
    /// ([`Self::download_to_file`]の本体)。
    #[allow(clippy::too_many_arguments)]
    fn download_single(
        &self,
        url: &str,
        referer: Option<&str>,
        resp: Response,
        permit: Permits,
        route: &Route,
        temp_dir: Option<&std::path::Path>,
        cancel: &dyn Fn() -> bool,
        on_bytes: &dyn Fn(u64, Option<u64>),
    ) -> Result<tempfile::TempPath, ScraperError> {
        let total = resp.content_length();
        let mut file = temp_file(temp_dir)?;
        self.receive(url, referer, resp, permit, route, 0, total, cancel, &mut |bytes| {
            std::io::Write::write_all(&mut file, bytes).map_err(write_error)?;
            on_bytes(bytes.len() as u64, total);
            Ok(())
        })?;
        std::io::Write::flush(&mut file).map_err(write_error)?;
        Ok(file.into_temp_path())
    }

    /// `resp`(`start`バイト目から始まる本文)を`end`バイト目の手前まで読み、少しずつ
    /// `sink`へ渡す。`end`が`None`なら本文の終わりまで読む。
    ///
    /// 受信が途中で途切れた(止まったまま30秒経った・切断された)場合は、受信済みの
    /// 位置から`Range`で続きを取り直す(デブリッドサービスの配信サーバーのように、
    /// 元のホスターから取り寄せながら中継するため途中で長く止まるサーバーがある)。
    /// 終わりの位置が分からない・続きを返せない(`206`で続きの位置から返さない)
    /// 場合は、その時点で失敗にする。続きは`route`(最初と同じプロキシ)で取り直す。
    #[allow(clippy::too_many_arguments)]
    fn receive(
        &self,
        url: &str,
        referer: Option<&str>,
        mut resp: Response,
        mut _permit: Permits,
        route: &Route,
        start: u64,
        end: Option<u64>,
        cancel: &dyn Fn() -> bool,
        sink: &mut dyn FnMut(&[u8]) -> Result<(), ScraperError>,
    ) -> Result<(), ScraperError> {
        let mut buf = vec![0u8; 256 * 1024];
        let mut pos = start;
        // 続けて進まなかった再開の回数と、前回の再開時点の位置。
        let mut resumes = 0u32;
        let mut resumed_at = start;
        loop {
            if cancel() {
                return Err(ScraperError::Cancelled);
            }
            let want = match end {
                Some(end) if pos >= end => return Ok(()),
                Some(end) => buf.len().min((end - pos) as usize),
                None => buf.len(),
            };
            let n = match std::io::Read::read(&mut resp, &mut buf[..want]) {
                Ok(0) if end.is_none() => return Ok(()),
                Ok(0) => Err(std::io::Error::from(std::io::ErrorKind::UnexpectedEof)),
                Ok(n) => Ok(n),
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => Err(e),
            };
            let n = match n {
                Ok(n) => n,
                Err(e) => {
                    let failed =
                        || ScraperError::Network(format!("{url}: 本文の受信中に失敗しました: {}", error_chain(&e)));
                    if pos > resumed_at {
                        resumes = 0;
                    }
                    if end.is_none() || resumes >= MAX_RESUMES {
                        return Err(failed());
                    }
                    // 枠を返してから待ち、続きを取り直す。
                    drop(resp);
                    _permit = Permits::default();
                    sleep(backoff_delay(resumes), cancel)?;
                    resumes += 1;
                    resumed_at = pos;
                    let (next, permit, _) = self.send(url, Some((pos, end)), referer, Some(&route.slot), cancel)?;
                    if next.status().as_u16() != 206 || content_range_start(&next) != Some(pos) {
                        return Err(failed());
                    }
                    (resp, _permit) = (next, permit);
                    continue;
                }
            };
            sink(&buf[..n])?;
            self.record_bytes(&route.key, n as u64);
            pos += n as u64;
        }
    }

    /// GETを送り、成功(2xx)したレスポンスと、そのホストの同時実行数の枠と、使った
    /// 経路(プロキシ)を返す(枠は本文を読み終えるまで呼び出し側が保持する)。429/5xx・
    /// タイムアウト・接続エラーはここでリトライする(モジュールドキュメント参照)。`range`に
    /// `(開始, 終わり)`を渡すと、開始位置から終わりの位置の手前まで(終わりが`None`
    /// なら最後まで)を`Range`で要求する。`referer`があれば`Referer`ヘッダーとして送る。
    /// `pinned`があればそのプロキシで送り、無ければ[`Self::throttle`]が選ぶ。
    fn send(
        &self,
        url: &str,
        range: Option<(u64, Option<u64>)>,
        referer: Option<&str>,
        pinned: Option<&Arc<ProxySlot>>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Response, Permits, Route), ScraperError> {
        self.send_on(false, url, range, referer, pinned, cancel)
    }

    /// [`Self::send`]の本体。`chunked`なら[`Self::download_to_file_parallel`]用に、
    /// 読み出しの待ち時間が短いクライアント(`chunk_client`)を使い、リクエスト間隔の
    /// 調整([`Self::throttle`])を省く(1つのファイルを塊に分けて取得するための要求で、
    /// 相手への負荷を抑えるための間隔を空けると、つなぎ直しが遅れるだけになるため)。
    fn send_on(
        &self,
        chunked: bool,
        url: &str,
        range: Option<(u64, Option<u64>)>,
        referer: Option<&str>,
        pinned: Option<&Arc<ProxySlot>>,
        cancel: &dyn Fn() -> bool,
    ) -> Result<(Response, Permits, Route), ScraperError> {
        let host = host_of(url)?;

        let mut attempt = 0u32;
        loop {
            let pool = self.pool();
            let route = if chunked {
                pool.routes(pinned, &host).swap_remove(0)
            } else {
                self.throttle(&pool, pinned, &host, cancel)?
            };
            // 同時実行数の枠は実際に送受信している間だけ保持し、バックオフの
            // 待機中は他のリクエストに譲る。
            let permit = self.acquire(&pool, &route, &host);
            let client = if chunked {
                &route.slot.chunk_client
            } else {
                &route.slot.client
            };
            let mut request = client.get().get(url);
            match range {
                Some((from, Some(end))) => {
                    request = request.header(reqwest::header::RANGE, format!("bytes={from}-{}", end - 1));
                }
                Some((from, None)) => request = request.header(reqwest::header::RANGE, format!("bytes={from}-")),
                None => {}
            }
            if let Some(referer) = referer {
                request = request.header(reqwest::header::REFERER, referer);
            }
            let result = request.send();
            match result {
                Ok(resp) => {
                    let status = resp.status();
                    // プロキシの認証に失敗した。そのプロキシはしばらく選ばず、他に選べるプロキシが
                    // あればそちらで送り直す。
                    if status.as_u16() == 407 {
                        route.slot.failed(true);
                        self.record(&route.key, Sent::Failed);
                        if attempt < MAX_RETRIES && pinned.is_none() && pool.slots.len() > 1 {
                            drop(permit);
                            attempt += 1;
                            continue;
                        }
                        return Err(ScraperError::Network(format!(
                            "407 Proxy Authentication Required: {url}(プロキシ{}の認証に失敗しました。ユーザー名・パスワードを確認してください)",
                            route.slot.label.as_deref().unwrap_or("")
                        )));
                    }
                    // 502/504は、プロキシが相手に届かなかったことを表すことが多いため、
                    // そのプロキシの失敗として扱う。
                    let gateway = matches!(status.as_u16(), 502 | 504);
                    if gateway {
                        route.slot.failed(false);
                        self.record(&route.key, Sent::Failed);
                    } else {
                        route.slot.succeeded();
                        let sent = if status.as_u16() == 429 {
                            Sent::RateLimited
                        } else {
                            Sent::Ok
                        };
                        self.record(&route.key, sent);
                    }
                    if status.as_u16() == 429 || status.is_server_error() {
                        let requested = retry_after(&resp);
                        if let Some(wait) = requested.filter(|wait| *wait > MAX_RETRY_AFTER) {
                            return Err(ScraperError::Network(format!(
                                "{status}: {url}(サーバーが{}秒後の再試行を求めましたが、上限の{}秒を超えるため中止しました)",
                                wait.as_secs(),
                                MAX_RETRY_AFTER.as_secs()
                            )));
                        }
                        if attempt < MAX_RETRIES {
                            drop(permit);
                            let wait = requested.unwrap_or_else(|| backoff_delay(attempt));
                            // 429(送信元のIPへの制限)と502/504(プロキシの不調)はその経路だけを
                            // 待たせ、他のプロキシからは送り続けられるようにする。それ以外の
                            // 5xx(相手サーバーの過負荷)は、どこから送ってもホスト全体を待たせる。
                            if status.as_u16() == 429 || gateway {
                                self.cool_down_route(&route.key, &host, wait);
                            } else {
                                self.cool_down_host(&host, wait);
                            }
                            attempt += 1;
                            continue;
                        }
                    }
                    if status.as_u16() == 404 {
                        return Err(ScraperError::NotFound(format!("404 Not Found: {url}")));
                    }
                    if status.as_u16() == 429 {
                        return Err(ScraperError::Network(format!(
                            "429 Too Many Requests: {url}(リトライ{MAX_RETRIES}回を使い切りました。同時実行数やリクエスト間隔を見直してください)"
                        )));
                    }
                    let resp = resp
                        .error_for_status()
                        .map_err(|e| ScraperError::Network(e.to_string()))?;
                    return Ok((resp, permit, route));
                }
                Err(e) => {
                    route.slot.failed(false);
                    self.record(&route.key, Sent::Failed);
                    let retryable = e.is_timeout() || e.is_connect();
                    if retryable && attempt < MAX_RETRIES {
                        drop(permit);
                        self.cool_down_route(&route.key, &host, backoff_delay(attempt));
                        attempt += 1;
                        continue;
                    }
                    return Err(ScraperError::Network(e.to_string()));
                }
            }
        }
    }
}

/// [`Fetcher::download_to_file_parallel`]で、各接続(スレッド)が共有する状態。
struct ChunkJob<'a> {
    /// 取得に使うURL(取り直したら差し替える)。
    url: Mutex<ChunkUrl>,
    /// URLを取り直せるか(`404`になったとき、取り直されるのを待つか、失敗にするか)。
    renewable: bool,
    /// 全部の塊を取得するプロキシ。
    slot: &'a Arc<ProxySlot>,
    file: &'a std::fs::File,
    /// まだ誰も取りに行っていない塊(`(開始, 終わり)`)。
    chunks: Mutex<std::collections::VecDeque<(u64, u64)>>,
    /// 中断・失敗したら`true`にし、全部の接続を止める。
    stop: std::sync::atomic::AtomicBool,
    /// 全部の接続を合わせた受信済みバイト数。
    received: AtomicU64,
    /// 最後にどれかの接続が受信した時刻。
    last_progress: Mutex<Instant>,
    /// 最初に起きた失敗(中断より後の失敗は記録しない)。
    failure: Mutex<Option<ScraperError>>,
}

/// [`ChunkJob`]が使っているURL。
struct ChunkUrl {
    url: String,
    /// 取り直した回数(どのURLが`404`になったのかを区別するため)。
    generation: u64,
    /// 今のURLが`404`を返した(取り直しが必要)。
    expired: bool,
}

impl ChunkJob<'_> {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn lock_url(&self) -> std::sync::MutexGuard<'_, ChunkUrl> {
        self.url.lock().expect("urlのMutexが破損しています")
    }

    /// 今のURLと、その世代。
    fn url(&self) -> (String, u64) {
        let url = self.lock_url();
        (url.url.clone(), url.generation)
    }

    /// 取り直しが必要か。
    fn expired(&self) -> bool {
        self.lock_url().expired
    }

    /// 取り直したURLに差し替える。
    fn set_url(&self, new_url: String) {
        let mut url = self.lock_url();
        url.url = new_url;
        url.generation += 1;
        url.expired = false;
    }

    /// 世代`generation`のURLが`404`を返したことを知らせ、URLが取り直されるのを待つ
    /// (既に取り直されていれば、すぐ戻る)。取り直しは[`Fetcher::download_to_file_parallel`]の
    /// 呼び出し元のスレッドが行う。
    fn wait_for_new_url(&self, generation: u64) -> Result<(), ScraperError> {
        {
            let mut url = self.lock_url();
            if url.generation != generation {
                return Ok(());
            }
            url.expired = true;
        }
        loop {
            if self.stopped() {
                return Err(ScraperError::Cancelled);
            }
            if self.lock_url().generation != generation {
                return Ok(());
            }
            std::thread::sleep(CANCEL_POLL);
        }
    }

    fn next_chunk(&self) -> Option<(u64, u64)> {
        if self.stopped() {
            return None;
        }
        self.chunks.lock().expect("chunksのMutexが破損しています").pop_front()
    }

    fn add_received(&self, bytes: u64) {
        self.received.fetch_add(bytes, Ordering::Relaxed);
        *self.last_progress.lock().expect("last_progressのMutexが破損しています") = Instant::now();
    }

    /// 全部の接続を止める。最初の失敗だけを記録する(他の接続が止められたことによる
    /// `Cancelled`で、元の失敗を上書きしないため)。
    fn fail(&self, error: ScraperError) {
        let mut failure = self.failure.lock().expect("failureのMutexが破損しています");
        if failure.is_none() && !(self.stopped() && matches!(error, ScraperError::Cancelled)) {
            *failure = Some(error);
        }
        self.stop.store(true, Ordering::Relaxed);
    }
}

/// `wait`だけ待つ。`cancel`を[`CANCEL_POLL`]ごとに確認し、`true`なら[`ScraperError::Cancelled`]。
fn sleep(wait: Duration, cancel: &dyn Fn() -> bool) -> Result<(), ScraperError> {
    let end = Instant::now() + wait;
    loop {
        if cancel() {
            return Err(ScraperError::Cancelled);
        }
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(());
        }
        std::thread::sleep(left.min(CANCEL_POLL));
    }
}

/// `Retry-After` レスポンスヘッダを解釈する。
fn retry_after(resp: &Response) -> Option<Duration> {
    let value = resp.headers().get(reqwest::header::RETRY_AFTER)?.to_str().ok()?;
    parse_retry_after(value, SystemTime::now())
}

/// `Retry-After`の値(秒数、またはHTTP日付)を、`now`からの待ち時間にする。
/// 過去の日付は待ち時間0。解釈できなければ`None`。
fn parse_retry_after(value: &str, now: SystemTime) -> Option<Duration> {
    let value = value.trim();
    if let Ok(seconds) = value.parse::<u64>() {
        return Some(Duration::from_secs(seconds));
    }
    let at = httpdate::parse_http_date(value).ok()?;
    Some(at.duration_since(now).unwrap_or(Duration::ZERO))
}

/// `Content-Range: bytes <start>-<end>/<total>`の`<start>`。
fn content_range_start(resp: &Response) -> Option<u64> {
    let value = resp.headers().get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    value
        .trim()
        .strip_prefix("bytes ")?
        .split('-')
        .next()?
        .trim()
        .parse()
        .ok()
}

/// `Content-Range: bytes <start>-<end>/<total>`の`<total>`(`*`なら`None`)。
fn content_range_total(resp: &Response) -> Option<u64> {
    let value = resp.headers().get(reqwest::header::CONTENT_RANGE)?.to_str().ok()?;
    value.trim().rsplit('/').next()?.trim().parse().ok()
}

fn write_error(e: std::io::Error) -> ScraperError {
    ScraperError::Network(format!("一時ファイルへの書き出しに失敗しました: {e}"))
}

fn temp_file(dir: Option<&std::path::Path>) -> Result<tempfile::NamedTempFile, ScraperError> {
    match dir {
        Some(dir) => tempfile::NamedTempFile::new_in(dir),
        None => tempfile::NamedTempFile::new(),
    }
    .map_err(write_error)
}

/// `file`の`offset`バイト目から`bytes`を書き込む(ファイルの読み書き位置を共有せず、
/// 複数のスレッドから同じファイルの別の位置へ同時に書けるようにする)。
#[cfg(unix)]
fn write_all_at(file: &std::fs::File, bytes: &[u8], offset: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn write_all_at(file: &std::fs::File, mut bytes: &[u8], mut offset: u64) -> std::io::Result<()> {
    while !bytes.is_empty() {
        match std::os::windows::fs::FileExt::seek_write(file, bytes, offset) {
            Ok(0) => return Err(std::io::Error::from(std::io::ErrorKind::WriteZero)),
            Ok(n) => {
                bytes = &bytes[n..];
                offset += n as u64;
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// エラーとその原因をつなげた文字列(`reqwest`の本文の受信エラーは
/// 「error decoding response body」としか表示されず、タイムアウトか切断かが
/// 原因の側にしか書かれていないため)。
fn error_chain(e: &dyn std::error::Error) -> String {
    let mut message = e.to_string();
    let mut source = e.source();
    while let Some(cause) = source {
        let cause_message = cause.to_string();
        if !message.contains(&cause_message) {
            message.push_str(": ");
            message.push_str(&cause_message);
        }
        source = cause.source();
    }
    message
}

/// 外部のRNGクレートを追加せずに済むよう、現在時刻のサブ秒部分を使った簡易
/// ジッター(ミリ秒、`0..max`)。再試行の同期(サンダリングハード)を緩和できれば
/// 十分なので、暗号論的な乱数性は不要。
fn jitter_millis(max: u64) -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| u64::from(d.subsec_nanos()) % max)
        .unwrap_or(0)
}

fn backoff_delay(attempt: u32) -> Duration {
    let multiplier = 2u32.saturating_pow(attempt);
    let exp = BASE_BACKOFF.saturating_mul(multiplier);
    (exp + Duration::from_millis(jitter_millis(250))).min(MAX_BACKOFF)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicUsize};

    /// プロキシを選んで`host`へのリクエスト間隔を空ける(テスト用)。
    fn throttle(fetcher: &Fetcher, host: &str) -> Route {
        fetcher.throttle(&fetcher.pool(), None, host, &|| false).unwrap()
    }

    fn vec_of(url: String) -> Vec<String> {
        vec![url]
    }

    #[test]
    fn throttle_serializes_same_host_but_not_different_hosts() {
        let fetcher = Fetcher::new(DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(50);

        let start = Instant::now();
        throttle(&fetcher, "a.example");
        throttle(&fetcher, "b.example");
        assert!(
            start.elapsed() < Duration::from_millis(50),
            "異なるホストは互いに待たせない"
        );

        let start = Instant::now();
        throttle(&fetcher, "a.example");
        throttle(&fetcher, "a.example");
        assert!(
            start.elapsed() >= Duration::from_millis(50),
            "同じホストは最小間隔だけ待たされる"
        );

        // 動的に変更した間隔が即座に反映される。
        fetcher.set_min_interval_ms(200);
        let start = Instant::now();
        throttle(&fetcher, "c.example");
        throttle(&fetcher, "c.example");
        assert!(start.elapsed() >= Duration::from_millis(200));
    }

    #[test]
    fn domain_rules_override_the_global_interval_for_matching_hosts() {
        let fetcher = Fetcher::new(DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let rule = |pattern: &str, min_interval_ms, concurrency| DomainRule {
            pattern: pattern.to_string(),
            min_interval_ms,
            concurrency,
        };
        fetcher
            .set_domain_rules(&[
                rule("Slow.example", Some(150), None),
                rule("fast.example", None, Some(2)),
            ])
            .unwrap();

        let start = Instant::now();
        throttle(&fetcher, "fast.example");
        throttle(&fetcher, "fast.example");
        assert!(
            start.elapsed() < Duration::from_millis(100),
            "間隔の指定が無いホストは全体の設定に従う"
        );
        assert_eq!(fetcher.limits.limit_for("fast.example"), Some(2));

        let start = Instant::now();
        throttle(&fetcher, "cdn.slow.example");
        throttle(&fetcher, "cdn.slow.example");
        assert!(start.elapsed() >= Duration::from_millis(150));

        // 不正なルールがあれば何も変えない。
        assert!(
            fetcher
                .set_domain_rules(&[rule("slow.example", None, Some(0))])
                .is_err()
        );
        assert_eq!(fetcher.min_interval("slow.example"), Duration::from_millis(150));

        fetcher.set_domain_rules(&[]).unwrap();
        assert_eq!(fetcher.min_interval("slow.example"), Duration::ZERO);
        assert_eq!(fetcher.limits.limit_for("fast.example"), None);
    }

    /// 127.0.0.1上の簡易サーバーに、同時に最大何接続が張られたかを数えさせ、
    /// ドメイン別セマフォが実際のリクエストの並列度を制限することを確認する。
    #[test]
    fn domain_limit_caps_in_flight_requests() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let in_flight = Arc::new(AtomicUsize::new(0));
        let peak = Arc::new(AtomicUsize::new(0));
        {
            let (in_flight, peak) = (Arc::clone(&in_flight), Arc::clone(&peak));
            std::thread::spawn(move || {
                for stream in listener.incoming() {
                    let (in_flight, peak) = (Arc::clone(&in_flight), Arc::clone(&peak));
                    std::thread::spawn(move || {
                        let mut stream = stream.unwrap();
                        let mut buf = [0u8; 1024];
                        let _ = stream.read(&mut buf);
                        let now = in_flight.fetch_add(1, Ordering::SeqCst) + 1;
                        peak.fetch_max(now, Ordering::SeqCst);
                        std::thread::sleep(Duration::from_millis(60));
                        in_flight.fetch_sub(1, Ordering::SeqCst);
                        let _ =
                            stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok");
                    });
                }
            });
        }

        let fetcher = Fetcher::new(DomainLimits::parse("127.0.0.1=2").unwrap()).unwrap();
        fetcher.set_min_interval_ms(0);
        let handles: Vec<_> = (0..6)
            .map(|_| {
                let fetcher = Arc::clone(&fetcher);
                std::thread::spawn(move || {
                    fetcher
                        .get_bytes(&format!("http://127.0.0.1:{port}/"), &|| false)
                        .unwrap()
                })
            })
            .collect();
        for h in handles {
            assert_eq!(h.join().unwrap(), b"ok");
        }
        assert_eq!(peak.load(Ordering::SeqCst), 2);
    }

    #[test]
    fn not_found_is_reported_distinctly() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut buf = [0u8; 1024];
            let _ = stream.read(&mut buf);
            let _ = stream.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
        });
        let fetcher = Fetcher::new(DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let err = fetcher
            .get_bytes(&format!("http://127.0.0.1:{port}/x"), &|| false)
            .unwrap_err();
        assert!(matches!(err, ScraperError::NotFound(_)));
    }

    // ---- 429/リトライ・プロキシ ----

    /// 接続ごとに`responses`を順に返す(尽きたら最後を繰り返す)簡易サーバー。
    /// 到着時刻とリクエスト行を記録する。
    struct TestServer {
        port: u16,
        arrivals: Arc<Mutex<Vec<Instant>>>,
        requests: Arc<Mutex<Vec<String>>>,
        /// リクエストごとの`Range`ヘッダーの値。
        ranges: Arc<Mutex<Vec<Option<String>>>>,
        /// リクエストごとの`Referer`ヘッダーの値。
        referers: Arc<Mutex<Vec<Option<String>>>>,
    }

    fn serve(responses: Vec<String>) -> TestServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let arrivals = Arc::new(Mutex::new(Vec::new()));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let ranges = Arc::new(Mutex::new(Vec::new()));
        let referers = Arc::new(Mutex::new(Vec::new()));
        let count = Arc::new(AtomicUsize::new(0));
        let (arr, req, rng, rfr) = (
            Arc::clone(&arrivals),
            Arc::clone(&requests),
            Arc::clone(&ranges),
            Arc::clone(&referers),
        );
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (arr, req, rng, rfr, count) = (
                    Arc::clone(&arr),
                    Arc::clone(&req),
                    Arc::clone(&rng),
                    Arc::clone(&rfr),
                    Arc::clone(&count),
                );
                let responses = responses.clone();
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let index = count.fetch_add(1, Ordering::SeqCst);
                    arr.lock().unwrap().push(Instant::now());
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let line = head.lines().next().unwrap_or("").to_string();
                    req.lock().unwrap().push(line);
                    let header = |wanted: &str| {
                        head.lines().find_map(|l| {
                            let (name, value) = l.split_once(':')?;
                            name.eq_ignore_ascii_case(wanted).then(|| value.trim().to_string())
                        })
                    };
                    rng.lock().unwrap().push(header("range"));
                    rfr.lock().unwrap().push(header("referer"));
                    let _ = stream.write_all(responses[index.min(responses.len() - 1)].as_bytes());
                });
            }
        });
        TestServer {
            port,
            arrivals,
            requests,
            ranges,
            referers,
        }
    }

    fn ok() -> String {
        "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".into()
    }

    fn too_many_requests(retry_after: &str) -> String {
        format!(
            "HTTP/1.1 429 Too Many Requests\r\nRetry-After: {retry_after}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    /// スロットルを切った`Fetcher`(プロキシ指定なし)。
    fn fetcher() -> Arc<Fetcher> {
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        fetcher.set_min_interval_ms(0);
        fetcher
    }

    fn url(server: &TestServer) -> String {
        format!("http://127.0.0.1:{}/x", server.port)
    }

    #[test]
    fn retry_after_accepts_seconds_and_http_dates() {
        let now = UNIX_EPOCH + Duration::from_secs(1_000_000_000);
        assert_eq!(parse_retry_after("7", now), Some(Duration::from_secs(7)));
        assert_eq!(parse_retry_after(" 7 ", now), Some(Duration::from_secs(7)));
        let in_30s = httpdate::fmt_http_date(now + Duration::from_secs(30));
        assert_eq!(parse_retry_after(&in_30s, now), Some(Duration::from_secs(30)));
        let past = httpdate::fmt_http_date(now - Duration::from_secs(5));
        assert_eq!(
            parse_retry_after(&past, now),
            Some(Duration::ZERO),
            "過去の日付は待たない"
        );
        assert_eq!(parse_retry_after("soon", now), None);
        assert_eq!(parse_retry_after("-1", now), None);
    }

    #[test]
    fn a_429_is_retried_after_the_requested_wait() {
        let server = serve(vec![too_many_requests("1"), ok()]);
        assert_eq!(fetcher().get_bytes(&url(&server), &|| false).unwrap(), b"ok");
        let arrivals = server.arrivals.lock().unwrap();
        assert_eq!(arrivals.len(), 2);
        assert!(
            arrivals[1] - arrivals[0] >= Duration::from_millis(900),
            "Retry-Afterの1秒を待つ"
        );
    }

    fn body(content: &str) -> String {
        format!(
            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{content}",
            content.len()
        )
    }

    #[test]
    fn download_to_file_with_referer_sends_the_referer_header() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-referer-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = serve(vec![body("image")]);

        let path = fetcher()
            .download_to_file_with_referer(
                &url(&server),
                Some("https://images.example/"),
                Some(&dir),
                &|| false,
                &|_, _| {},
            )
            .unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"image");
        assert_eq!(
            *server.referers.lock().unwrap(),
            vec![Some("https://images.example/".to_string())]
        );

        let server = serve(vec![body("image")]);
        fetcher()
            .download_to_file(&url(&server), Some(&dir), &|| false, &|_, _| {})
            .unwrap();
        assert_eq!(*server.referers.lock().unwrap(), vec![None], "指定しなければ送らない");
        drop(path);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn download_to_file_streams_the_body_into_a_temp_file_after_retries() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-dl-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = serve(vec![too_many_requests("0"), body("video body")]);
        let received = AtomicU64::new(0);

        let path = fetcher()
            .download_to_file(&url(&server), Some(&dir), &|| false, &|n, total| {
                assert_eq!(total, Some(10), "Content-Lengthが全体の長さとして渡ること");
                received.fetch_add(n, Ordering::Relaxed);
            })
            .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"video body");
        assert!(path.starts_with(&dir), "指定したフォルダに一時ファイルを作ること");
        assert_eq!(received.load(Ordering::Relaxed), 10, "受信したバイト数を報告すること");
        let kept = path.to_path_buf();
        drop(path);
        assert!(!kept.exists(), "破棄されたら一時ファイルは消えること");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_resumes_a_cut_off_body_from_where_it_stopped() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-resume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 1回目は10バイトのうち4バイトで切れ、2回目は続き(4バイト目以降)を返す。
        let server = serve(vec![
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nAccept-Ranges: bytes\r\nConnection: close\r\n\r\nvide".into(),
            "HTTP/1.1 206 Partial Content\r\nContent-Length: 6\r\nContent-Range: bytes 4-9/10\r\nConnection: close\r\n\r\no body"
                .into(),
        ]);
        let received = AtomicU64::new(0);

        let path = fetcher()
            .download_to_file(&url(&server), Some(&dir), &|| false, &|n, total| {
                assert_eq!(total, Some(10), "続きの取得中も全体の長さを渡すこと");
                received.fetch_add(n, Ordering::Relaxed);
            })
            .unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), b"video body");
        assert_eq!(received.load(Ordering::Relaxed), 10);
        assert_eq!(
            *server.ranges.lock().unwrap(),
            vec![None, Some("bytes=4-9".to_string())]
        );
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_fails_when_the_server_cannot_resume() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-noresume-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 続きを要求しても最初から(200で)返すサーバー。
        let cut = "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nvide".to_string();
        let server = serve(vec![cut]);

        let result = fetcher().download_to_file(&url(&server), Some(&dir), &|| false, &|_, _| {});
        let Err(ScraperError::Network(message)) = result else {
            panic!("{result:?}");
        };
        assert!(message.contains("本文の受信中に失敗しました"), "{message}");
        assert_eq!(server.requests.lock().unwrap().len(), 2, "続きを1回だけ要求すること");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "途中のファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// [`serve_ranges`]の振る舞い。位置はすべて、要求された`Range`の開始位置。
    #[derive(Default, Clone)]
    struct RangeBehavior {
        /// `Range`に対応せず、常に全体を`200`で返す。
        no_ranges: bool,
        /// この位置への最初の要求だけ、半分を返したところで接続を切る。
        cut: Vec<u64>,
        /// この位置への最初の要求だけ、応答の先頭だけ返して本文を送らない。
        stall: Vec<u64>,
        /// この位置への要求には、何度でも本文を送らない。
        stall_always: Option<u64>,
        /// この位置への要求には`403`を返す。
        refuse: Option<u64>,
        /// この位置への最初の要求だけ、`204 No Content`を返す。
        no_content: Vec<u64>,
        /// 同じパスへこの回数だけ要求を受けたら、以後そのパスには`404`を返す
        /// (デブリッドサービスの配信URLの、使える回数の上限)。
        expire_after: Option<usize>,
        /// このパスへの要求には、最初から`404`を返す(発行から時間が経って使えなくなったURL)。
        gone: Vec<String>,
        /// パスごとの、受けた要求の数。
        requests_per_path: std::collections::HashMap<String, usize>,
    }

    /// `Range`に従って`body`の一部を返す簡易サーバー。受け取った`Range`を記録する。
    fn serve_ranges(body: &'static [u8], behavior: RangeBehavior) -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let behavior = Arc::new(Mutex::new(behavior));
        let record = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let (record, behavior) = (Arc::clone(&record), Arc::clone(&behavior));
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let head = String::from_utf8_lossy(&buf[..n]).to_string();
                    let range = head.lines().find_map(|l| {
                        let (name, value) = l.split_once(':')?;
                        name.eq_ignore_ascii_case("range").then(|| value.trim().to_string())
                    });
                    record.lock().unwrap().push(range.clone().unwrap_or_default());
                    let total = body.len() as u64;
                    let mut behavior = behavior.lock().unwrap();
                    let path = head.split_whitespace().nth(1).unwrap_or_default().to_string();
                    let gone = behavior.gone.contains(&path);
                    let count = behavior.requests_per_path.entry(path).or_default();
                    *count += 1;
                    let count = *count;
                    if gone || behavior.expire_after.is_some_and(|limit| count > limit) {
                        let _ = stream
                            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let parsed = range.as_deref().filter(|_| !behavior.no_ranges).and_then(|r| {
                        let (from, to) = r.strip_prefix("bytes=")?.split_once('-')?;
                        let from: u64 = from.parse().ok()?;
                        let to: u64 = if to.is_empty() { total - 1 } else { to.parse().ok()? };
                        Some((from, to))
                    });
                    let (status, from, to) = match parsed {
                        Some((from, to)) => ("206 Partial Content", from, to),
                        None => ("200 OK", 0, total - 1),
                    };
                    if parsed.is_some() && behavior.refuse == Some(from) {
                        let _ = stream
                            .write_all(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let take =
                        |list: &mut Vec<u64>| list.iter().position(|p| *p == from).map(|i| list.remove(i)).is_some();
                    if parsed.is_some() && take(&mut behavior.no_content) {
                        let _ = stream.write_all(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n");
                        return;
                    }
                    let cut = take(&mut behavior.cut);
                    let stall = take(&mut behavior.stall) || behavior.stall_always == Some(from);
                    drop(behavior);
                    let slice = &body[from as usize..=to as usize];
                    let mut response = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nAccept-Ranges: bytes\r\nConnection: close\r\n",
                        slice.len()
                    );
                    if parsed.is_some() {
                        response.push_str(&format!("Content-Range: bytes {from}-{to}/{total}\r\n"));
                    }
                    response.push_str("\r\n");
                    let _ = stream.write_all(response.as_bytes());
                    if stall {
                        std::thread::sleep(Duration::from_secs(5));
                        return;
                    }
                    let _ = stream.write_all(if cut { &slice[..slice.len() / 2] } else { slice });
                });
            }
        });
        (port, seen)
    }

    const PARALLEL_BODY: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyzABCD";

    fn download_parallel(port: u16, dir: &std::path::Path) -> (Result<tempfile::TempPath, ScraperError>, u64) {
        let received = AtomicU64::new(0);
        let result = fetcher().download_to_file_parallel(
            &format!("http://127.0.0.1:{port}/x"),
            Some(dir),
            4,
            None,
            &|| false,
            &|n, total| {
                assert_eq!(total, Some(40));
                received.fetch_add(n, Ordering::Relaxed);
            },
        );
        (result, received.load(Ordering::Relaxed))
    }

    fn sorted(seen: &Mutex<Vec<String>>) -> Vec<String> {
        let mut seen = seen.lock().unwrap().clone();
        seen.sort();
        seen
    }

    #[test]
    fn download_to_file_parallel_fetches_chunks_at_once_and_joins_them_in_order() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 16バイト目からの塊は途中で切れ、続きから取り直す。
        let behavior = RangeBehavior {
            cut: vec![16],
            ..Default::default()
        };
        let (port, seen) = serve_ranges(PARALLEL_BODY, behavior);

        let (path, received) = download_parallel(port, &dir);

        let path = path.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert_eq!(received, 40, "受信したバイト数の合計を報告すること");
        assert_eq!(
            sorted(&seen),
            vec![
                "bytes=0-0",
                "bytes=0-7",
                "bytes=16-23",
                "bytes=20-23",
                "bytes=24-31",
                "bytes=32-39",
                "bytes=8-15"
            ],
            "大きさを確かめたあと、塊ごとに終わりも指定して要求し、切れた塊は続きから要求すること"
        );
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_reconnects_a_connection_that_sends_nothing() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-stall-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 8バイト目からの塊の最初の要求は、応答の先頭だけ返して本文を送らない。
        let behavior = RangeBehavior {
            stall: vec![8],
            ..Default::default()
        };
        let (port, seen) = serve_ranges(PARALLEL_BODY, behavior);

        let started = Instant::now();
        let (path, _) = download_parallel(port, &dir);

        let path = path.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert!(
            started.elapsed() < Duration::from_secs(4),
            "本文を送ってこない接続を待ち続けず、つなぎ直すこと: {:?}",
            started.elapsed()
        );
        assert_eq!(seen.lock().unwrap().iter().filter(|r| *r == "bytes=8-15").count(), 2);
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_asks_again_after_a_temporary_no_content_reply() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-204-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 最後の塊への最初の要求には、データではなく`204 No Content`が返る。
        let behavior = RangeBehavior {
            no_content: vec![32],
            ..Default::default()
        };
        let (port, seen) = serve_ranges(PARALLEL_BODY, behavior);

        let (path, received) = download_parallel(port, &dir);

        let path = path.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert_eq!(received, 40);
        assert_eq!(seen.lock().unwrap().iter().filter(|r| *r == "bytes=32-39").count(), 2);
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_gives_up_when_nothing_arrives_for_a_while() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-dead-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let behavior = RangeBehavior {
            stall_always: Some(8),
            ..Default::default()
        };
        let (port, _) = serve_ranges(PARALLEL_BODY, behavior);

        let (result, _) = download_parallel(port, &dir);

        assert!(
            matches!(&result, Err(ScraperError::Network(m)) if m.contains("まったく受信できなかった")),
            "{result:?}"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "途中のファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn chunks_grow_so_that_a_large_file_needs_few_requests() {
        assert_eq!(chunk_bytes(1), CHUNK_BYTES);
        assert_eq!(chunk_bytes(CHUNK_BYTES * MAX_CHUNKS), CHUNK_BYTES);
        let total = CHUNK_BYTES * MAX_CHUNKS * 10 + 1;
        let chunk = chunk_bytes(total);
        assert!(chunk > CHUNK_BYTES);
        assert!(total.div_ceil(chunk) <= MAX_CHUNKS, "塊の数が上限を超えないこと");
    }

    /// `/x`は`expire_after`回で使えなくなり、`renew`は呼ばれるたびに`/r1`・`/r2`…を返す。
    fn download_parallel_renewing(
        port: u16,
        dir: &std::path::Path,
        renewals: &AtomicU64,
    ) -> Result<tempfile::TempPath, ScraperError> {
        let renew = || {
            let n = renewals.fetch_add(1, Ordering::Relaxed) + 1;
            Ok(format!("http://127.0.0.1:{port}/r{n}"))
        };
        fetcher().download_to_file_parallel(
            &format!("http://127.0.0.1:{port}/x"),
            Some(dir),
            4,
            Some(&renew),
            &|| false,
            &|_, _| {},
        )
    }

    #[test]
    fn download_to_file_parallel_renews_a_url_that_stops_working_and_continues() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-renew-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // 大きさの確認と塊2つ分で使えなくなる(全体は塊5つ)。
        let behavior = RangeBehavior {
            expire_after: Some(3),
            ..Default::default()
        };
        let (port, _) = serve_ranges(PARALLEL_BODY, behavior);
        let renewals = AtomicU64::new(0);

        let path = download_parallel_renewing(port, &dir, &renewals).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert_eq!(
            renewals.load(Ordering::Relaxed),
            1,
            "使えなくなったときに1回だけ取り直すこと"
        );
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_gives_up_when_a_renewed_url_does_not_work_either() {
        let dir = std::env::temp_dir().join(format!(
            "fetchtrove-test-http-parallel-renew-fail-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        // `/x`は途中で使えなくなり、取り直したURLは最初から使えない。
        let behavior = RangeBehavior {
            expire_after: Some(3),
            gone: (1..=10).map(|n| format!("/r{n}")).collect(),
            ..Default::default()
        };
        let (port, _) = serve_ranges(PARALLEL_BODY, behavior);
        let renewals = AtomicU64::new(0);

        let started = Instant::now();
        let result = download_parallel_renewing(port, &dir, &renewals);

        assert!(matches!(&result, Err(ScraperError::NotFound(_))), "{result:?}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "取り直し続けないこと: {:?}",
            started.elapsed()
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "途中のファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_renews_a_url_that_expired_before_starting() {
        let dir = std::env::temp_dir().join(format!(
            "fetchtrove-test-http-parallel-renew-probe-{}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).unwrap();
        let behavior = RangeBehavior {
            gone: vec!["/x".into()],
            ..Default::default()
        };
        let (port, _) = serve_ranges(PARALLEL_BODY, behavior);
        let renewals = AtomicU64::new(0);

        let path = download_parallel_renewing(port, &dir, &renewals).unwrap();

        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert_eq!(
            renewals.load(Ordering::Relaxed),
            1,
            "大きさの確認で404なら取り直して始めること"
        );
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_falls_back_to_one_connection_without_range_support() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-fallback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let behavior = RangeBehavior {
            no_ranges: true,
            ..Default::default()
        };
        let (port, seen) = serve_ranges(PARALLEL_BODY, behavior);

        let (path, _) = download_parallel(port, &dir);

        let path = path.unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), PARALLEL_BODY);
        assert_eq!(
            sorted(&seen),
            vec!["", "bytes=0-0"],
            "大きさを確かめたあと、分けずに1回で取得すること"
        );
        drop(path);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_parallel_fails_as_a_whole_when_a_chunk_is_refused() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-parallel-fail-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let behavior = RangeBehavior {
            refuse: Some(16),
            ..Default::default()
        };
        let (port, _) = serve_ranges(PARALLEL_BODY, behavior);

        let (result, _) = download_parallel(port, &dir);

        assert!(
            matches!(&result, Err(ScraperError::Network(m)) if m.contains("403")),
            "打ち切られた他の接続ではなく、断られた塊のエラーを返すこと: {result:?}"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "途中のファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_reports_404_as_not_found_without_leaving_files() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-404-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = serve(vec![
            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
        ]);

        let result = fetcher().download_to_file(&url(&server), Some(&dir), &|| false, &|_, _| {});
        assert!(matches!(result, Err(ScraperError::NotFound(_))), "{result:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn download_to_file_stops_when_cancelled_and_removes_the_partial_file() {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-cancel-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let server = serve(vec![body("partial")]);
        // 送信までは通し、本文の読み出しに入った時点で中断させる。
        let calls = AtomicUsize::new(0);
        let cancel = || calls.fetch_add(1, Ordering::Relaxed) >= 1;

        let result = fetcher().download_to_file(&url(&server), Some(&dir), &cancel, &|_, _| {});
        assert!(matches!(result, Err(ScraperError::Cancelled)), "{result:?}");
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "途中のファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn a_429_makes_other_threads_wait_for_the_same_host_too() {
        let server = serve(vec![too_many_requests("1"), ok()]);
        let fetcher = fetcher();
        let target = url(&server);
        let first = {
            let (fetcher, target) = (Arc::clone(&fetcher), target.clone());
            std::thread::spawn(move || fetcher.get_bytes(&target, &|| false).unwrap())
        };
        // 1つ目が429を受けたあとに、別のスレッドが同じホストへ要求する。
        std::thread::sleep(Duration::from_millis(250));
        assert_eq!(fetcher.get_bytes(&target, &|| false).unwrap(), b"ok");
        assert_eq!(first.join().unwrap(), b"ok");

        // 2つ目のスレッドの最初の要求も、クールダウンが明けるまで送られない
        // (無ければ250ms後に届いて、2番目の到着になる)。
        let arrivals = server.arrivals.lock().unwrap();
        assert_eq!(arrivals.len(), 3);
        assert!(
            arrivals[1] - arrivals[0] >= Duration::from_millis(900),
            "{:?}",
            arrivals[1] - arrivals[0]
        );
        assert!(arrivals[2] - arrivals[0] >= Duration::from_millis(900));
    }

    #[test]
    fn a_retry_after_beyond_the_cap_gives_up_without_retrying() {
        let server = serve(vec![too_many_requests("3600"), ok()]);
        let start = Instant::now();
        let err = fetcher().get_bytes(&url(&server), &|| false).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(1));
        assert_eq!(server.arrivals.lock().unwrap().len(), 1, "リトライしない");
        match err {
            ScraperError::Network(message) => assert!(message.contains("429") && message.contains("上限"), "{message}"),
            other => panic!("Networkのはず: {other:?}"),
        }
    }

    #[test]
    fn waiting_for_a_retry_can_be_cancelled() {
        let server = serve(vec![too_many_requests("60"), ok()]);
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            let cancelled = Arc::clone(&cancelled);
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(300));
                cancelled.store(true, Ordering::SeqCst);
            });
        }
        let start = Instant::now();
        let err = fetcher()
            .get_bytes(&url(&server), &|| cancelled.load(Ordering::SeqCst))
            .unwrap_err();
        assert_eq!(err, ScraperError::Cancelled);
        assert!(start.elapsed() < Duration::from_secs(3), "60秒待たずに打ち切る");
    }

    #[test]
    fn an_explicit_proxy_carries_http_requests() {
        let proxy = serve(vec![ok()]);
        let proxy_url = format!("http://127.0.0.1:{}", proxy.port);
        let options = HttpOptions {
            proxies: vec_of(proxy_url.clone()),
            no_proxy: None,
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);
        assert_eq!(fetcher.proxy(), Some(proxy_url.clone()));

        // 名前解決できないホストでも、プロキシが応答すれば取得できる(=プロキシ経由)。
        assert_eq!(fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap(), b"ok");
        assert_eq!(
            *proxy.requests.lock().unwrap(),
            vec!["GET http://example.invalid/x HTTP/1.1"]
        );
    }

    #[test]
    fn hosts_in_no_proxy_bypass_the_proxy() {
        let proxy = serve(vec![ok()]);
        let direct = serve(vec![ok()]);
        let options = HttpOptions {
            proxies: vec_of(format!("http://127.0.0.1:{}", proxy.port)),
            no_proxy: Some("127.0.0.1".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);
        assert_eq!(fetcher.get_bytes(&url(&direct), &|| false).unwrap(), b"ok");
        assert_eq!(direct.requests.lock().unwrap().len(), 1);
        assert!(
            proxy.requests.lock().unwrap().is_empty(),
            "NO_PROXYのホストはプロキシを通らない"
        );
    }

    #[test]
    fn proxy_credentials_are_hidden_and_a_bad_proxy_url_is_rejected_at_startup() {
        assert_eq!(
            redact_proxy("http://user:secret@proxy.example:8080/path"),
            "http://proxy.example:8080"
        );

        let options = HttpOptions {
            proxies: vec_of("http://user:secret@proxy.example:8080".into()),
            no_proxy: None,
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        assert_eq!(fetcher.proxy().as_deref(), Some("http://proxy.example:8080"));

        let options = HttpOptions {
            proxies: vec_of("not a url".into()),
            no_proxy: None,
            ..HttpOptions::default()
        };
        let err = Fetcher::with_options(DomainLimits::unlimited(), options)
            .err()
            .expect("不正なURLはエラー");
        assert!(err.to_string().contains("プロキシのURLが不正です"), "{err}");
    }

    /// SOCKS5の最小限のサーバー(認証なし・ドメイン名指定のCONNECTのみ)。要求されたホストを
    /// 記録し、その後は`ok()`のHTTP応答を返す。
    fn serve_socks5() -> (u16, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let targets = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&targets);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut head = [0u8; 2];
                stream.read_exact(&mut head).unwrap(); // VER, NMETHODS
                let mut methods = vec![0u8; head[1] as usize];
                stream.read_exact(&mut methods).unwrap();
                stream.write_all(&[5, 0]).unwrap(); // 認証なし

                let mut request = [0u8; 4]; // VER, CMD, RSV, ATYP
                stream.read_exact(&mut request).unwrap();
                assert_eq!(request[3], 3, "ドメイン名での接続要求のはず(socks5h)");
                let mut len = [0u8; 1];
                stream.read_exact(&mut len).unwrap();
                let mut host = vec![0u8; len[0] as usize + 2]; // ホスト名 + ポート
                stream.read_exact(&mut host).unwrap();
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&host[..len[0] as usize]).to_string());
                stream.write_all(&[5, 0, 0, 1, 0, 0, 0, 0, 0, 0]).unwrap(); // 成功

                let mut buf = [0u8; 2048];
                let _ = stream.read(&mut buf); // HTTPリクエスト
                let _ = stream.write_all(ok().as_bytes());
            }
        });
        (port, targets)
    }

    #[test]
    fn a_socks5_proxy_carries_requests_and_resolves_names_remotely() {
        let (port, targets) = serve_socks5();
        let options = HttpOptions {
            proxies: vec_of(format!("socks5h://127.0.0.1:{port}")),
            no_proxy: None,
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);
        assert_eq!(fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap(), b"ok");
        assert_eq!(*targets.lock().unwrap(), vec!["example.invalid"]);
    }

    #[test]
    fn the_proxy_can_be_switched_at_runtime_and_a_bad_setting_keeps_the_current_one() {
        let proxy = serve(vec![ok()]);
        let direct = serve(vec![ok()]);
        let fetcher = fetcher();
        let target = url(&direct);

        // 最初はプロキシ無し: 直接つながる。
        assert_eq!(fetcher.get_bytes(&target, &|| false).unwrap(), b"ok");
        assert_eq!(
            (
                direct.requests.lock().unwrap().len(),
                proxy.requests.lock().unwrap().len()
            ),
            (1, 0)
        );

        // 実行時にプロキシを設定すると、次のリクエストからプロキシを通る(reqwestはlocalhostを自動では除外しない)。
        let with_proxy = HttpOptions {
            proxies: vec_of(format!("http://127.0.0.1:{}", proxy.port)),
            no_proxy: None,
            ..HttpOptions::default()
        };
        fetcher.set_http_options(&with_proxy).unwrap();
        assert_eq!(fetcher.get_bytes(&target, &|| false).unwrap(), b"ok");
        assert_eq!(
            (
                direct.requests.lock().unwrap().len(),
                proxy.requests.lock().unwrap().len()
            ),
            (1, 1)
        );
        assert!(fetcher.proxy().is_some());

        // 不正な設定はエラーにして、今の設定を変えない。
        let bad = HttpOptions {
            proxies: vec_of("not a url".into()),
            no_proxy: None,
            ..HttpOptions::default()
        };
        assert!(fetcher.set_http_options(&bad).is_err());
        assert_eq!(fetcher.proxy(), Some(format!("http://127.0.0.1:{}", proxy.port)));

        // 無効化すると、また直接つながる。
        fetcher.set_http_options(&HttpOptions::default()).unwrap();
        assert_eq!(fetcher.get_bytes(&target, &|| false).unwrap(), b"ok");
        assert_eq!(
            (
                direct.requests.lock().unwrap().len(),
                proxy.requests.lock().unwrap().len()
            ),
            (2, 1)
        );
        assert_eq!(fetcher.proxy(), None);
    }

    #[test]
    fn credentials_are_percent_encoded_into_the_proxy_url_and_validation_rejects_bad_urls() {
        let url =
            HttpOptions::proxy_url_with_credentials("http://proxy.example:8080", Some("user name"), Some("p@ss:w/rd"))
                .unwrap();
        assert_eq!(url, "http://user%20name:p%40ss%3Aw%2Frd@proxy.example:8080/");
        // 認証情報が無ければ、URLはそのまま(正規化のみ)。
        assert_eq!(
            HttpOptions::proxy_url_with_credentials("http://proxy.example:8080", None, Some("ignored")).unwrap(),
            "http://proxy.example:8080/"
        );
        assert!(HttpOptions::proxy_url_with_credentials("not a url", None, None).is_err());

        // 組み込んだURLはそのままプロキシとして使え、表示用には認証情報が伏せられる。
        let options = HttpOptions {
            proxies: vec_of(url),
            no_proxy: None,
            ..HttpOptions::default()
        };
        options.validate().unwrap();
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        assert_eq!(fetcher.proxy().as_deref(), Some("http://proxy.example:8080"));

        let bad = HttpOptions {
            proxies: vec_of("ftp://proxy.example".into()),
            no_proxy: None,
            ..HttpOptions::default()
        };
        assert!(bad.validate().is_err(), "未対応のスキームは弾く");
    }

    fn proxy_url(server: &TestServer) -> String {
        format!("http://127.0.0.1:{}", server.port)
    }

    /// `proxies`を順に使い分ける`Fetcher`(リクエスト間隔は`interval_ms`)。
    fn pooled(proxies: &[&TestServer], interval_ms: u64) -> Arc<Fetcher> {
        let options = HttpOptions {
            proxies: proxies.iter().map(|p| proxy_url(p)).collect(),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(interval_ms);
        fetcher
    }

    fn service_unavailable(retry_after: &str) -> String {
        format!(
            "HTTP/1.1 503 Service Unavailable\r\nRetry-After: {retry_after}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    fn proxy_auth_required() -> String {
        "HTTP/1.1 407 Proxy Authentication Required\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into()
    }

    #[test]
    fn a_proxy_list_accepts_urls_bare_hosts_and_the_webshare_download_format() {
        let list = parse_proxy_list(
            "# WebShareからダウンロードした一覧\n\
             1.2.3.4:8080:user:p@ss\n\
             socks5h://u:p@5.6.7.8:1080, 9.9.9.9:3128\n\
             \n\
             1.2.3.4:8080:user:p@ss\n",
        );
        assert_eq!(
            list,
            vec![
                "http://user:p%40ss@1.2.3.4:8080",
                "socks5h://u:p@5.6.7.8:1080",
                "http://9.9.9.9:3128",
            ]
        );
        assert!(parse_proxy_list("  \n# だけ\n").is_empty());
    }

    #[test]
    fn no_proxy_entries_match_domains_subdomains_ips_and_cidrs() {
        let list = "localhost, .internal.example, 10.0.0.0/8, ::1";
        assert!(bypasses_proxy(list, "localhost"));
        assert!(bypasses_proxy(list, "a.b.internal.example"));
        assert!(bypasses_proxy(list, "internal.example"));
        assert!(!bypasses_proxy(list, "notinternal.example"));
        assert!(bypasses_proxy(list, "10.20.30.40"));
        assert!(!bypasses_proxy(list, "11.0.0.1"));
        assert!(bypasses_proxy(list, "[::1]"));
        assert!(bypasses_proxy("*", "anything.example"));
        assert!(bypasses_proxy("0.0.0.0/0", "8.8.8.8"));
    }

    #[test]
    fn each_proxy_keeps_its_own_interval_for_the_same_host() {
        let (a, b) = (serve(vec![ok()]), serve(vec![ok()]));
        let fetcher = pooled(&[&a, &b], 300);

        let start = Instant::now();
        for _ in 0..4 {
            assert_eq!(fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap(), b"ok");
        }
        let elapsed = start.elapsed();
        // 1本なら3間隔(900ms)かかるところ、2本で交互に送るので1間隔で済む。
        assert!(
            elapsed >= Duration::from_millis(300),
            "同じプロキシは間隔を空ける: {elapsed:?}"
        );
        assert!(
            elapsed < Duration::from_millis(600),
            "別のプロキシは互いに待たせない: {elapsed:?}"
        );
        assert_eq!(a.requests.lock().unwrap().len(), 2);
        assert_eq!(b.requests.lock().unwrap().len(), 2);
    }

    #[test]
    fn a_429_through_one_proxy_is_retried_through_another_without_waiting() {
        let (limited, free) = (serve(vec![too_many_requests("60")]), serve(vec![ok()]));
        let fetcher = pooled(&[&limited, &free], 0);

        let start = Instant::now();
        for _ in 0..3 {
            assert_eq!(fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap(), b"ok");
        }
        assert!(
            start.elapsed() < Duration::from_secs(2),
            "429を返したプロキシの60秒を待たない"
        );
        assert_eq!(
            limited.requests.lock().unwrap().len(),
            1,
            "クールダウン中のプロキシは選ばない"
        );
        assert_eq!(free.requests.lock().unwrap().len(), 3);
    }

    #[test]
    fn a_5xx_makes_every_proxy_wait_for_that_host() {
        let (failing, other) = (serve(vec![service_unavailable("1"), ok()]), serve(vec![ok()]));
        let fetcher = pooled(&[&failing, &other], 0);

        let start = Instant::now();
        // 最初は先頭のプロキシから送られ、503を受ける。
        assert_eq!(fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap(), b"ok");
        assert!(
            start.elapsed() >= Duration::from_secs(1),
            "相手サーバーの過負荷なので、別のプロキシからでもRetry-Afterだけ待つ"
        );
        // 別のホストは待たされない。
        let start = Instant::now();
        fetcher.get_bytes("http://other.invalid/x", &|| false).unwrap();
        assert!(start.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn a_proxy_that_fails_authentication_is_set_aside() {
        let (broken, good) = (serve(vec![proxy_auth_required()]), serve(vec![ok()]));
        let fetcher = pooled(&[&broken, &good], 0);

        for host in ["a.invalid", "b.invalid", "c.invalid"] {
            assert_eq!(
                fetcher.get_bytes(&format!("http://{host}/x"), &|| false).unwrap(),
                b"ok"
            );
        }
        assert_eq!(
            broken.requests.lock().unwrap().len(),
            1,
            "407のプロキシはホストによらず選ばない"
        );
        assert_eq!(good.requests.lock().unwrap().len(), 3);

        // 選べるプロキシが他に無ければ、認証の失敗をそのまま伝える。
        let only_broken = pooled(&[&broken], 0);
        let err = only_broken.get_bytes("http://a.invalid/x", &|| false).unwrap_err();
        assert!(matches!(&err, ScraperError::Network(m) if m.contains("407")), "{err:?}");
    }

    #[test]
    fn debrid_traffic_never_goes_through_the_proxies() {
        let proxy = serve(vec![ok(), ok(), ok()]);
        let options = HttpOptions {
            proxies: vec![proxy_url(&proxy)],
            // 環境変数`NO_PROXY`に127.0.0.1が含まれていても、プロキシを通す設定にする。
            no_proxy: Some("none.invalid".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);

        let api = serve(vec![ok()]);
        let resp = fetcher.direct_client().get(url(&api)).send().unwrap();
        assert_eq!(resp.text().unwrap(), "ok");

        let dir = std::env::temp_dir().join(format!("fetchtrove-test-http-direct-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (port, _) = serve_ranges(PARALLEL_BODY, RangeBehavior::default());
        let file = fetcher
            .download_to_file_parallel(
                &format!("http://127.0.0.1:{port}/x"),
                Some(&dir),
                4,
                None,
                &|| false,
                &|_, _| {},
            )
            .unwrap();
        assert_eq!(std::fs::read(&file).unwrap(), PARALLEL_BODY);

        assert!(proxy.requests.lock().unwrap().is_empty(), "プロキシを通さないこと");
        drop(file);
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn hosts_that_bypass_the_proxies_share_one_interval() {
        let (a, b) = (serve(vec![ok()]), serve(vec![ok()]));
        let options = HttpOptions {
            proxies: vec![proxy_url(&a), proxy_url(&b)],
            no_proxy: Some("direct.example".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(200);

        let start = Instant::now();
        let first = throttle(&fetcher, "direct.example");
        let second = throttle(&fetcher, "direct.example");
        assert_eq!((first.key.as_str(), second.key.as_str()), (DIRECT_ROUTE, DIRECT_ROUTE));
        assert!(
            start.elapsed() >= Duration::from_millis(200),
            "プロキシを通さない通信は送信元が同じなので、プロキシの数だけ速くはしない"
        );
    }

    #[test]
    fn concurrency_is_shared_by_the_host_unless_counted_per_proxy() {
        let (a, b) = (serve(vec![ok()]), serve(vec![ok()]));
        // 2本のプロキシで、同じホストの枠(上限1)を同時に2つ取れるか。
        let both_acquired = |per_proxy_concurrency: bool| {
            let options = HttpOptions {
                proxies: vec![proxy_url(&a), proxy_url(&b)],
                per_proxy_concurrency,
                ..HttpOptions::default()
            };
            let fetcher = Fetcher::with_options(DomainLimits::parse("limited.example=1").unwrap(), options).unwrap();
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let pool = fetcher.pool();
                let routes = pool.routes(None, "limited.example");
                let _first = fetcher.acquire(&pool, &routes[0], "limited.example");
                let _second = fetcher.acquire(&pool, &routes[1], "limited.example");
                let _ = tx.send(());
            });
            rx.recv_timeout(Duration::from_millis(500)).is_ok()
        };
        assert!(!both_acquired(false), "既定ではホスト全体の合計で数える");
        assert!(
            both_acquired(true),
            "プロキシごとに数える設定なら、それぞれ1つずつ取れる"
        );
    }

    #[test]
    fn proxy_usage_counts_requests_429s_and_failures_per_proxy() {
        let (limited, good) = (serve(vec![too_many_requests("60")]), serve(vec![ok()]));
        let options = HttpOptions {
            proxies: vec![proxy_url(&limited), proxy_url(&good)],
            no_proxy: Some("127.0.0.1".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);
        let direct = serve(vec![ok()]);

        // 使う前は全部0で、直接の通信は含めない。
        let before = fetcher.proxy_usage();
        assert_eq!(before.len(), 2);
        assert!(before.iter().all(|u| u.requests_total == 0 && u.last_used.is_none()));

        for _ in 0..3 {
            fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap();
        }
        fetcher.get_bytes(&url(&direct), &|| false).unwrap();

        let usage = fetcher.proxy_usage();
        let by_proxy = |proxy: Option<String>| usage.iter().find(|u| u.proxy == proxy).unwrap().clone();
        let limited_usage = by_proxy(Some(proxy_url(&limited)));
        assert_eq!((limited_usage.requests_total, limited_usage.rate_limited), (1, 1));
        let good_usage = by_proxy(Some(proxy_url(&good)));
        assert_eq!((good_usage.requests_total, good_usage.requests_last_minute), (3, 3));
        assert!(good_usage.last_used.is_some());
        let direct_usage = by_proxy(None);
        assert_eq!(direct_usage.requests_total, 1, "プロキシを通さない通信も分かる");

        // プロキシの一覧を作り直しても、同じプロキシの集計は引き継ぐ。
        fetcher
            .set_http_options(&HttpOptions {
                proxies: vec![proxy_url(&good)],
                ..HttpOptions::default()
            })
            .unwrap();
        let after = fetcher.proxy_usage();
        assert_eq!(after.len(), 2, "直接の通信は送ったことがあるので残る");
        assert_eq!(after[0].requests_total, 3);
    }

    #[test]
    fn proxy_usage_counts_received_bytes_per_proxy() {
        let proxy = serve(vec![ok(), ok()]);
        let options = HttpOptions {
            proxies: vec![proxy_url(&proxy)],
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);

        fetcher.get_bytes("http://example.invalid/x", &|| false).unwrap();
        fetcher
            .download_to_file("http://example.invalid/y", None, &|| false, &|_, _| {})
            .unwrap();

        let usage = &fetcher.proxy_usage()[0];
        assert_eq!(
            (usage.bytes_total, usage.bytes_last_minute),
            (4, 4),
            "本文の受信を数える"
        );
    }

    #[test]
    fn parallelism_is_one_for_hosts_that_bypass_the_proxies() {
        let options = HttpOptions {
            proxies: vec![
                "http://127.0.0.1:1".into(),
                "http://127.0.0.1:2".into(),
                "http://127.0.0.1:3".into(),
            ],
            no_proxy: Some("direct.example".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        assert_eq!(fetcher.parallelism("a.example"), 3);
        assert_eq!(
            fetcher.parallelism("cdn.direct.example"),
            1,
            "プロキシを通さないホストは1本"
        );
    }

    #[test]
    fn parallelism_and_the_total_limit_are_capped_by_max_requests() {
        let options = HttpOptions {
            proxies: (1..=40).map(|port| format!("http://127.0.0.1:{port}")).collect(),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        assert_eq!(fetcher.max_requests(), DEFAULT_MAX_REQUESTS);
        assert_eq!(
            fetcher.parallelism("a.example"),
            DEFAULT_MAX_REQUESTS,
            "プロキシが多くても全体の上限を超えない"
        );

        fetcher.set_max_requests(4);
        assert_eq!(fetcher.parallelism("a.example"), 4);
        fetcher.set_max_requests(0);
        assert_eq!(fetcher.max_requests(), 1, "0は1に丸める");
        fetcher.set_max_requests(usize::MAX);
        assert_eq!(fetcher.max_requests(), MAX_MAX_REQUESTS);
    }

    #[test]
    fn parallelism_is_the_number_of_proxies_capped_by_a_host_wide_concurrency_limit() {
        let options = |per_proxy_concurrency| HttpOptions {
            proxies: vec![
                "http://127.0.0.1:1".into(),
                "http://127.0.0.1:2".into(),
                "http://127.0.0.1:3".into(),
            ],
            per_proxy_concurrency,
            ..HttpOptions::default()
        };
        let limits = || DomainLimits::new(vec![("limited.example".into(), 2)]).unwrap();

        let host_wide = Fetcher::with_options(limits(), options(false)).unwrap();
        assert_eq!(host_wide.parallelism("free.example"), 3);
        assert_eq!(host_wide.parallelism("limited.example"), 2, "ホスト全体の上限で抑える");

        let per_proxy = Fetcher::with_options(limits(), options(true)).unwrap();
        assert_eq!(
            per_proxy.parallelism("limited.example"),
            3,
            "上限がプロキシごとなら、プロキシの数まで進められる"
        );
        assert_eq!(fetcher().parallelism("a.example"), 1, "プロキシ無しは1つずつ");
    }

    #[test]
    fn reserve_hands_the_chosen_proxy_with_credentials_to_external_tools() {
        let options = HttpOptions {
            proxies: vec![
                "http://user:secret@127.0.0.1:1".into(),
                "http://user:secret@127.0.0.1:2".into(),
            ],
            no_proxy: Some("localhost".into()),
            ..HttpOptions::default()
        };
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), options).unwrap();
        fetcher.set_min_interval_ms(0);
        let mut chosen: Vec<String> = (0..2)
            .map(|_| {
                fetcher
                    .reserve("https://video.example/watch", &|| false)
                    .unwrap()
                    .proxy()
                    .unwrap()
            })
            .map(|(url, no_proxy)| {
                assert_eq!(no_proxy.as_deref(), Some("localhost"));
                url
            })
            .collect();
        chosen.sort();
        assert_eq!(
            chosen,
            vec!["http://user:secret@127.0.0.1:1", "http://user:secret@127.0.0.1:2"]
        );
        assert_eq!(fetcher.proxy().as_deref(), Some("http://127.0.0.1:1 ほか1件"));
    }
}
