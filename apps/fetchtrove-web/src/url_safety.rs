//! タスクに保存する収集対象URLが、社内ネットワーク/localhost等への
//! リクエストに悪用されないかを検証する(SSRF対策)。
//!
//! `scraper-generic`プラグインは(`domains`が`*`で)任意のURLを無条件に受け付ける
//! ため、ログイン済みユーザー(招待制で複数人に使わせる設計)が
//! `http://127.0.0.1:...` や `http://192.168.x.x:...` のような社内/
//! ローカルアドレスをタスクのURLとして保存すると、サーバー自身に代理で
//! リクエストを送らせ、結果をcbzとして手元に持ち出せてしまう。
//!
//! ⚠️ ここでの検証はタスク作成/更新時の1回限りで、実際にスクレイピング
//! リクエストを送る時点では再検証しない。ドメイン名を後から社内アドレスへ
//! 向け直す(DNS rebinding)攻撃までは防げない — その対策にはホスト側の
//! HTTPクライアント(`fetchtrove::http::Fetcher`)自体に接続先アドレスの
//! 検証を組み込む必要があり、今回のスコープ外。

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, ToSocketAddrs};

/// スキームがhttp/httpsであること、かつホストの解決先が全てグローバルに
/// 到達可能なアドレスであることを確認する。問題があれば利用者向けの
/// 日本語メッセージを返す。
pub async fn validate_public_url(raw_url: &str) -> Result<(), String> {
    let parsed = url::Url::parse(raw_url).map_err(|e| format!("URLの形式が不正です: {e}"))?;

    match parsed.scheme() {
        "http" | "https" => {}
        other => return Err(format!("対応していないURLスキームです(http/httpsのみ): {other}")),
    }

    let host = parsed
        .host()
        .ok_or_else(|| "URLにホスト名がありません".to_string())?
        .to_owned();

    match host {
        url::Host::Ipv4(ip) => reject_if_non_public_v4(ip),
        url::Host::Ipv6(ip) => reject_if_non_public_v6(ip),
        url::Host::Domain(domain) => {
            let domain = domain.to_string();
            let port = parsed.port_or_known_default().unwrap_or(80);
            // DNS解決はブロッキングI/Oなので専用スレッドで行う。
            let addrs = tokio::task::spawn_blocking(move || (domain.as_str(), port).to_socket_addrs())
                .await
                .map_err(|e| format!("内部エラー: {e}"))?
                .map_err(|e| format!("ホスト名を解決できませんでした: {e}"))?;

            let mut any = false;
            for addr in addrs {
                any = true;
                match addr.ip() {
                    IpAddr::V4(ip) => reject_if_non_public_v4(ip)?,
                    IpAddr::V6(ip) => reject_if_non_public_v6(ip)?,
                }
            }
            if !any {
                return Err("ホスト名の解決結果が空でした".to_string());
            }
            Ok(())
        }
    }
}

fn reject_if_non_public_v4(ip: Ipv4Addr) -> Result<(), String> {
    let octets = ip.octets();
    let is_shared_cgnat = octets[0] == 100 && (64..=127).contains(&octets[1]); // 100.64.0.0/10
    let is_reserved = octets[0] >= 240; // 240.0.0.0/4 (255.255.255.255含む)
    if ip.is_private()
        || ip.is_loopback()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_documentation()
        || ip.is_multicast()
        || is_shared_cgnat
        || is_reserved
    {
        return Err(format!("プライベート/予約済みアドレスは指定できません: {ip}"));
    }
    Ok(())
}

fn reject_if_non_public_v6(ip: Ipv6Addr) -> Result<(), String> {
    if ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() {
        return Err(format!("プライベート/予約済みアドレスは指定できません: {ip}"));
    }
    if let Some(mapped) = ip.to_ipv4_mapped() {
        return reject_if_non_public_v4(mapped);
    }
    let seg0 = ip.segments()[0];
    if seg0 & 0xfe00 == 0xfc00 {
        // fc00::/7 (unique local address)
        return Err(format!("プライベート/予約済みアドレスは指定できません: {ip}"));
    }
    if seg0 & 0xffc0 == 0xfe80 {
        // fe80::/10 (link-local)
        return Err(format!("プライベート/予約済みアドレスは指定できません: {ip}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn rejects_loopback_and_private_ip_literals() {
        assert!(validate_public_url("http://127.0.0.1/x").await.is_err());
        assert!(
            validate_public_url("http://localhost/x").await.is_err(),
            "localhostは127.0.0.1に解決される"
        );
        assert!(validate_public_url("http://192.168.1.1/x").await.is_err());
        assert!(validate_public_url("http://10.0.0.5/x").await.is_err());
        assert!(validate_public_url("http://169.254.1.1/x").await.is_err());
        assert!(validate_public_url("http://[::1]/x").await.is_err());
    }

    #[tokio::test]
    async fn rejects_unsupported_scheme_and_bad_url() {
        assert!(validate_public_url("ftp://example.com/x").await.is_err());
        assert!(validate_public_url("not a url").await.is_err());
        assert!(validate_public_url("file:///etc/passwd").await.is_err());
    }

    #[tokio::test]
    async fn accepts_a_public_ip_literal() {
        // 8.8.8.8 (Google Public DNS) はグローバルアドレスなので許可される。
        assert!(validate_public_url("http://8.8.8.8/x").await.is_ok());
    }
}
