//! 外部のファイル共有サービス(Mega・Rapidgator等。以下「ホスター」)へのリンクを、
//! デブリッドサービス(AllDebrid・Real-Debrid)経由でダウンロードする。
//!
//! ホスターは無料では速度・回数の制限が厳しく、ページをそのまま取得してもファイルは
//! 得られない。デブリッドサービスはホスターのリンクを受け取り、制限の無い直接の
//! ダウンロードURLを発行する(「リンクの解除」)。ここでは
//!
//! 1. 作品のメタデータ(プラグインが返した本文中のリンク・概要文)からホスターへの
//!    リンクを拾い([`hoster_links`])、
//! 2. デブリッドサービスのAPIでリンクを解除し([`unlock`])、
//! 3. 発行されたURLをホストの[`Fetcher`]で保存先フォルダへダウンロードする([`download`])。
//!
//! 通信はすべて[`Fetcher`]のHTTPクライアントを使うため、画面で設定したプロキシが効く。

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use serde_json::Value;

use crate::http::Fetcher;
use crate::model::ScraperError;

/// デブリッドサービス経由でダウンロードする対象として拾う、ホスターのドメイン
/// ([`scraper_plugin_protocol::domain_matches`]の書式。サブドメインも含む)。
/// どのホスターに対応しているかはデブリッドサービスと契約内容によって異なるため、
/// 対応していないものは解除の時点でエラーになる。
pub const FILE_HOSTERS: &[&str] = &[
    "mega.nz",
    "mega.co.nz",
    "rapidgator.net",
    "rg.to",
    "1fichier.com",
    "uploaded.net",
    "ul.to",
    "nitroflare.com",
    "katfile.com",
    "ddownload.com",
    "ddl.to",
    "turbobit.net",
    "hitfile.net",
    "keep2share.cc",
    "k2s.cc",
    "fikper.com",
    "mediafire.com",
    "filefactory.com",
    "uptobox.com",
    "usersdrive.com",
    "dropapk.to",
    "drop.download",
    "hexupload.net",
    "uploadgig.com",
];

/// `url`がホスター([`FILE_HOSTERS`])へのリンクか。
pub fn is_hoster_link(url: &str) -> bool {
    let Ok(parsed) = url::Url::parse(url) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let Some(host) = parsed.host_str() else {
        return false;
    };
    FILE_HOSTERS
        .iter()
        .any(|pattern| scraper_plugin_protocol::domain_matches(pattern, host))
}

/// 文中に書かれた`http(s)://`のURLを列挙する。URLの終わりは空白・引用符・山括弧、
/// または非ASCII文字(日本語の文に続けて書かれたURL向け。ホスターのURLはASCIIのみ)
/// とし、末尾の句読点・閉じ括弧は除く。
fn urls_in_text(text: &str) -> Vec<&str> {
    let mut urls = Vec::new();
    let mut rest = text;
    while let Some(start) = ["https://", "http://"]
        .iter()
        .filter_map(|scheme| rest.find(scheme))
        .min()
    {
        let candidate = &rest[start..];
        let end = candidate
            .find(|c: char| !c.is_ascii() || c.is_ascii_whitespace() || matches!(c, '"' | '\'' | '<' | '>' | '`'))
            .unwrap_or(candidate.len());
        let url = candidate[..end].trim_end_matches(['.', ',', ';', ':', '!', '?', ')', ']', '}']);
        urls.push(url);
        rest = &candidate[end..];
    }
    urls
}

/// プラグインが返したリンク(`links`)と概要文(`text`)から、ホスターへのリンクを
/// 重複なく(現れた順に)取り出す。
pub fn hoster_links<'a>(links: impl IntoIterator<Item = &'a str>, text: Option<&'a str>) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let candidates = links
        .into_iter()
        .map(str::trim)
        .chain(text.map(urls_in_text).unwrap_or_default());
    for link in candidates {
        if is_hoster_link(link) && !found.iter().any(|f| f == link) {
            found.push(link.to_string());
        }
    }
    found
}

/// 対応しているデブリッドサービス。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DebridService {
    AllDebrid,
    RealDebrid,
}

impl DebridService {
    /// 設定の保存・APIでの受け渡しに使う識別子。
    pub fn as_str(self) -> &'static str {
        match self {
            Self::AllDebrid => "alldebrid",
            Self::RealDebrid => "realdebrid",
        }
    }

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim() {
            "alldebrid" => Some(Self::AllDebrid),
            "realdebrid" => Some(Self::RealDebrid),
            _ => None,
        }
    }

    /// 表示名(エラーメッセージ用)。
    pub fn label(self) -> &'static str {
        match self {
            Self::AllDebrid => "AllDebrid",
            Self::RealDebrid => "Real-Debrid",
        }
    }

    fn default_api_base(self) -> &'static str {
        match self {
            Self::AllDebrid => "https://api.alldebrid.com",
            Self::RealDebrid => "https://api.real-debrid.com",
        }
    }
}

/// デブリッドサービスの接続設定。
#[derive(Debug, Clone)]
pub struct DebridConfig {
    pub service: DebridService,
    /// APIキー(AllDebridの「APIキー」、Real-Debridの「API private token」)。
    pub api_key: String,
    /// APIのベースURL。`None`ならサービスの本番のURL(テストで差し替えるためのもの)。
    pub api_base: Option<String>,
}

impl DebridConfig {
    pub fn new(service: DebridService, api_key: impl Into<String>) -> Self {
        Self {
            service,
            api_key: api_key.into(),
            api_base: None,
        }
    }

    fn api_base(&self) -> &str {
        self.api_base
            .as_deref()
            .unwrap_or_else(|| self.service.default_api_base())
            .trim_end_matches('/')
    }
}

/// デブリッドサービスが発行した、直接ダウンロードできるURL。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnlockedLink {
    pub url: String,
    pub file_name: Option<String>,
    pub size: Option<u64>,
}

/// AllDebridへ渡すアプリ名(APIの必須パラメータ)。登録・許可への影響が分からないため、旧名のまま。
const ALLDEBRID_AGENT: &str = "comic-scraper";
/// AllDebridが解除を後回しにした(`delayed`)リンクの確認間隔と、待つ上限。
const DELAYED_POLL_INTERVAL: Duration = Duration::from_secs(5);
const DELAYED_TIMEOUT: Duration = Duration::from_secs(15 * 60);
/// APIの呼び出し1回のタイムアウト。
const API_TIMEOUT: Duration = Duration::from_secs(60);

fn network(service: DebridService, e: impl std::fmt::Display) -> ScraperError {
    ScraperError::Network(format!("{}: {e}", service.label()))
}

/// `link`(ホスターのURL)をデブリッドサービスで解除し、直接ダウンロードできるURLを得る。
pub fn unlock(
    client: &Client,
    config: &DebridConfig,
    link: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<UnlockedLink, ScraperError> {
    if config.api_key.trim().is_empty() {
        return Err(ScraperError::NotSupported(format!(
            "{}のAPIキーが設定されていません",
            config.service.label()
        )));
    }
    match config.service {
        DebridService::AllDebrid => unlock_alldebrid(client, config, link, cancel),
        DebridService::RealDebrid => unlock_realdebrid(client, config, link),
    }
}

fn encode(value: &str) -> String {
    url::form_urlencoded::byte_serialize(value.as_bytes()).collect()
}

/// レスポンスをJSONとして読む(HTTPのエラーでも本文にエラーの詳細が入るので、
/// ステータスより先に本文を見る)。
fn read_json(service: DebridService, resp: reqwest::blocking::Response) -> Result<(u16, Value), ScraperError> {
    let status = resp.status().as_u16();
    let body = resp.text().map_err(|e| network(service, e))?;
    let json = serde_json::from_str(&body).map_err(|_| {
        let snippet: String = body.chars().take(200).collect();
        network(service, format!("HTTP {status}: 応答を解釈できません: {snippet}"))
    })?;
    Ok((status, json))
}

fn alldebrid_get(client: &Client, config: &DebridConfig, path_and_query: &str) -> Result<Value, ScraperError> {
    let service = config.service;
    let url = format!("{}/v4/{path_and_query}&agent={ALLDEBRID_AGENT}", config.api_base());
    let resp = client
        .get(url)
        .bearer_auth(config.api_key.trim())
        .timeout(API_TIMEOUT)
        .send()
        .map_err(|e| network(service, e))?;
    let (status, json) = read_json(service, resp)?;
    if json["status"] == "success" {
        return Ok(json["data"].clone());
    }
    let code = json["error"]["code"].as_str().unwrap_or("");
    let message = json["error"]["message"].as_str().unwrap_or("不明なエラー");
    Err(network(service, format!("HTTP {status}: {message} ({code})")))
}

fn unlocked_from(data: &Value) -> Option<UnlockedLink> {
    let url = data["link"].as_str().filter(|l| !l.is_empty())?.to_string();
    Some(UnlockedLink {
        url,
        file_name: data["filename"].as_str().filter(|n| !n.is_empty()).map(str::to_string),
        size: data["filesize"].as_u64(),
    })
}

fn unlock_alldebrid(
    client: &Client,
    config: &DebridConfig,
    link: &str,
    cancel: &dyn Fn() -> bool,
) -> Result<UnlockedLink, ScraperError> {
    let service = config.service;
    let data = alldebrid_get(client, config, &format!("link/unlock?link={}", encode(link)))?;
    if let Some(unlocked) = unlocked_from(&data) {
        return Ok(unlocked);
    }
    // 一部のホスターは、AllDebrid側でファイルを用意し終えるまで直接のURLが出ない
    // (`delayed`のIDで状況を問い合わせる)。
    let Some(delayed) = data["delayed"]
        .as_u64()
        .or_else(|| data["delayed"].as_str()?.parse().ok())
    else {
        return Err(network(service, "応答にダウンロードURLがありません"));
    };
    let file_name = data["filename"].as_str().map(str::to_string);
    let size = data["filesize"].as_u64();
    let deadline = Instant::now() + DELAYED_TIMEOUT;
    loop {
        wait(DELAYED_POLL_INTERVAL, cancel)?;
        let data = alldebrid_get(client, config, &format!("link/delayed?id={delayed}"))?;
        match data["status"].as_u64() {
            Some(2) => {
                let mut unlocked =
                    unlocked_from(&data).ok_or_else(|| network(service, "応答にダウンロードURLがありません"))?;
                unlocked.file_name = unlocked.file_name.or(file_name);
                unlocked.size = unlocked.size.or(size);
                return Ok(unlocked);
            }
            Some(3) => return Err(network(service, "ファイルの準備に失敗しました")),
            _ if Instant::now() >= deadline => {
                return Err(network(service, "ファイルの準備が時間内に終わりませんでした"));
            }
            _ => {}
        }
    }
}

fn unlock_realdebrid(client: &Client, config: &DebridConfig, link: &str) -> Result<UnlockedLink, ScraperError> {
    let service = config.service;
    let resp = client
        .post(format!("{}/rest/1.0/unrestrict/link", config.api_base()))
        .bearer_auth(config.api_key.trim())
        .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
        .body(format!("link={}", encode(link)))
        .timeout(API_TIMEOUT)
        .send()
        .map_err(|e| network(service, e))?;
    let (status, json) = read_json(service, resp)?;
    if let Some(error) = json["error"].as_str() {
        let code = json["error_code"]
            .as_i64()
            .map(|c| format!(" ({c})"))
            .unwrap_or_default();
        return Err(network(service, format!("HTTP {status}: {error}{code}")));
    }
    let url = json["download"]
        .as_str()
        .filter(|u| !u.is_empty())
        .ok_or_else(|| network(service, format!("HTTP {status}: 応答にダウンロードURLがありません")))?;
    Ok(UnlockedLink {
        url: url.to_string(),
        file_name: json["filename"].as_str().filter(|n| !n.is_empty()).map(str::to_string),
        size: json["filesize"].as_u64(),
    })
}

fn wait(duration: Duration, cancel: &dyn Fn() -> bool) -> Result<(), ScraperError> {
    let end = Instant::now() + duration;
    while Instant::now() < end {
        if cancel() {
            return Err(ScraperError::Cancelled);
        }
        std::thread::sleep(Duration::from_millis(200).min(end.saturating_duration_since(Instant::now())));
    }
    Ok(())
}

/// ダウンロードを終えたファイル(フォルダのリンクなら、中のファイルを入れたフォルダ)。
#[derive(Debug, Clone)]
pub struct DownloadedFile {
    pub path: PathBuf,
    pub file_name: String,
    pub size: u64,
}

/// 保存するファイル名。デブリッドサービスが返したファイル名、無ければURLの末尾。
fn target_file_name(unlocked: &UnlockedLink) -> String {
    let from_url = || {
        let parsed = url::Url::parse(&unlocked.url).ok()?;
        let last = parsed.path_segments()?.next_back()?.to_string();
        let decoded = url::form_urlencoded::parse(format!("n={last}").as_bytes())
            .next()
            .map(|(_, v)| v.into_owned())?;
        (!decoded.is_empty()).then_some(decoded)
    };
    let name = unlocked.file_name.clone().or_else(from_url).unwrap_or_default();
    crate::download::sanitize_filename(&name)
}

/// `dir`内で`name`と衝突しないパス(既にあれば`name (2).ext`のように番号を付ける)。
pub(crate) fn unique_path(dir: &Path, name: &str) -> PathBuf {
    (1..)
        .map(|n| dir.join(numbered_name(name, n)))
        .find(|p| !p.exists())
        .expect("番号は尽きない")
}

/// `name`の`n`番目の候補(1番目はそのまま、2番目以降は`name (2).ext`のように番号付き)。
fn numbered_name(name: &str, n: u32) -> String {
    if n <= 1 {
        return name.to_string();
    }
    let (stem, ext) = match name.rsplit_once('.') {
        Some((stem, ext)) if !stem.is_empty() => (stem, format!(".{ext}")),
        _ => (name, String::new()),
    };
    format!("{stem} ({n}){ext}")
}

/// `link`がファイル1つではなくフォルダ(複数のファイルの共有)を指すか。フォルダは
/// 1回の解除ではダウンロードできないため、先に中のファイルのリンクへ展開する
/// ([`expand_folder`])。
pub fn is_folder_link(link: &str) -> bool {
    let Ok(parsed) = url::Url::parse(link) else {
        return false;
    };
    let host = parsed.host_str().unwrap_or_default();
    let path = parsed.path();
    let is = |pattern: &str| scraper_plugin_protocol::domain_matches(pattern, host);
    if is("mega.nz") || is("mega.co.nz") {
        // 新形式`/folder/<id>#<key>`と旧形式`/#F!<id>!<key>`。
        return path.starts_with("/folder/") || parsed.fragment().is_some_and(|f| f.starts_with("F!"));
    }
    if is("mediafire.com") {
        return path.starts_with("/folder/");
    }
    if is("1fichier.com") {
        return path.starts_with("/dir/");
    }
    false
}

/// フォルダのリンクを、デブリッドサービスで中のファイルのリンクの一覧へ展開する。
pub fn expand_folder(client: &Client, config: &DebridConfig, link: &str) -> Result<Vec<String>, ScraperError> {
    let service = config.service;
    let links: Vec<String> = match service {
        DebridService::AllDebrid => {
            let data = alldebrid_get(client, config, &format!("link/redirector?link={}", encode(link)))?;
            data["links"]
                .as_array()
                .map(|links| links.iter().filter_map(|l| l.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        }
        DebridService::RealDebrid => {
            let resp = client
                .post(format!("{}/rest/1.0/unrestrict/folder", config.api_base()))
                .bearer_auth(config.api_key.trim())
                .header(reqwest::header::CONTENT_TYPE, "application/x-www-form-urlencoded")
                .body(format!("link={}", encode(link)))
                .timeout(API_TIMEOUT)
                .send()
                .map_err(|e| network(service, e))?;
            let (status, json) = read_json(service, resp)?;
            if let Some(error) = json["error"].as_str() {
                let code = json["error_code"]
                    .as_i64()
                    .map(|c| format!(" ({c})"))
                    .unwrap_or_default();
                return Err(network(service, format!("HTTP {status}: {error}{code}")));
            }
            json.as_array()
                .map(|links| links.iter().filter_map(|l| l.as_str().map(str::to_string)).collect())
                .unwrap_or_default()
        }
    };
    if links.is_empty() {
        return Err(network(service, "フォルダの中にファイルが見つかりませんでした"));
    }
    Ok(links)
}

/// フォルダのリンクを保存するフォルダの名前(リンク中のフォルダのID)。
fn folder_name(link: &str) -> String {
    let parsed = url::Url::parse(link).ok();
    let from_path = parsed
        .as_ref()
        .and_then(|u| {
            u.path_segments()?
                .rev()
                .find(|s| !s.is_empty() && *s != "folder" && *s != "dir")
        })
        .map(str::to_string);
    // 旧形式のMega(`/#F!<id>!<key>`)はIDがフラグメントにある。
    let from_fragment = parsed
        .as_ref()
        .and_then(|u| u.fragment()?.strip_prefix("F!")?.split('!').next().map(str::to_string));
    crate::download::sanitize_filename(&from_fragment.or(from_path).unwrap_or_else(|| "folder".into()))
}

/// 1つのファイルを同時に取得する接続数。デブリッドサービスの配信サーバーは1本の
/// 接続の速さに上限があり(実測で1本あたり1MB/s前後)、しかも応答の先頭だけ返して
/// 本文を送ってこない接続がしばしばある(実測で半数近く)。塊に分けて複数の接続で
/// 取り合い、止まった接続はつなぎ直す([`Fetcher::download_to_file_parallel`])。
const DOWNLOAD_CONNECTIONS: usize = 8;

/// 解除済みのURLを`dir`へダウンロードし、保存したパスを返す。受信中の一時ファイルは
/// `temp_dir`(`None`なら`dir`)に作る。
///
/// デブリッドサービスの配信URLは使える回数・時間に上限があり(AllDebridは1本あたり
/// 約100回の要求で`404`になる)、大きなファイルでは途中で使えなくなることがある。
/// そのときは元の`link`(ホスターのURL)を解除し直して、新しいURLで続きを取得する。
#[allow(clippy::too_many_arguments)]
fn download_unlocked(
    fetcher: &Fetcher,
    config: &DebridConfig,
    link: &str,
    unlocked: &UnlockedLink,
    dir: &Path,
    temp_dir: Option<&Path>,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
) -> Result<PathBuf, ScraperError> {
    let client = fetcher.direct_client();
    let renew = || unlock(&client, config, link, cancel).map(|u| u.url);
    let temp = fetcher.download_to_file_parallel(
        &unlocked.url,
        Some(temp_dir.unwrap_or(dir)),
        DOWNLOAD_CONNECTIONS,
        Some(&renew),
        cancel,
        &|n, total| on_bytes(n, total.or(unlocked.size)),
    )?;
    let path = unique_path(dir, &target_file_name(unlocked));
    let save_error = |e: std::io::Error| ScraperError::Network(format!("ファイルを保存できません: {e}"));
    if let Err(e) = temp.persist(&path) {
        // 一時ファイルが別のファイルシステムにあり移動できなければ、`dir`内の一時ファイルへ
        // コピーしてから置き換える(書きかけのファイルを`path`に残さないため)。
        let copy = tempfile::NamedTempFile::new_in(dir).map_err(save_error)?;
        std::fs::copy(&e.path, copy.path()).map_err(save_error)?;
        copy.persist(&path).map_err(|e| save_error(e.error))?;
    }
    Ok(path)
}

/// フォルダ内のファイル`unlocked`を、前回までのダウンロードで既に`dir`へ保存して
/// いれば、そのファイル名と大きさ。保存は書き終えてから一時ファイルを置き換える形で
/// 行うため、名前のあるファイルは書きかけではない。名前が同じでも大きさが違う
/// (デブリッドサービスが大きさを返していて、それと異なる)ものは別のファイルとみなす。
/// `used`は、このダウンロードで既に使ったファイル名(同じ名前のファイルが複数ある
/// 場合は、`name (2).ext`のように番号付きで保存されている)。
fn saved_earlier(
    dir: &Path,
    unlocked: &UnlockedLink,
    used: &std::collections::HashSet<String>,
) -> Option<(String, u64)> {
    let base = target_file_name(unlocked);
    let name = (1..)
        .map(|n| numbered_name(&base, n))
        .find(|name| !used.contains(name))
        .expect("番号は尽きない");
    let len = std::fs::metadata(dir.join(&name)).ok().filter(|m| m.is_file())?.len();
    unlocked.size.is_none_or(|size| size == len).then_some((name, len))
}

fn create_dir(dir: &Path) -> Result<(), ScraperError> {
    std::fs::create_dir_all(dir).map_err(|e| ScraperError::Network(format!("保存先フォルダを作成できません: {e}")))
}

/// `link`をデブリッドサービスで解除し、`dest_dir`へダウンロードする。`on_bytes`には
/// 受信したバイト数と全体の大きさ(分かれば)が渡る。途中で失敗・中断した場合、
/// 書きかけのファイルは残らない。受信中の一時ファイルは`temp_dir`(`None`なら保存先の
/// フォルダ)に作る。
///
/// フォルダのリンク([`is_folder_link`])は中のファイルへ展開し、`dest_dir`の下に
/// フォルダ(`DownloadedFile::path`)を作ってまとめて保存する。全体の大きさを
/// `on_bytes`へ渡せるよう、先に全ファイルのリンクを解除してから(解除に失敗したら
/// 何も保存せずに失敗にする)順にダウンロードする。途中のファイルで失敗しても、
/// それまでに保存したファイルは残し、再試行では保存済みのもの(同じ名前・同じ大きさ)を
/// 飛ばして残りだけを取得する([`saved_earlier`])。
pub fn download(
    fetcher: &Fetcher,
    config: &DebridConfig,
    link: &str,
    dest_dir: &Path,
    temp_dir: Option<&Path>,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
) -> Result<DownloadedFile, ScraperError> {
    let client = fetcher.direct_client();
    if is_folder_link(link) {
        let files = expand_folder(&client, config, link)?;
        let mut unlocked = Vec::with_capacity(files.len());
        for file in &files {
            match unlock(&client, config, file, cancel) {
                Ok(u) => unlocked.push((file, u)),
                Err(ScraperError::Cancelled) => return Err(ScraperError::Cancelled),
                Err(e) => {
                    return Err(ScraperError::Network(format!(
                        "フォルダ内のファイル({file})のリンクを解除できません: {e}"
                    )));
                }
            }
        }
        // 全ファイルの大きさが分かったときだけ、合計を全体の大きさとして渡す。
        let total = unlocked.iter().map(|(_, u)| u.size).sum::<Option<u64>>();
        create_dir(dest_dir)?;
        // 前回の失敗で途中まで保存したフォルダがあれば、そのまま続きに使う。
        let dir = dest_dir.join(folder_name(link));
        create_dir(&dir)?;
        let mut size = 0;
        // このダウンロードで既に使った(保存した・保存済みと判断した)ファイル名。同じ名前の
        // ファイルが複数あるフォルダで、2つ目以降を1つ目の保存済みと取り違えないため。
        let mut used = std::collections::HashSet::new();
        let mut kept = 0usize;
        for (file, unlocked) in &unlocked {
            if let Some((name, len)) = saved_earlier(&dir, unlocked, &used) {
                size += len;
                on_bytes(len, total);
                used.insert(name);
                kept += 1;
                continue;
            }
            let saved = download_unlocked(fetcher, config, file, unlocked, &dir, temp_dir, cancel, &|n, _| {
                on_bytes(n, total)
            });
            match saved {
                Ok(path) => {
                    size += std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
                    used.extend(path.file_name().and_then(|n| n.to_str()).map(str::to_string));
                    kept += 1;
                }
                Err(ScraperError::Cancelled) => return Err(ScraperError::Cancelled),
                Err(e) => {
                    let note = if kept > 0 {
                        format!("(保存済みの{kept}件は残してあり、再試行では残りだけを取得します)")
                    } else {
                        String::new()
                    };
                    return Err(ScraperError::Network(format!(
                        "フォルダ内のファイル({file})を取得できません{note}: {e}"
                    )));
                }
            }
        }
        let file_name = dir.file_name().and_then(|n| n.to_str()).unwrap_or_default().to_string();
        return Ok(DownloadedFile {
            path: dir,
            file_name,
            size,
        });
    }

    let unlocked = unlock(&client, config, link, cancel)?;
    create_dir(dest_dir)?;
    let path = download_unlocked(fetcher, config, link, &unlocked, dest_dir, temp_dir, cancel, on_bytes)?;
    let size = std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0);
    let file_name = path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_string();
    Ok(DownloadedFile { path, file_name, size })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufRead, BufReader, Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn hoster_links_picks_hoster_urls_from_links_and_text_in_order_without_duplicates() {
        let links = [
            "https://creators.example/beta/user/1",
            "https://mega.nz/file/AAA#key",
            "https://www.mediafire.com/file/xyz/a.zip/file",
        ];
        let text = "高画質版はこちら→https://rapidgator.net/file/abc/a.rar.html。\n\
                    予備: (https://mega.nz/file/AAA#key) http://example.com/other";
        assert_eq!(
            hoster_links(links, Some(text)),
            vec![
                "https://mega.nz/file/AAA#key",
                "https://www.mediafire.com/file/xyz/a.zip/file",
                "https://rapidgator.net/file/abc/a.rar.html",
            ]
        );
    }

    #[test]
    fn is_hoster_link_rejects_lookalike_domains_and_other_schemes() {
        assert!(is_hoster_link("https://rg.to/file/abc"));
        assert!(!is_hoster_link("https://notmega.nz/file/abc"));
        assert!(!is_hoster_link("ftp://mega.nz/file/abc"));
        assert!(!is_hoster_link("mega.nz/file/abc"));
    }

    #[test]
    fn service_ids_round_trip() {
        for service in [DebridService::AllDebrid, DebridService::RealDebrid] {
            assert_eq!(DebridService::parse(service.as_str()), Some(service));
        }
        assert_eq!(DebridService::parse("premiumize"), None);
    }

    #[test]
    fn target_file_name_falls_back_to_the_decoded_url_name_and_is_sanitized() {
        let unlocked = UnlockedLink {
            url: "https://cdn.example/dl/abc/%E4%BD%9C%E5%93%81%201.zip".into(),
            file_name: None,
            size: None,
        };
        assert_eq!(target_file_name(&unlocked), "作品 1.zip");
        let unlocked = UnlockedLink {
            file_name: Some("a/b:c.rar".into()),
            ..unlocked
        };
        assert_eq!(target_file_name(&unlocked), "a_b_c.rar");
    }

    #[test]
    fn unique_path_numbers_existing_names() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(unique_path(dir.path(), "a.zip"), dir.path().join("a.zip"));
        std::fs::write(dir.path().join("a.zip"), b"").unwrap();
        assert_eq!(unique_path(dir.path(), "a.zip"), dir.path().join("a (2).zip"));
    }

    /// 受け取ったリクエスト(リクエスト行・ヘッダー・本文)を記録し、パスの前方一致で
    /// 決めた応答を返す、テスト用の最小限のHTTPサーバー。
    struct MockServer {
        base: String,
        requests: Arc<Mutex<Vec<String>>>,
    }

    fn mock_server(routes: Vec<(&'static str, u16, String)>) -> MockServer {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&requests);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let Ok(mut stream) = stream else { break };
                let mut reader = BufReader::new(stream.try_clone().unwrap());
                let mut head = String::new();
                let mut content_length = 0;
                loop {
                    let mut line = String::new();
                    if reader.read_line(&mut line).unwrap_or(0) == 0 || line == "\r\n" {
                        break;
                    }
                    if let Some(v) = line.to_ascii_lowercase().strip_prefix("content-length:") {
                        content_length = v.trim().parse().unwrap_or(0);
                    }
                    head.push_str(&line);
                }
                let mut body = vec![0; content_length];
                reader.read_exact(&mut body).unwrap();
                head.push_str(&String::from_utf8_lossy(&body));
                let path = head.split_whitespace().nth(1).unwrap_or("").to_string();
                recorded.lock().unwrap().push(head);
                let (status, body) = routes
                    .iter()
                    .find(|(prefix, ..)| path.starts_with(prefix))
                    .map(|(_, status, body)| (*status, body.clone()))
                    .unwrap_or((404, "{}".into()));
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        MockServer { base, requests }
    }

    fn config(service: DebridService, base: &str) -> DebridConfig {
        DebridConfig {
            api_base: Some(base.to_string()),
            ..DebridConfig::new(service, "secret-key")
        }
    }

    #[test]
    fn alldebrid_unlock_sends_the_key_as_a_bearer_token_and_reads_the_link() {
        let server = mock_server(vec![(
            "/v4/link/unlock",
            200,
            r#"{"status":"success","data":{"link":"https://dl.example/f/a.zip","filename":"a.zip","filesize":3}}"#
                .into(),
        )]);
        let unlocked = unlock(
            &Client::new(),
            &config(DebridService::AllDebrid, &server.base),
            "https://mega.nz/file/AAA#key",
            &|| false,
        )
        .unwrap();
        assert_eq!(
            unlocked,
            UnlockedLink {
                url: "https://dl.example/f/a.zip".into(),
                file_name: Some("a.zip".into()),
                size: Some(3),
            }
        );
        let request = server.requests.lock().unwrap()[0].clone();
        assert!(
            request.contains("link=https%3A%2F%2Fmega.nz%2Ffile%2FAAA%23key"),
            "{request}"
        );
        assert!(request.contains("agent=comic-scraper"), "{request}");
        assert!(
            request
                .to_ascii_lowercase()
                .contains("authorization: bearer secret-key"),
            "{request}"
        );
    }

    #[test]
    fn alldebrid_errors_carry_the_service_message() {
        let server = mock_server(vec![(
            "/v4/link/unlock",
            200,
            r#"{"status":"error","error":{"code":"LINK_HOST_NOT_SUPPORTED","message":"This host is not supported"}}"#
                .into(),
        )]);
        let err = unlock(
            &Client::new(),
            &config(DebridService::AllDebrid, &server.base),
            "https://mega.nz/file/AAA",
            &|| false,
        )
        .unwrap_err()
        .to_string();
        assert!(
            err.contains("AllDebrid") && err.contains("LINK_HOST_NOT_SUPPORTED"),
            "{err}"
        );
    }

    #[test]
    fn realdebrid_unlock_posts_the_link_and_reads_the_download_url() {
        let server = mock_server(vec![(
            "/rest/1.0/unrestrict/link",
            200,
            r#"{"id":"x","filename":"b.rar","filesize":10,"link":"https://rg.to/f","download":"https://dl.real/b.rar"}"#
                .into(),
        )]);
        let unlocked = unlock(
            &Client::new(),
            &config(DebridService::RealDebrid, &server.base),
            "https://rapidgator.net/file/abc",
            &|| false,
        )
        .unwrap();
        assert_eq!(unlocked.url, "https://dl.real/b.rar");
        assert_eq!(unlocked.file_name.as_deref(), Some("b.rar"));
        let request = server.requests.lock().unwrap()[0].clone();
        assert!(request.starts_with("POST /rest/1.0/unrestrict/link"), "{request}");
        assert!(
            request.ends_with("link=https%3A%2F%2Frapidgator.net%2Ffile%2Fabc"),
            "{request}"
        );
    }

    #[test]
    fn realdebrid_errors_carry_the_error_code() {
        let server = mock_server(vec![(
            "/rest/1.0/unrestrict/link",
            503,
            r#"{"error":"hoster_unavailable","error_code":19}"#.into(),
        )]);
        let err = unlock(
            &Client::new(),
            &config(DebridService::RealDebrid, &server.base),
            "https://rapidgator.net/file/abc",
            &|| false,
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("hoster_unavailable") && err.contains("19"), "{err}");
    }

    #[test]
    fn unlock_without_an_api_key_fails_before_any_request() {
        let err = unlock(
            &Client::new(),
            &DebridConfig::new(DebridService::RealDebrid, " "),
            "https://rapidgator.net/file/abc",
            &|| false,
        )
        .unwrap_err();
        assert!(matches!(err, ScraperError::NotSupported(_)));
    }

    #[test]
    fn download_saves_the_unlocked_file_into_the_folder() {
        // 解除APIが返すURLは、ファイルを配るモックサーバーを指す。
        let file_server = mock_server(vec![("/files/a.zip", 200, "PK-data".into())]);
        let api = mock_server(vec![(
            "/rest/1.0/unrestrict/link",
            200,
            format!(
                r#"{{"filename":"a.zip","download":"{}/files/a.zip"}}"#,
                file_server.base
            ),
        )]);
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("a.zip"), b"existing").unwrap();
        let received = Mutex::new(0u64);
        let file = download(
            &fetcher,
            &config(DebridService::RealDebrid, &api.base),
            "https://rapidgator.net/file/abc",
            dir.path(),
            None,
            &|| false,
            &|n, _| *received.lock().unwrap() += n,
        )
        .unwrap();
        assert_eq!(file.file_name, "a (2).zip");
        assert_eq!(std::fs::read(&file.path).unwrap(), b"PK-data");
        assert_eq!(file.size, 7);
        assert_eq!(*received.lock().unwrap(), 7);
        // 一時ファイルは残らない。
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 2);
    }

    #[test]
    fn a_download_url_that_stopped_working_is_unlocked_again() {
        // 配信URLは`404`を返す(使える回数・時間を使い切った)。
        let file_server = mock_server(vec![]);
        let api = mock_server(vec![(
            "/rest/1.0/unrestrict/link",
            200,
            format!(
                r#"{{"filename":"a.zip","download":"{}/files/a.zip"}}"#,
                file_server.base
            ),
        )]);
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let dir = tempfile::tempdir().unwrap();
        let result = download(
            &fetcher,
            &config(DebridService::RealDebrid, &api.base),
            "https://rapidgator.net/file/abc",
            dir.path(),
            None,
            &|| false,
            &|_, _| {},
        );
        assert!(matches!(result, Err(ScraperError::NotFound(_))), "{result:?}");
        let unlocks = api.requests.lock().unwrap().len();
        assert_eq!(
            unlocks, 2,
            "使えなくなった配信URLは、元のリンクを解除し直して取り直すこと"
        );
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn folder_links_are_recognized_per_hoster() {
        assert!(is_folder_link("https://mega.nz/folder/eORQSL6L#e5bJK9sbFf32mCuQs9juSw"));
        assert!(is_folder_link("https://mega.nz/#F!abc!key"));
        assert!(!is_folder_link("https://mega.nz/file/abc#key"));
        assert!(is_folder_link("https://www.mediafire.com/folder/xyz/name"));
        assert!(is_folder_link("https://1fichier.com/dir/abc"));
        assert!(!is_folder_link("https://rapidgator.net/folder/1/a.html"));
        assert_eq!(folder_name("https://mega.nz/folder/eORQSL6L#key"), "eORQSL6L");
        assert_eq!(folder_name("https://mega.nz/#F!abc!key"), "abc");
    }

    #[test]
    fn a_folder_link_is_expanded_and_every_file_is_saved_into_one_folder() {
        let file_server = mock_server(vec![("/files/1.mp4", 200, "one".into())]);
        let api = mock_server(vec![
            (
                "/rest/1.0/unrestrict/folder",
                200,
                r#"["https://mega.nz/file/one#k","https://mega.nz/file/two#k"]"#.into(),
            ),
            (
                "/rest/1.0/unrestrict/link",
                200,
                // モックはパスごとに固定の応答しか返せないため、2つのファイルとも同じURLに
                // 解除される(同名なので2つ目は番号付きで保存される)。
                format!(r#"{{"download":"{}/files/1.mp4"}}"#, file_server.base),
            ),
        ]);
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let dir = tempfile::tempdir().unwrap();
        let saved = download(
            &fetcher,
            &config(DebridService::RealDebrid, &api.base),
            "https://mega.nz/folder/eORQSL6L#key",
            dir.path(),
            None,
            &|| false,
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(saved.path, dir.path().join("eORQSL6L"));
        let mut names: Vec<String> = std::fs::read_dir(&saved.path)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(names, vec!["1 (2).mp4", "1.mp4"]);
        assert_eq!(saved.size, 6, "2ファイル分(3バイト×2)");
        let requests = api.requests.lock().unwrap();
        assert!(
            requests[0].starts_with("POST /rest/1.0/unrestrict/folder"),
            "{}",
            requests[0]
        );
        assert!(requests[0].ends_with("link=https%3A%2F%2Fmega.nz%2Ffolder%2FeORQSL6L%23key"));
    }

    #[test]
    fn a_folder_reports_the_total_size_of_all_files_as_it_downloads() {
        let file_server = mock_server(vec![("/files/1.mp4", 200, "one".into())]);
        let api = mock_server(vec![
            (
                "/v4/link/redirector",
                200,
                r#"{"status":"success","data":{"links":["https://mega.nz/file/one#k","https://mega.nz/file/two#k"]}}"#
                    .into(),
            ),
            (
                "/v4/link/unlock",
                200,
                format!(
                    r#"{{"status":"success","data":{{"link":"{}/files/1.mp4","filename":"1.mp4","filesize":3}}}}"#,
                    file_server.base
                ),
            ),
        ]);
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let dir = tempfile::tempdir().unwrap();
        let reports = Mutex::new(Vec::new());
        download(
            &fetcher,
            &config(DebridService::AllDebrid, &api.base),
            "https://mega.nz/folder/eORQSL6L#key",
            dir.path(),
            None,
            &|| false,
            &|n, total| reports.lock().unwrap().push((n, total)),
        )
        .unwrap();
        let reports = reports.into_inner().unwrap();
        assert_eq!(reports.iter().map(|(n, _)| n).sum::<u64>(), 6);
        assert!(
            reports.iter().all(|(_, total)| *total == Some(6)),
            "全ファイルの合計を全体の大きさとして渡す: {reports:?}"
        );
        // 先に全ファイルのリンクを解除してから、ダウンロードを始める。
        let requests = api.requests.lock().unwrap();
        assert_eq!(requests.iter().filter(|r| r.contains("/v4/link/unlock")).count(), 2);
    }

    #[test]
    fn a_failed_folder_keeps_the_saved_files_and_a_retry_fetches_only_the_rest() {
        // 1つ目のファイルは取得でき、2つ目は配信サーバーに断られる。
        let file_server = mock_server(vec![
            ("/files/1.mp4", 200, "one".into()),
            ("/files/2.mp4", 403, "".into()),
        ]);
        let unlock_reply = |name: &str, base: &str| {
            format!(
                r#"{{"status":"success","data":{{"link":"{base}/files/{name}","filename":"{name}","filesize":3}}}}"#
            )
        };
        let routes = |second: String| {
            vec![
                (
                    "/v4/link/redirector",
                    200,
                    r#"{"status":"success","data":{"links":["https://mega.nz/file/one#k","https://mega.nz/file/two#k"]}}"#
                        .to_string(),
                ),
                // モックは前方一致で応答を選ぶため、2つのファイルはリンクのクエリで見分ける。
                ("/v4/link/unlock?link=https%3A%2F%2Fmega.nz%2Ffile%2Fone", 200, unlock_reply("1.mp4", &file_server.base)),
                ("/v4/link/unlock?link=https%3A%2F%2Fmega.nz%2Ffile%2Ftwo", 200, second),
            ]
        };
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        fetcher.set_min_interval_ms(0);
        let dir = tempfile::tempdir().unwrap();
        let api = mock_server(routes(unlock_reply("2.mp4", &file_server.base)));
        let err = download(
            &fetcher,
            &config(DebridService::AllDebrid, &api.base),
            "https://mega.nz/folder/eORQSL6L#key",
            dir.path(),
            None,
            &|| false,
            &|_, _| {},
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("保存済みの1件は残して"), "{err}");
        let folder = dir.path().join("eORQSL6L");
        assert_eq!(std::fs::read(folder.join("1.mp4")).unwrap(), b"one");

        // 再試行では、保存済みの1つ目は取得し直さない。
        let retry_server = mock_server(vec![("/files/2.mp4", 200, "two".into())]);
        let api = mock_server(routes(unlock_reply("2.mp4", &retry_server.base)));
        let received = Mutex::new(0u64);
        let saved = download(
            &fetcher,
            &config(DebridService::AllDebrid, &api.base),
            "https://mega.nz/folder/eORQSL6L#key",
            dir.path(),
            None,
            &|| false,
            &|n, _| *received.lock().unwrap() += n,
        )
        .unwrap();
        assert_eq!(saved.path, folder, "前回のフォルダの続きに保存する");
        assert_eq!(saved.size, 6);
        assert_eq!(*received.lock().unwrap(), 6, "保存済みの分も進捗に含める");
        assert_eq!(std::fs::read(folder.join("2.mp4")).unwrap(), b"two");
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        assert!(
            !retry_server
                .requests
                .lock()
                .unwrap()
                .iter()
                .any(|r| r.contains("1.mp4")),
            "保存済みのファイルは取得し直さない"
        );
    }

    #[test]
    fn a_failed_file_removes_the_partial_folder() {
        let api = mock_server(vec![
            (
                "/v4/link/redirector",
                200,
                r#"{"status":"success","data":{"links":["https://mega.nz/file/one#k"]}}"#.into(),
            ),
            (
                "/v4/link/unlock",
                200,
                r#"{"status":"error","error":{"code":"LINK_DOWN","message":"Link is dead"}}"#.into(),
            ),
        ]);
        let fetcher = Fetcher::new(crate::concurrency::DomainLimits::unlimited()).unwrap();
        let dir = tempfile::tempdir().unwrap();
        let err = download(
            &fetcher,
            &config(DebridService::AllDebrid, &api.base),
            "https://mega.nz/folder/eORQSL6L#key",
            dir.path(),
            None,
            &|| false,
            &|_, _| {},
        )
        .unwrap_err()
        .to_string();
        assert!(err.contains("LINK_DOWN"), "{err}");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }
}
