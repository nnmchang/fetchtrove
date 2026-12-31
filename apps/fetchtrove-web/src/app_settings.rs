//! サーバー全体で1つだけ持つ設定(`app_settings`テーブル、常に`id=1`の
//! 1行だけ)。ユーザーごとの設定(`settings.rs`のビューア設定等)とは別。
//!
//! 持っているのは次の3種類。
//!
//! - ダウンロードのリクエスト間隔(ミリ秒)。`AppState::min_interval_ms`
//!   (`Arc<AtomicU64>`)にキャッシュしておき、ワーカースレッドはそちらを毎回読むため、
//!   この値自体はDBへの永続化・起動時の読み込みにしか使わない。
//! - すべての外部通信に使うプロキシ([`ProxySettings`])と、WebShareから取得する
//!   プロキシ([`WebshareSettings`])。実際の適用は`PluginManager::set_http_options`
//!   (共有の`Fetcher`)が担うため、DBは永続化と起動時の読み込み用。
//! - yt-dlpで取得する動画の画質の上限。実際の適用は
//!   `PluginManager::set_yt_dlp_max_height`が担う。
//! - 一覧のページを先読みする数の上限。実際の適用は`PluginManager::set_listing_prefetch`が担う。
//! - 全ホスト合計の同時リクエスト数の上限。実際の適用は`Fetcher::set_max_requests`が担う。
//! - 外部リンク(Mega等)のダウンロードに使うデブリッドサービス([`DebridSettings`])。
//! - 非公開のリポジトリからプラグインを導入するための、GitHubのアクセストークン。

use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;

use fetchtrove::debrid::{DebridConfig, DebridService};
use fetchtrove::http::HttpOptions;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "app_settings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i32,
        pub min_interval_ms: i64,
        /// プロキシのURL(パスワードを含まない`scheme://[user@]host:port`)の改行区切り。
        /// NULLなら画面からは未設定。
        pub proxy_url: Option<String>,
        pub proxy_username: Option<String>,
        /// プロキシへの接続に使うため、ハッシュ化せず保存している(APIからは返さない)。
        pub proxy_password: Option<String>,
        /// プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式)。
        pub no_proxy: Option<String>,
        /// yt-dlpで取得する動画の画質の上限(縦のピクセル数)。NULLなら上限なし。
        pub ytdlp_max_height: Option<i32>,
        /// 保存先フォルダのテンプレートの既定値。NULLなら組み込みの既定値。
        pub default_folder_template: Option<String>,
        /// デブリッドサービス(`fetchtrove::debrid::DebridService::as_str`)。NULLなら未設定。
        pub debrid_service: Option<String>,
        /// デブリッドサービスのAPIキー。サービスへの認証に使うため、ハッシュ化せず保存している
        /// (APIからは返さない)。
        pub debrid_api_key: Option<String>,
        /// 同時実行数の上限をプロキシごとに数えるか(`0`ならホスト全体の合計)。
        pub per_proxy_concurrency: i32,
        /// WebShareのAPIキー。APIへの認証に使うため、ハッシュ化せず保存している(APIからは返さない)。
        pub webshare_api_key: Option<String>,
        /// WebShareから最後に取得したプロキシ(認証情報を含むURL)の改行区切り。
        pub webshare_proxies: Option<String>,
        /// WebShareから最後に取得した日時(RFC 3339)。
        pub webshare_fetched_at: Option<String>,
        /// 一覧のページを先読みする数の上限。NULLなら既定値
        /// (`fetchtrove::plugin_manager::DEFAULT_LISTING_PREFETCH`)。
        pub listing_prefetch: Option<i32>,
        /// 全ホスト合計の同時リクエスト数の上限。NULLなら起動時の値(環境変数
        /// `SCRAPER_MAX_REQUESTS`、無ければ`fetchtrove::http::DEFAULT_MAX_REQUESTS`)。
        pub max_requests: Option<i32>,
        /// プラグインの導入に使うGitHubのアクセストークン。APIへの認証に使うため、ハッシュ化せず
        /// 保存している(APIからは返さない)。
        pub github_token: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Entity as AppSettingsEntity};

const ROW_ID: i32 = 1;
/// テーブルが空(初回起動)の場合の既定値。`db.rs`の`CREATE TABLE`の
/// `DEFAULT`とも一致させている。
const DEFAULT_MIN_INTERVAL_MS: i64 = 1000;

/// 現在のダウンロードリクエスト間隔(ミリ秒)を取得する。行がまだ無ければ
/// (初回起動、UPSERTがまだ一度も走っていない)既定値を返す。
pub async fn get_min_interval_ms(db: &Db) -> Result<u64, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row.map(|m| m.min_interval_ms).unwrap_or(DEFAULT_MIN_INTERVAL_MS).max(0) as u64)
}

/// ダウンロードリクエスト間隔(ミリ秒)を保存する。呼び出し側
/// (`handlers/app_settings.rs`)は、保存に成功したら`AppState`の
/// キャッシュ値(`Arc<AtomicU64>`)も合わせて更新すること
/// (ワーカースレッドは起動のたびにDBを読み直したりしないため)。
pub async fn set_min_interval_ms(db: &Db, ms: u64) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        min_interval_ms: Set(ms as i64),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::MinIntervalMs)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 管理者が画面から設定した、すべての外部通信に使うプロキシ。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ProxySettings {
    /// `scheme://[user@]host:port`(パスワードは含まない)。複数あればリクエストごとに使い分ける。
    /// 空ならプロキシ無し(画面からは未設定)。
    pub urls: Vec<String>,
    /// 共通のユーザー名(URLにユーザー名が無いプロキシに使う)。
    pub username: Option<String>,
    /// 共通のパスワード(すべてのプロキシに使う)。
    pub password: Option<String>,
    /// プロキシを使わないホストの一覧(`NO_PROXY`と同じ書式)。
    pub no_proxy: Option<String>,
    /// 同時実行数の上限をプロキシごとに数える(`false`ならホスト全体の合計)。
    pub per_proxy_concurrency: bool,
}

impl ProxySettings {
    /// 手動で設定したプロキシの、認証情報を組み込んだURLの一覧。URLが不正ならエラー。
    pub fn proxy_urls(&self) -> anyhow::Result<Vec<String>> {
        self.urls
            .iter()
            .map(|url| {
                let parsed =
                    url::Url::parse(url).map_err(|e| anyhow::anyhow!("プロキシのURLが不正です({url}): {e}"))?;
                // URLにユーザー名があればそれを、無ければ共通のユーザー名を使う。
                let own = urlencoding::decode(parsed.username())
                    .map(|u| u.into_owned())
                    .unwrap_or_else(|_| parsed.username().to_string());
                let username = Some(own).filter(|u| !u.is_empty()).or_else(|| self.username.clone());
                HttpOptions::proxy_url_with_credentials(url, username.as_deref(), self.password.as_deref())
            })
            .collect()
    }
}

/// WebShareから取得するプロキシの設定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WebshareSettings {
    /// `None`ならWebShareは使わない。
    pub api_key: Option<String>,
    /// 最後に取得したプロキシ(認証情報を含むURL)。
    pub proxies: Vec<String>,
    /// 最後に取得した日時(RFC 3339)。
    pub fetched_at: Option<String>,
}

/// 実際に`Fetcher`へ渡す設定にする。画面から設定したプロキシとWebShareから取得した
/// プロキシを合わせて使い、どちらも無ければ環境変数(`FETCHTROVE_PROXY`/
/// `FETCHTROVE_NO_PROXY`。それも無ければreqwest標準の`HTTP_PROXY`等)に従う。
/// 手動のプロキシのURLが不正ならエラー。
pub fn effective_http_options(proxy: &ProxySettings, webshare: &WebshareSettings) -> anyhow::Result<HttpOptions> {
    let mut proxies = proxy.proxy_urls()?;
    proxies.extend(webshare.proxies.iter().cloned());
    let mut options = if proxies.is_empty() {
        HttpOptions::from_env()
    } else {
        HttpOptions {
            proxies,
            no_proxy: proxy.no_proxy.clone(),
            ..HttpOptions::default()
        }
    };
    options.per_proxy_concurrency |= proxy.per_proxy_concurrency;
    Ok(options)
}

/// 保存されている設定から、[`effective_http_options`]を作る。
pub async fn load_http_options(db: &Db) -> anyhow::Result<HttpOptions> {
    effective_http_options(&get_proxy(db).await?, &get_webshare(db).await?)
}

/// 空文字は未設定として扱う。
fn non_empty(value: Option<String>) -> Option<String> {
    value.map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
}

/// 改行区切りの一覧を読む(空行は除く)。
fn lines(value: Option<String>) -> Vec<String> {
    value
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .map(str::to_string)
        .collect()
}

/// 一覧を改行区切りで保存する形にする(空ならNULL)。
fn join_lines(values: &[String]) -> Option<String> {
    (!values.is_empty()).then(|| values.join("\n"))
}

/// 保存されているプロキシ設定を取得する(行が無ければ全て未設定)。
pub async fn get_proxy(db: &Db) -> Result<ProxySettings, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .map(|m| ProxySettings {
            urls: lines(m.proxy_url),
            username: non_empty(m.proxy_username),
            password: m.proxy_password.filter(|p| !p.is_empty()),
            no_proxy: non_empty(m.no_proxy),
            per_proxy_concurrency: m.per_proxy_concurrency != 0,
        })
        .unwrap_or_default())
}

/// プロキシ設定を保存する(リクエスト間隔など他の設定には触れない)。呼び出し側
/// (`handlers/app_settings.rs`)は、保存の前にURLを検証し、保存後は
/// `PluginManager::set_http_options`で実行中の`Fetcher`にも反映すること。
pub async fn set_proxy(db: &Db, proxy: &ProxySettings) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        proxy_url: Set(join_lines(&proxy.urls)),
        proxy_username: Set(proxy.username.clone()),
        proxy_password: Set(proxy.password.clone()),
        no_proxy: Set(proxy.no_proxy.clone()),
        per_proxy_concurrency: Set(i32::from(proxy.per_proxy_concurrency)),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_columns([
                    entity::Column::ProxyUrl,
                    entity::Column::ProxyUsername,
                    entity::Column::ProxyPassword,
                    entity::Column::NoProxy,
                    entity::Column::PerProxyConcurrency,
                ])
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 保存されているWebShareの設定を取得する(行が無ければ未設定)。
pub async fn get_webshare(db: &Db) -> Result<WebshareSettings, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .map(|m| WebshareSettings {
            api_key: non_empty(m.webshare_api_key),
            proxies: lines(m.webshare_proxies),
            fetched_at: non_empty(m.webshare_fetched_at),
        })
        .unwrap_or_default())
}

/// WebShareの設定を保存する(他の設定には触れない)。呼び出し側は保存後、
/// `PluginManager::set_http_options`で実行中の`Fetcher`にも反映すること。
pub async fn set_webshare(db: &Db, webshare: &WebshareSettings) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        webshare_api_key: Set(webshare.api_key.clone()),
        webshare_proxies: Set(join_lines(&webshare.proxies)),
        webshare_fetched_at: Set(webshare.fetched_at.clone()),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_columns([
                    entity::Column::WebshareApiKey,
                    entity::Column::WebshareProxies,
                    entity::Column::WebshareFetchedAt,
                ])
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 一覧のページを先読みする数の上限。未設定なら既定値。
pub async fn get_listing_prefetch(db: &Db) -> Result<usize, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .and_then(|m| m.listing_prefetch)
        .and_then(|n| usize::try_from(n).ok())
        .unwrap_or(fetchtrove::plugin_manager::DEFAULT_LISTING_PREFETCH))
}

/// 一覧の先読み数の上限を保存する(他の設定には触れない)。呼び出し側は値の範囲を
/// 確かめ、保存後は`PluginManager::set_listing_prefetch`で実行中の設定にも反映すること。
pub async fn set_listing_prefetch(db: &Db, limit: usize) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        listing_prefetch: Set(Some(limit as i32)),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::ListingPrefetch)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 全ホスト合計の同時リクエスト数の上限。`None`なら未設定(起動時の値のまま使う)。
pub async fn get_max_requests(db: &Db) -> Result<Option<usize>, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .and_then(|m| m.max_requests)
        .and_then(|n| usize::try_from(n).ok())
        .filter(|&n| n > 0))
}

/// 全ホスト合計の同時リクエスト数の上限を保存する(他の設定には触れない)。呼び出し側は
/// 値の範囲を確かめ、保存後は`Fetcher::set_max_requests`で実行中の設定にも反映すること。
pub async fn set_max_requests(db: &Db, limit: usize) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        max_requests: Set(Some(limit as i32)),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::MaxRequests)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// yt-dlpで取得する動画の画質の上限(縦のピクセル数)。`None`なら上限なし(最高画質)。
pub async fn get_ytdlp_max_height(db: &Db) -> Result<Option<u32>, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row.and_then(|m| m.ytdlp_max_height).and_then(|h| u32::try_from(h).ok()))
}

/// yt-dlpの画質の上限を保存する(他の設定には触れない)。呼び出し側は保存後、
/// `PluginManager::set_yt_dlp_max_height`で実行中の設定にも反映すること。
pub async fn set_ytdlp_max_height(db: &Db, max_height: Option<u32>) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        ytdlp_max_height: Set(max_height.map(|h| h as i32)),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::YtdlpMaxHeight)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// プラグインの導入に使うGitHubのアクセストークン(未登録なら`None`)。
pub async fn get_github_token(db: &Db) -> Result<Option<String>, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row.and_then(|m| m.github_token).filter(|t| !t.is_empty()))
}

/// GitHubのアクセストークンを保存する(`None`なら削除。他の設定には触れない)。
pub async fn set_github_token(db: &Db, token: Option<String>) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        github_token: Set(token),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::GithubToken)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 保存先フォルダのテンプレートの既定値(`fetchtrove::folder_template`)。
/// `None`なら未設定(組み込みの既定値を使う)。空文字は「出力先の直下」を表す設定値。
pub async fn get_default_folder_template(db: &Db) -> Result<Option<String>, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row.and_then(|m| m.default_folder_template))
}

/// 保存先フォルダのテンプレートの既定値を保存する(他の設定には触れない)。呼び出し側は
/// 保存後、`PluginManager::set_default_folder_template`で実行中の設定にも反映すること。
pub async fn set_default_folder_template(db: &Db, template: Option<String>) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        default_folder_template: Set(template),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_column(entity::Column::DefaultFolderTemplate)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 外部リンク(Mega等)のダウンロードに使うデブリッドサービスの設定。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DebridSettings {
    pub service: Option<DebridService>,
    pub api_key: Option<String>,
}

impl DebridSettings {
    /// サービスとAPIキーの両方が設定されていれば、ダウンロードに使う設定を返す。
    pub fn config(&self) -> Option<DebridConfig> {
        Some(DebridConfig::new(self.service?, self.api_key.clone()?))
    }
}

pub async fn get_debrid(db: &Db) -> Result<DebridSettings, DbErr> {
    let row = AppSettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .map(|m| DebridSettings {
            service: m.debrid_service.as_deref().and_then(DebridService::parse),
            api_key: non_empty(m.debrid_api_key),
        })
        .unwrap_or_default())
}

/// デブリッドサービスの設定を保存する(他の設定には触れない)。
pub async fn set_debrid(db: &Db, debrid: &DebridSettings) -> Result<(), DbErr> {
    let am = ActiveModel {
        id: Set(ROW_ID),
        debrid_service: Set(debrid.service.map(|s| s.as_str().to_string())),
        debrid_api_key: Set(debrid.api_key.clone()),
        ..Default::default()
    };
    AppSettingsEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(entity::Column::Id)
                .update_columns([entity::Column::DebridService, entity::Column::DebridApiKey])
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn get_returns_default_before_any_set() {
        let db = memory_db().await;
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), DEFAULT_MIN_INTERVAL_MS as u64);
    }

    #[tokio::test]
    async fn set_overwrites_via_upsert() {
        let db = memory_db().await;
        set_min_interval_ms(&db, 2500).await.unwrap();
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 2500);

        set_min_interval_ms(&db, 500).await.unwrap();
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 500);
    }

    #[tokio::test]
    async fn zero_is_a_valid_value_meaning_throttling_disabled() {
        let db = memory_db().await;
        set_min_interval_ms(&db, 0).await.unwrap();
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 0);
    }

    #[tokio::test]
    async fn proxy_is_unset_by_default_and_round_trips() {
        let db = memory_db().await;
        assert_eq!(get_proxy(&db).await.unwrap(), ProxySettings::default());

        let proxy = ProxySettings {
            urls: vec![
                "http://proxy.example:8080".into(),
                "http://other@proxy.example:8081".into(),
            ],
            username: Some("user".into()),
            password: Some("p@ss".into()),
            no_proxy: Some("localhost,.internal".into()),
            per_proxy_concurrency: true,
        };
        set_proxy(&db, &proxy).await.unwrap();
        assert_eq!(get_proxy(&db).await.unwrap(), proxy);

        // 上書き(無効化)できる。
        set_proxy(&db, &ProxySettings::default()).await.unwrap();
        assert_eq!(get_proxy(&db).await.unwrap(), ProxySettings::default());
    }

    #[tokio::test]
    async fn proxy_and_interval_are_saved_independently() {
        let db = memory_db().await;
        // 間隔だけを保存してもプロキシは未設定のまま。
        set_min_interval_ms(&db, 2500).await.unwrap();
        assert_eq!(get_proxy(&db).await.unwrap(), ProxySettings::default());

        // プロキシを保存しても間隔は変わらない。
        let proxy = ProxySettings {
            urls: vec!["socks5h://127.0.0.1:1080".into()],
            ..ProxySettings::default()
        };
        set_proxy(&db, &proxy).await.unwrap();
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 2500);

        // 間隔を保存し直してもプロキシは消えない。
        set_min_interval_ms(&db, 300).await.unwrap();
        assert_eq!(get_proxy(&db).await.unwrap(), proxy);
    }

    #[tokio::test]
    async fn saving_the_proxy_first_keeps_the_default_interval() {
        let db = memory_db().await;
        set_proxy(&db, &ProxySettings::default()).await.unwrap();
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), DEFAULT_MIN_INTERVAL_MS as u64);
    }

    #[tokio::test]
    async fn listing_prefetch_defaults_and_round_trips_without_touching_other_settings() {
        let db = memory_db().await;
        assert_eq!(
            get_listing_prefetch(&db).await.unwrap(),
            fetchtrove::plugin_manager::DEFAULT_LISTING_PREFETCH,
            "未設定なら既定値"
        );
        set_min_interval_ms(&db, 700).await.unwrap();

        set_listing_prefetch(&db, 3).await.unwrap();
        assert_eq!(get_listing_prefetch(&db).await.unwrap(), 3);
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 700, "他の設定は変わらない");
    }

    #[tokio::test]
    async fn max_requests_is_unset_by_default_and_round_trips_without_touching_other_settings() {
        let db = memory_db().await;
        assert_eq!(get_max_requests(&db).await.unwrap(), None, "未設定なら起動時の値のまま");
        set_min_interval_ms(&db, 700).await.unwrap();

        set_max_requests(&db, 6).await.unwrap();
        assert_eq!(get_max_requests(&db).await.unwrap(), Some(6));
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 700, "他の設定は変わらない");
    }

    #[tokio::test]
    async fn ytdlp_max_height_round_trips_without_touching_other_settings() {
        let db = memory_db().await;
        assert_eq!(get_ytdlp_max_height(&db).await.unwrap(), None, "既定は上限なし");
        set_min_interval_ms(&db, 700).await.unwrap();

        set_ytdlp_max_height(&db, Some(720)).await.unwrap();
        assert_eq!(get_ytdlp_max_height(&db).await.unwrap(), Some(720));
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 700, "他の設定は変わらない");

        set_ytdlp_max_height(&db, None).await.unwrap();
        assert_eq!(get_ytdlp_max_height(&db).await.unwrap(), None);
    }

    #[test]
    fn manual_and_webshare_proxies_are_combined_with_the_credentials_embedded() {
        let proxy = ProxySettings {
            urls: vec![
                "http://proxy.example:8080".into(),
                "http://own@proxy.example:8081".into(),
            ],
            username: Some("user".into()),
            password: Some("p@ss".into()),
            no_proxy: Some("localhost".into()),
            per_proxy_concurrency: true,
        };
        let webshare = WebshareSettings {
            api_key: Some("key".into()),
            proxies: vec!["http://ws:pw@1.2.3.4:80".into()],
            fetched_at: None,
        };
        let options = effective_http_options(&proxy, &webshare).unwrap();
        assert_eq!(
            options.proxies,
            vec![
                "http://user:p%40ss@proxy.example:8080/",
                "http://own:p%40ss@proxy.example:8081/",
                "http://ws:pw@1.2.3.4:80",
            ],
            "URLにユーザー名があればそれを、無ければ共通のユーザー名を使う"
        );
        assert_eq!(options.no_proxy.as_deref(), Some("localhost"));
        assert!(options.per_proxy_concurrency);

        // WebShareだけでも使える。
        let only_webshare = effective_http_options(&ProxySettings::default(), &webshare).unwrap();
        assert_eq!(only_webshare.proxies, vec!["http://ws:pw@1.2.3.4:80"]);

        let bad = ProxySettings {
            urls: vec!["not a url".into()],
            ..ProxySettings::default()
        };
        assert!(effective_http_options(&bad, &WebshareSettings::default()).is_err());
    }

    #[tokio::test]
    async fn webshare_is_unset_by_default_and_round_trips_without_touching_the_proxy() {
        let db = memory_db().await;
        assert_eq!(get_webshare(&db).await.unwrap(), WebshareSettings::default());

        let proxy = ProxySettings {
            urls: vec!["http://manual.example:1".into()],
            ..ProxySettings::default()
        };
        set_proxy(&db, &proxy).await.unwrap();
        let webshare = WebshareSettings {
            api_key: Some("key".into()),
            proxies: vec!["http://a:b@1.2.3.4:80".into(), "http://a:b@5.6.7.8:80".into()],
            fetched_at: Some("2026-10-11T00:00:00Z".into()),
        };
        set_webshare(&db, &webshare).await.unwrap();
        assert_eq!(get_webshare(&db).await.unwrap(), webshare);
        assert_eq!(get_proxy(&db).await.unwrap(), proxy);
        assert_eq!(load_http_options(&db).await.unwrap().proxies.len(), 3);

        set_webshare(&db, &WebshareSettings::default()).await.unwrap();
        assert_eq!(get_webshare(&db).await.unwrap(), WebshareSettings::default());
    }

    #[tokio::test]
    async fn the_default_folder_template_is_unset_by_default_and_keeps_other_settings() {
        let db = memory_db().await;
        assert_eq!(get_default_folder_template(&db).await.unwrap(), None);

        set_min_interval_ms(&db, 2500).await.unwrap();
        set_default_folder_template(&db, Some("{kind}/<domain>".into()))
            .await
            .unwrap();
        assert_eq!(
            get_default_folder_template(&db).await.unwrap().as_deref(),
            Some("{kind}/<domain>")
        );
        assert_eq!(get_min_interval_ms(&db).await.unwrap(), 2500);

        // 空文字(出力先の直下)は、未設定とは別の値として保存される。
        set_default_folder_template(&db, Some(String::new())).await.unwrap();
        assert_eq!(get_default_folder_template(&db).await.unwrap().as_deref(), Some(""));
        set_default_folder_template(&db, None).await.unwrap();
        assert_eq!(get_default_folder_template(&db).await.unwrap(), None);
    }

    #[tokio::test]
    async fn debrid_is_unset_by_default_and_round_trips_without_touching_the_proxy() {
        let db = memory_db().await;
        assert_eq!(get_debrid(&db).await.unwrap(), DebridSettings::default());
        assert!(get_debrid(&db).await.unwrap().config().is_none());

        let debrid = DebridSettings {
            service: Some(DebridService::RealDebrid),
            api_key: Some("token".into()),
        };
        set_debrid(&db, &debrid).await.unwrap();
        assert_eq!(get_debrid(&db).await.unwrap(), debrid);
        assert_eq!(get_proxy(&db).await.unwrap(), ProxySettings::default());
        let config = get_debrid(&db).await.unwrap().config().unwrap();
        assert_eq!(config.service, DebridService::RealDebrid);
        assert_eq!(config.api_key, "token");
    }
}
