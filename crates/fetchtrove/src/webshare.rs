//! WebShare(<https://www.webshare.io/>)のAPIから、契約しているプロキシの一覧を取得する。
//!
//! `GET /api/v2/proxy/list/?mode=direct`(`Authorization: Token <APIキー>`)を、`next`が
//! 無くなるまでページをたどって読む。WebShare側で検証に失敗している(`valid: false`)
//! プロキシは除く。取得したURLは認証情報を含むので、ログ等には出さないこと
//! (表示には[`crate::http::redact_proxy`]を使う)。

use std::time::Duration;

use reqwest::blocking::Client;
use serde::Deserialize;

/// APIの既定の接続先。
pub const API_BASE: &str = "https://proxy.webshare.io";
/// 1ページに取得する件数(APIの上限以内)。
const PAGE_SIZE: u32 = 100;
/// たどるページ数の上限(`next`が循環するような異常な応答で止まらなくならないため)。
const MAX_PAGES: u32 = 1000;
/// バックボーン接続(`proxy_address`が無いもの)の接続先。
const BACKBONE_HOST: &str = "p.webshare.io";
const TIMEOUT: Duration = Duration::from_secs(30);

#[derive(Deserialize)]
struct Page {
    next: Option<String>,
    results: Vec<Proxy>,
}

#[derive(Deserialize)]
struct Proxy {
    username: String,
    password: String,
    /// 直接接続のIPアドレス。バックボーン接続では`null`。
    proxy_address: Option<String>,
    port: u16,
    #[serde(default = "valid_by_default")]
    valid: bool,
}

fn valid_by_default() -> bool {
    true
}

/// 契約しているプロキシの一覧を、認証情報を含むURL(`http://user:pass@host:port`)で返す。
/// `base`は通常[`API_BASE`](テストでは差し替える)。通信は標準の環境変数(`HTTP_PROXY`等)
/// に従い、取得中の一覧のプロキシは使わない(期限切れのプロキシで取り直せなくなるため)。
pub fn fetch_proxies(base: &str, api_key: &str) -> anyhow::Result<Vec<String>> {
    let client = Client::builder().timeout(TIMEOUT).build()?;
    let mut url = format!(
        "{}/api/v2/proxy/list/?mode=direct&page=1&page_size={PAGE_SIZE}",
        base.trim_end_matches('/')
    );
    let mut proxies = Vec::new();
    for _ in 0..MAX_PAGES {
        let resp = client
            .get(&url)
            .header(reqwest::header::AUTHORIZATION, format!("Token {}", api_key.trim()))
            .send()
            .map_err(|e| anyhow::anyhow!("WebShareのAPIに接続できません: {e}"))?;
        let status = resp.status();
        if status.as_u16() == 401 || status.as_u16() == 403 {
            anyhow::bail!("WebShareのAPIキーが正しくありません(HTTP {status})");
        }
        if !status.is_success() {
            anyhow::bail!("WebShareのAPIがエラーを返しました(HTTP {status})");
        }
        let body = resp
            .bytes()
            .map_err(|e| anyhow::anyhow!("WebShareのAPIの応答を受信できません: {e}"))?;
        let page: Page =
            serde_json::from_slice(&body).map_err(|e| anyhow::anyhow!("WebShareのAPIの応答を解釈できません: {e}"))?;
        for proxy in page.results.into_iter().filter(|p| p.valid) {
            let host = proxy.proxy_address.as_deref().unwrap_or(BACKBONE_HOST);
            let url = crate::http::HttpOptions::proxy_url_with_credentials(
                &format!("http://{host}:{}", proxy.port),
                Some(&proxy.username),
                Some(&proxy.password),
            )?;
            proxies.push(url.trim_end_matches('/').to_string());
        }
        match page.next {
            Some(next) if !next.is_empty() => url = next,
            _ => return Ok(proxies),
        }
    }
    anyhow::bail!("WebShareのプロキシ一覧のページが多すぎます({MAX_PAGES}ページ以上)")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;
    use std::sync::{Arc, Mutex};

    /// リクエストのたびに、`pages(サーバーのURL)`の応答を順に返すサーバー。受け取った
    /// リクエストの先頭部分を記録する。
    fn serve(pages: impl FnOnce(&str) -> Vec<(u16, String)>) -> (String, Arc<Mutex<Vec<String>>>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://127.0.0.1:{}", listener.local_addr().unwrap().port());
        let pages = pages(&base);
        let seen = Arc::new(Mutex::new(Vec::new()));
        let recorded = Arc::clone(&seen);
        std::thread::spawn(move || {
            for (stream, (status, body)) in listener.incoming().zip(pages) {
                let mut stream = stream.unwrap();
                let mut buf = [0u8; 4096];
                let n = stream.read(&mut buf).unwrap_or(0);
                recorded
                    .lock()
                    .unwrap()
                    .push(String::from_utf8_lossy(&buf[..n]).to_string());
                let _ = stream.write_all(
                    format!(
                        "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                );
            }
        });
        (base, seen)
    }

    #[test]
    fn all_pages_are_read_and_invalid_proxies_are_left_out() {
        let (base, seen) = serve(|base| {
            vec![
                (
                    200,
                    format!(
                        r#"{{"count":3,"next":"{base}/api/v2/proxy/list/?mode=direct&page=2&page_size=100","previous":null,"results":[
                            {{"username":"u1","password":"p@1","proxy_address":"1.2.3.4","port":8080,"valid":true,"country_code":"JP"}},
                            {{"username":"u2","password":"p2","proxy_address":"5.6.7.8","port":8081,"valid":false}}]}}"#
                    ),
                ),
                (
                    200,
                    r#"{"count":3,"next":null,"previous":null,"results":[
                        {"username":"u3","password":"p3","proxy_address":null,"port":9000,"valid":true}]}"#
                        .to_string(),
                ),
            ]
        });

        let proxies = fetch_proxies(&base, " key123 ").unwrap();
        assert_eq!(
            proxies,
            vec!["http://u1:p%401@1.2.3.4:8080", "http://u3:p3@p.webshare.io:9000"]
        );
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2);
        assert!(seen[0].starts_with("GET /api/v2/proxy/list/?mode=direct&page=1&page_size=100 "));
        assert!(seen[1].starts_with("GET /api/v2/proxy/list/?mode=direct&page=2&page_size=100 "));
        assert!(
            seen[0]
                .lines()
                .any(|l| l.eq_ignore_ascii_case("authorization: Token key123")),
            "{}",
            seen[0]
        );
    }

    #[test]
    fn a_wrong_api_key_is_reported_as_such() {
        let (base, _) = serve(|_| vec![(401, r#"{"detail":"Invalid token."}"#.to_string())]);
        let err = fetch_proxies(&base, "wrong").unwrap_err().to_string();
        assert!(err.contains("APIキーが正しくありません"), "{err}");
    }
}
