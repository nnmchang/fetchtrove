//! Web UIからのプラグインの導入元(GitHubのリリース)。
//!
//! プラグインのリポジトリは、最新のリリースに`.wasm`を添付しておく(1つのリポジトリに
//! 複数のプラグインがあれば、その数だけ)。ここではその`.wasm`の一覧と中身を取得するだけで、プラグインとして読み込めるかの確認と配置は
//! [`crate::plugin_manager::PluginManager::install`]が行う。

use std::io::Read;

use anyhow::{Context, bail};
use reqwest::StatusCode;
use reqwest::blocking::Response;
use reqwest::header::{ACCEPT, AUTHORIZATION, USER_AGENT};
use serde::Deserialize;

use crate::http::Fetcher;
use crate::tools::sha256_hex;

/// GitHubのAPI。
pub const GITHUB_API: &str = "https://api.github.com";

/// 導入できる`.wasm`の大きさの上限(Go/Python製は言語のランタイムを含むので大きめ)。
pub const MAX_WASM_BYTES: usize = 64 * 1024 * 1024;

/// リリースの情報(JSON)の大きさの上限。
const MAX_JSON_BYTES: usize = 4 * 1024 * 1024;

/// 画面で入力されたリポジトリ(`owner/name`か、GitHubのページのURL)を`owner/name`にする。
pub fn parse_repo(input: &str) -> Option<String> {
    let input = input.trim();
    let path = ["https://github.com/", "http://github.com/", "github.com/"]
        .iter()
        .find_map(|prefix| input.strip_prefix(prefix));
    let mut parts = path.unwrap_or(input).trim_end_matches('/').split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    // URLならリリースのページ等の続きがあってもよい。
    if path.is_none() && parts.next().is_some() {
        return None;
    }
    let name = name.strip_suffix(".git").unwrap_or(name);
    let valid = |s: &str| {
        !s.is_empty()
            && s.len() <= 100
            && !s.chars().all(|c| c == '.')
            && s.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
    };
    (valid(owner) && valid(name)).then(|| format!("{owner}/{name}"))
}

/// 取得したリリース。
#[derive(Debug)]
pub struct Release {
    pub tag: String,
    /// 取得した`.wasm`のファイル名。
    pub asset: String,
    pub wasm: Vec<u8>,
}

/// リリースに添付された`.wasm`の一覧。
#[derive(Debug, PartialEq, Eq)]
pub struct ReleaseAssets {
    pub tag: String,
    /// ファイル名(1つ以上)。
    pub assets: Vec<String>,
}

#[derive(Deserialize)]
struct ReleaseJson {
    tag_name: String,
    #[serde(default)]
    assets: Vec<AssetJson>,
}

#[derive(Deserialize)]
struct AssetJson {
    name: String,
    url: String,
    /// `sha256:<16進>`。
    digest: Option<String>,
}

/// `repo`(`owner/name`)の最新のリリースの情報を読む。添付は`.wasm`だけを残し、1つも
/// 無ければエラーにする。
fn latest_release(fetcher: &Fetcher, api_base: &str, repo: &str, token: Option<&str>) -> anyhow::Result<ReleaseJson> {
    let url = format!("{api_base}/repos/{repo}/releases/latest");
    let resp = get(fetcher, &url, "application/vnd.github+json", token)?;
    check_status(&resp, repo, token.is_some())?;
    let mut release: ReleaseJson = serde_json::from_slice(&read_limited(resp, MAX_JSON_BYTES)?)
        .map_err(|e| anyhow::anyhow!("GitHubの応答を解釈できません: {e}"))?;
    release
        .assets
        .retain(|a| a.name.to_ascii_lowercase().ends_with(".wasm"));
    if release.assets.is_empty() {
        bail!(
            "{repo}のリリース{}に、プラグイン(.wasm)が添付されていません",
            release.tag_name
        );
    }
    Ok(release)
}

/// `repo`の最新のリリースに添付された`.wasm`の一覧。引数は[`fetch_latest`]と同じ。
pub fn list_latest(
    fetcher: &Fetcher,
    api_base: &str,
    repo: &str,
    token: Option<&str>,
) -> anyhow::Result<ReleaseAssets> {
    let release = latest_release(fetcher, api_base.trim_end_matches('/'), repo, token)?;
    Ok(ReleaseAssets {
        tag: release.tag_name,
        assets: release.assets.into_iter().map(|a| a.name).collect(),
    })
}

/// `repo`(`owner/name`)の最新のリリースから`.wasm`を取得する。`asset`はそのファイル名で、
/// 添付が1つだけなら省略できる。`token`は非公開のリポジトリを読むためのアクセストークンで、
/// `api_base`(通常は[`GITHUB_API`])にだけ送る。
pub fn fetch_latest(
    fetcher: &Fetcher,
    api_base: &str,
    repo: &str,
    asset: Option<&str>,
    token: Option<&str>,
) -> anyhow::Result<Release> {
    let api_base = api_base.trim_end_matches('/');
    let mut release = latest_release(fetcher, api_base, repo, token)?;
    let index = match asset {
        Some(name) => release.assets.iter().position(|a| a.name == name).with_context(|| {
            format!(
                "{repo}のリリース{}に{name}がありません。「GitHubリポジトリから導入」で選び直してください",
                release.tag_name
            )
        })?,
        None if release.assets.len() == 1 => 0,
        None => bail!(
            "{repo}のリリース{}に.wasmが複数あります。「GitHubリポジトリから導入」で、使うものを選んでください",
            release.tag_name
        ),
    };
    let asset = release.assets.swap_remove(index);
    if !asset.url.starts_with(&format!("{api_base}/")) {
        bail!("GitHubの応答に、想定外の取得先が含まれています: {}", asset.url);
    }
    // 添付の本体は別のホストへリダイレクトされる(reqwestは別ホストへはトークンを送らない)。
    let resp = get(fetcher, &asset.url, "application/octet-stream", token)?;
    check_status(&resp, repo, token.is_some())?;
    let bytes = read_limited(resp, MAX_WASM_BYTES)?;
    if let Some(expected) = asset.digest.as_deref().and_then(|d| d.strip_prefix("sha256:")) {
        let actual = sha256_hex(&bytes);
        if !actual.eq_ignore_ascii_case(expected) {
            bail!(
                "ダウンロードした{}のチェックサムが一致しません(期待値 {expected}、実際 {actual})",
                asset.name
            );
        }
    }
    Ok(Release {
        tag: release.tag_name,
        asset: asset.name,
        wasm: bytes,
    })
}

fn get(fetcher: &Fetcher, url: &str, accept: &str, token: Option<&str>) -> anyhow::Result<Response> {
    let mut request = fetcher
        .client_for(url)?
        .get(url)
        .header(ACCEPT, accept)
        .header(USER_AGENT, "fetchtrove");
    if let Some(token) = token {
        request = request.header(AUTHORIZATION, format!("Bearer {token}"));
    }
    request
        .send()
        .map_err(|e| anyhow::anyhow!("GitHubに接続できません: {e}"))
}

fn check_status(resp: &Response, repo: &str, has_token: bool) -> anyhow::Result<()> {
    let status = resp.status();
    match status {
        s if s.is_success() => Ok(()),
        StatusCode::NOT_FOUND if has_token => bail!(
            "{repo}のリリースが見つかりません。リポジトリの名前と、リリースがあるか、登録したアクセストークンでこのリポジトリを読めるかを確認してください"
        ),
        StatusCode::NOT_FOUND => bail!(
            "{repo}のリリースが見つかりません。リポジトリの名前と、リリースがあるかを確認してください。非公開のリポジトリなら、GitHubのアクセストークンの登録が必要です"
        ),
        StatusCode::UNAUTHORIZED => bail!("登録したGitHubのアクセストークンが正しくないか、期限が切れています"),
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => bail!(
            "GitHubに拒否されました(HTTP {})。回数の制限に達したか、アクセストークンの権限が足りません。時間をおいて試してください",
            status.as_u16()
        ),
        _ => bail!("GitHubがエラーを返しました(HTTP {})", status.as_u16()),
    }
}

fn read_limited(resp: Response, limit: usize) -> anyhow::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    resp.take(limit as u64 + 1)
        .read_to_end(&mut bytes)
        .context("GitHubの応答を受信できません")?;
    if bytes.len() > limit {
        bail!("ファイルが大きすぎます({}MBまで)", limit / 1024 / 1024);
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::concurrency::DomainLimits;
    use crate::http::HttpOptions;
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    #[test]
    fn a_repository_can_be_given_as_a_name_or_a_url() {
        for input in [
            "alice/plugin.x",
            " alice/plugin.x ",
            "https://github.com/alice/plugin.x",
            "https://github.com/alice/plugin.x.git",
            "github.com/alice/plugin.x/releases/tag/v1",
        ] {
            assert_eq!(parse_repo(input).as_deref(), Some("alice/plugin.x"), "{input}");
        }
        for input in [
            "",
            "alice",
            "alice/",
            "a/b/c",
            "alice/..",
            "alice/x?y=1",
            "https://example.com/alice/plugin",
        ] {
            assert_eq!(parse_repo(input), None, "{input}");
        }
    }

    /// `routes(サーバーのURL)`のとおりに応答するサーバー。受け取ったリクエストを記録する。
    fn serve(routes: impl FnOnce(&str) -> Vec<(&'static str, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let routes = routes(&base);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                let request = String::from_utf8_lossy(&buf[..n]).to_ascii_lowercase();
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                recorded.lock().unwrap().push(request);
                let (status, body) = match routes.iter().find(|(p, _)| *p == path) {
                    Some((_, body)) => ("200 OK", body.as_str()),
                    None => ("404 Not Found", ""),
                };
                let _ = write!(
                    stream,
                    "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        (base, seen)
    }

    fn fetcher() -> Arc<Fetcher> {
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        fetcher.set_min_interval_ms(0);
        fetcher
    }

    fn release(assets: &str) -> String {
        format!(r#"{{"tag_name":"v1.2.0","assets":[{assets}]}}"#)
    }

    #[test]
    fn the_only_wasm_of_the_latest_release_is_downloaded_with_the_token() {
        let digest = sha256_hex(b"wasm!");
        let (base, seen) = serve(|base| {
            let asset =
                |name: &str| format!(r#"{{"name":"{name}","url":"{base}/asset/1","digest":"sha256:{digest}"}}"#);
            vec![
                (
                    "/repos/a/b/releases/latest",
                    release(&format!("{},{}", asset("README.txt"), asset("x.wasm"))),
                ),
                ("/asset/1", "wasm!".into()),
            ]
        });
        let got = fetch_latest(&fetcher(), &base, "a/b", None, Some("secret")).unwrap();
        assert_eq!((got.tag.as_str(), got.asset.as_str()), ("v1.2.0", "x.wasm"));
        assert_eq!(got.wasm, b"wasm!");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen.iter().all(|r| r.contains("authorization: bearer secret")));
    }

    #[test]
    fn a_plugin_can_be_chosen_from_a_release_with_several() {
        let (base, _) = serve(|base| {
            let asset = |name: &str| format!(r#"{{"name":"{name}","url":"{base}/asset/{name}"}}"#);
            let assets = ["x.wasm", "notes.txt", "y.wasm"].map(asset).join(",");
            vec![
                ("/repos/a/b/releases/latest", release(&assets)),
                ("/asset/x.wasm", "X".into()),
                ("/asset/y.wasm", "Y".into()),
            ]
        });
        let listed = list_latest(&fetcher(), &base, "a/b", None).unwrap();
        assert_eq!(
            (listed.tag.as_str(), listed.assets),
            ("v1.2.0", vec!["x.wasm".into(), "y.wasm".into()])
        );
        let fetch = |asset| fetch_latest(&fetcher(), &base, "a/b", Some(asset), None);
        let got = fetch("y.wasm").unwrap();
        assert_eq!((got.asset.as_str(), got.wasm.as_slice()), ("y.wasm", b"Y".as_slice()));
        for missing in ["z.wasm", "notes.txt"] {
            let error = fetch(missing).unwrap_err().to_string();
            assert!(error.contains(&format!("{missing}がありません")), "{error}");
        }
    }

    #[test]
    fn unusable_releases_are_explained() {
        let (base, seen) = serve(|base| {
            let asset = |name: &str, url: &str| format!(r#"{{"name":"{name}","url":"{url}","digest":"sha256:00"}}"#);
            let own = format!("{base}/asset/1");
            vec![
                ("/repos/a/none/releases/latest", release("")),
                (
                    "/repos/a/two/releases/latest",
                    release(&format!("{},{}", asset("x.wasm", &own), asset("y.wasm", &own))),
                ),
                ("/repos/a/bad/releases/latest", release(&asset("x.wasm", &own))),
                (
                    "/repos/a/elsewhere/releases/latest",
                    release(&asset("x.wasm", "http://elsewhere.example/x")),
                ),
                ("/asset/1", "wasm!".into()),
            ]
        });
        let error = |repo: &str, token| {
            fetch_latest(&fetcher(), &base, repo, None, token)
                .unwrap_err()
                .to_string()
        };
        assert!(error("a/none", None).contains("添付されていません"));
        let listing = list_latest(&fetcher(), &base, "a/none", None).unwrap_err().to_string();
        assert!(listing.contains("添付されていません"));
        assert!(error("a/two", None).contains("複数"));
        assert!(error("a/bad", None).contains("チェックサム"));
        assert!(error("a/elsewhere", Some("secret")).contains("想定外の取得先"));
        assert!(error("a/missing", None).contains("アクセストークンの登録が必要"));
        assert!(error("a/missing", Some("secret")).contains("登録したアクセストークンで"));
        assert!(!seen.lock().unwrap().iter().any(|r| r.contains("elsewhere.example")));
    }
}
