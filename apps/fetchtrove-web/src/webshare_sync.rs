//! WebShareから取得するプロキシの一覧の更新と、プロキシ設定の実行中の`Fetcher`への反映。
//!
//! WebShareのプロキシは契約の更新などで入れ替わるため、起動時と、その後は
//! [`REFRESH_INTERVAL`]ごとに一覧を取り直す。取得できなかった場合は、保存してある
//! 前回の一覧のまま通信を続ける(APIに届かないだけで、プロキシを外して直接通信して
//! しまわないように)。

use std::sync::Arc;
use std::time::Duration;

use fetchtrove::plugin_manager::PluginManager;
use time::OffsetDateTime;
use time::format_description::well_known::Rfc3339;

use crate::app_settings;
use crate::db::Db;

/// 一覧を取り直す間隔。
pub const REFRESH_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

/// WebShareのAPIの接続先。環境変数`FETCHTROVE_WEBSHARE_API_BASE`で差し替えられる
/// (テスト用のモックサーバーへ向けるため)。
fn api_base() -> String {
    std::env::var("FETCHTROVE_WEBSHARE_API_BASE")
        .ok()
        .filter(|v| !v.trim().is_empty())
        .unwrap_or_else(|| fetchtrove::webshare::API_BASE.to_string())
}

/// `api_key`でWebShareからプロキシの一覧(認証情報を含むURL)を取得する。使えるプロキシが
/// 1つも無ければエラー(設定したのに直接通信になってしまわないように)。
pub async fn fetch(api_key: String) -> anyhow::Result<Vec<String>> {
    let base = api_base();
    let proxies = tokio::task::spawn_blocking(move || fetchtrove::webshare::fetch_proxies(&base, &api_key)).await??;
    if proxies.is_empty() {
        anyhow::bail!("WebShareに使えるプロキシがありません(プロキシリストを確認してください)");
    }
    Ok(proxies)
}

/// 今の時刻(RFC 3339)。取得日時として保存する。
pub fn now() -> String {
    OffsetDateTime::now_utc().format(&Rfc3339).unwrap_or_default()
}

/// 保存されているプロキシ設定(手動・WebShare)を、実行中の`Fetcher`へ反映する。
pub async fn apply(db: &Db, manager: &Arc<PluginManager>) -> anyhow::Result<()> {
    let options = app_settings::load_http_options(db).await?;
    let manager = Arc::clone(manager);
    // HTTPクライアントの生成・破棄はブロッキング用スレッドで行う(blockingクライアントは
    // 非同期コンテキストの中では扱えない)。
    tokio::task::spawn_blocking(move || manager.set_http_options(&options)).await??;
    Ok(())
}

/// APIキーが保存されていれば、WebShareから一覧を取り直して保存し、実行中の`Fetcher`へ
/// 反映する。取得した件数を返す(APIキーが無ければ`None`)。
pub async fn refresh(db: &Db, manager: &Arc<PluginManager>) -> anyhow::Result<Option<usize>> {
    let mut webshare = app_settings::get_webshare(db).await?;
    let Some(api_key) = webshare.api_key.clone() else {
        return Ok(None);
    };
    let proxies = fetch(api_key).await?;
    let count = proxies.len();
    webshare.proxies = proxies;
    webshare.fetched_at = Some(now());
    app_settings::set_webshare(db, &webshare).await?;
    apply(db, manager).await?;
    Ok(Some(count))
}

/// 起動直後と、その後[`REFRESH_INTERVAL`]ごとに一覧を取り直すタスクを起動する。
/// 起動時は保存済みの一覧で通信を始め、取り直しは裏で行う(APIの応答を待って起動を
/// 遅らせないため)。
pub fn spawn_periodic(db: Db, manager: Arc<PluginManager>) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(REFRESH_INTERVAL);
        loop {
            interval.tick().await;
            match refresh(&db, &manager).await {
                Ok(Some(count)) => crate::logging::log(&format!("WebShareからプロキシの一覧を取得しました({count}件)")),
                Ok(None) => {}
                Err(e) => crate::logging::log(&format!(
                    "警告: WebShareからプロキシの一覧を取得できませんでした。前回の一覧で続けます: {e}"
                )),
            }
        }
    });
}
