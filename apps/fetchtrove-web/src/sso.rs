//! SSO(OpenID Connectの認可コードフロー)でのログイン。Authentikを想定するが、
//! 標準のOpenID Connectだけを使う。
//!
//! 外部のアカウントは、発行者(issuer)と`sub`の組で見分ける。ユーザー名やメールアドレスが
//! 同じだけでは既存のアカウントに結び付けない(相手側で名前を変えるだけで、他人のアカウントに
//! 入れてしまうため)。既存のアカウントとは、ログイン中の本人が設定画面から連携する。

use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use openidconnect::core::{CoreAuthenticationFlow, CoreClient, CoreProviderMetadata};
use openidconnect::{
    AccessTokenHash, AuthorizationCode, ClientId, ClientSecret, CsrfToken, IssuerUrl, Nonce, OAuth2TokenResponse,
    PkceCodeChallenge, PkceCodeVerifier, RedirectUrl, Scope, TokenResponse, reqwest,
};
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;

use crate::db::Db;

pub mod settings_entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "sso_settings")]
    pub struct Model {
        /// 常に1(サーバー全体で1行だけ)。
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: i64,
        pub enabled: bool,
        pub display_name: String,
        pub issuer: String,
        pub client_id: String,
        /// トークンの取得に使うため、ハッシュ化せずそのまま保存する(APIからは返さない)。
        pub client_secret: String,
        pub auto_create: bool,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

pub mod identity_entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "sso_identities")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub issuer: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub subject: String,
        pub user_id: String,
        /// 連携したときの相手側のユーザー名(表示用)。
        pub label: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use identity_entity::{Column as IdentityColumn, Entity as IdentityEntity};
use settings_entity::{Column as SettingsColumn, Entity as SettingsEntity};

const ROW_ID: i64 = 1;
pub const DEFAULT_DISPLAY_NAME: &str = "Authentik";
pub const CALLBACK_PATH: &str = "/api/auth/sso/callback";
/// 認証画面を開いてから戻ってくるまでの期限。
pub const PENDING_TTL: Duration = Duration::from_secs(10 * 60);
/// 途中のログインを覚えておく数の上限。未ログインでも始められるので、際限なく溜めない。
const MAX_PENDING: usize = 1000;
const HTTP_TIMEOUT: Duration = Duration::from_secs(10);

#[derive(Clone, PartialEq, Eq)]
pub struct SsoSettings {
    pub enabled: bool,
    pub display_name: String,
    pub issuer: String,
    pub client_id: String,
    pub client_secret: String,
    /// 連携済みのアカウントが無い人が来たとき、新しいアカウントを作るか。
    pub auto_create: bool,
}

impl Default for SsoSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            display_name: DEFAULT_DISPLAY_NAME.to_string(),
            issuer: String::new(),
            client_id: String::new(),
            client_secret: String::new(),
            auto_create: false,
        }
    }
}

pub async fn get_settings(db: &Db) -> Result<SsoSettings, DbErr> {
    let row = SettingsEntity::find_by_id(ROW_ID).one(db).await?;
    Ok(row
        .map(|m| SsoSettings {
            enabled: m.enabled,
            display_name: m.display_name,
            issuer: m.issuer,
            client_id: m.client_id,
            client_secret: m.client_secret,
            auto_create: m.auto_create,
        })
        .unwrap_or_default())
}

pub async fn set_settings(db: &Db, s: &SsoSettings) -> Result<(), DbErr> {
    SettingsEntity::insert(settings_entity::ActiveModel {
        id: Set(ROW_ID),
        enabled: Set(s.enabled),
        display_name: Set(s.display_name.clone()),
        issuer: Set(s.issuer.clone()),
        client_id: Set(s.client_id.clone()),
        client_secret: Set(s.client_secret.clone()),
        auto_create: Set(s.auto_create),
    })
    .on_conflict(
        OnConflict::column(SettingsColumn::Id)
            .update_columns([
                SettingsColumn::Enabled,
                SettingsColumn::DisplayName,
                SettingsColumn::Issuer,
                SettingsColumn::ClientId,
                SettingsColumn::ClientSecret,
                SettingsColumn::AutoCreate,
            ])
            .to_owned(),
    )
    .exec(db)
    .await?;
    Ok(())
}

/// 外部のアカウントに連携しているユーザーのID。
pub async fn find_user_id(db: &Db, issuer: &str, subject: &str) -> Result<Option<String>, DbErr> {
    let row = IdentityEntity::find_by_id((issuer.to_string(), subject.to_string()))
        .one(db)
        .await?;
    Ok(row.map(|m| m.user_id))
}

/// ユーザーが連携している、外部のアカウントの表示名。
pub async fn linked_label(db: &Db, issuer: &str, user_id: &str) -> Result<Option<String>, DbErr> {
    let row = IdentityEntity::find()
        .filter(IdentityColumn::Issuer.eq(issuer))
        .filter(IdentityColumn::UserId.eq(user_id))
        .one(db)
        .await?;
    Ok(row.map(|m| m.label))
}

/// 連携を保存する。どちらかが既に別の相手と連携していれば、DBの一意制約でエラーになる。
pub async fn link(db: &Db, issuer: &str, account: &ExternalAccount, user_id: &str) -> Result<(), DbErr> {
    let created_at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    identity_entity::ActiveModel {
        issuer: Set(issuer.to_string()),
        subject: Set(account.subject.clone()),
        user_id: Set(user_id.to_string()),
        label: Set(account.username.clone().unwrap_or_default()),
        created_at: Set(created_at),
    }
    .insert(db)
    .await?;
    Ok(())
}

pub async fn unlink(db: &Db, issuer: &str, user_id: &str) -> Result<(), DbErr> {
    IdentityEntity::delete_many()
        .filter(IdentityColumn::Issuer.eq(issuer))
        .filter(IdentityColumn::UserId.eq(user_id))
        .exec(db)
        .await?;
    Ok(())
}

/// 認証画面へ送り出した、途中のログイン。
pub struct Pending {
    nonce: Nonce,
    verifier: PkceCodeVerifier,
    redirect_uri: RedirectUrl,
    /// 始めたときの設定。途中で変わったら、やり直してもらう。
    pub settings: SsoSettings,
    /// ログイン中のユーザーとの連携なら、そのユーザーのID。
    pub link_user_id: Option<String>,
    /// 終わったら開くパス。
    pub return_to: String,
    created: Instant,
}

/// 途中のログイン(キーは`state`)。再起動で消えても、ログインし直せばよい。
#[derive(Default)]
pub struct PendingLogins(Mutex<HashMap<String, Pending>>);

impl PendingLogins {
    fn insert(&self, state: String, pending: Pending) {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.retain(|_, p| p.created.elapsed() < PENDING_TTL);
        if map.len() >= MAX_PENDING
            && let Some(oldest) = map.iter().min_by_key(|(_, p)| p.created).map(|(k, _)| k.clone())
        {
            map.remove(&oldest);
        }
        map.insert(state, pending);
    }

    /// 取り出す。同じ`state`は1回しか使えない。
    pub fn take(&self, state: &str) -> Option<Pending> {
        let mut map = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        map.remove(state).filter(|p| p.created.elapsed() < PENDING_TTL)
    }
}

/// 検証済みのIDトークンから得た、外部のアカウント。
pub struct ExternalAccount {
    pub subject: String,
    pub username: Option<String>,
}

/// 認証サーバーとの通信用のクライアント。収集用のプロキシは通さない(LAN内にあることが
/// 多く、クライアントシークレットも送るため)。
fn http_client() -> anyhow::Result<reqwest::Client> {
    Ok(reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .timeout(HTTP_TIMEOUT)
        .build()?)
}

async fn discover(issuer: &str, http: &reqwest::Client) -> anyhow::Result<CoreProviderMetadata> {
    Ok(CoreProviderMetadata::discover_async(IssuerUrl::new(issuer.to_string())?, http).await?)
}

/// 入力されたURLの認証サーバーに問い合わせ、正式な発行者のURLを返す。設定用のURL
/// (`…/.well-known/openid-configuration`)を貼り付けた場合と、末尾の`/`の有無の違いは吸収する。
pub async fn resolve_issuer(input: &str) -> anyhow::Result<String> {
    let input = input.trim();
    let base = input
        .strip_suffix(".well-known/openid-configuration")
        .unwrap_or(input)
        .trim_end_matches('/');
    let scheme = url::Url::parse(base)?.scheme().to_string();
    anyhow::ensure!(
        matches!(scheme.as_str(), "http" | "https"),
        "http://かhttps://のURLを入力してください"
    );
    let http = http_client()?;
    // Authentikの発行者のURLは`/`で終わる。
    let with_slash = format!("{base}/");
    match discover(&with_slash, &http).await {
        Ok(_) => Ok(with_slash),
        Err(first) => match discover(base, &http).await {
            Ok(_) => Ok(base.to_string()),
            Err(_) => Err(first),
        },
    }
}

/// 認証画面のURLと`state`を作る。`origin`はブラウザで開いているこのサーバーのオリジン。
pub async fn begin(
    pending: &PendingLogins,
    settings: SsoSettings,
    origin: &url::Url,
    link_user_id: Option<String>,
    return_to: String,
) -> anyhow::Result<(String, String)> {
    let redirect_uri = RedirectUrl::new(format!("{}{CALLBACK_PATH}", origin.origin().ascii_serialization()))?;
    let metadata = discover(&settings.issuer, &http_client()?).await?;
    let client = CoreClient::from_provider_metadata(
        metadata,
        ClientId::new(settings.client_id.clone()),
        Some(ClientSecret::new(settings.client_secret.clone())),
    )
    .set_redirect_uri(redirect_uri.clone());
    let (challenge, verifier) = PkceCodeChallenge::new_random_sha256();
    let (auth_url, state, nonce) = client
        .authorize_url(
            CoreAuthenticationFlow::AuthorizationCode,
            CsrfToken::new_random,
            Nonce::new_random,
        )
        .add_scope(Scope::new("profile".to_string()))
        .set_pkce_challenge(challenge)
        .url();
    let state = state.into_secret();
    pending.insert(
        state.clone(),
        Pending {
            nonce,
            verifier,
            redirect_uri,
            settings,
            link_user_id,
            return_to,
            created: Instant::now(),
        },
    );
    Ok((auth_url.to_string(), state))
}

/// 認可コードをトークンに換え、署名・発行者・宛先・期限・nonceを検証する。
pub async fn finish(pending: Pending, code: String) -> anyhow::Result<ExternalAccount> {
    let http = http_client()?;
    let settings = pending.settings;
    let client = CoreClient::from_provider_metadata(
        discover(&settings.issuer, &http).await?,
        ClientId::new(settings.client_id),
        Some(ClientSecret::new(settings.client_secret)),
    )
    .set_redirect_uri(pending.redirect_uri);
    let tokens = client
        .exchange_code(AuthorizationCode::new(code))?
        .set_pkce_verifier(pending.verifier)
        .request_async(&http)
        .await?;
    let id_token = tokens
        .id_token()
        .ok_or_else(|| anyhow::anyhow!("IDトークンが返されませんでした"))?;
    let verifier = client.id_token_verifier();
    let claims = id_token.claims(&verifier, &pending.nonce)?;
    if let Some(expected) = claims.access_token_hash() {
        let actual = AccessTokenHash::from_token(
            tokens.access_token(),
            id_token.signing_alg()?,
            id_token.signing_key(&verifier)?,
        )?;
        anyhow::ensure!(actual == *expected, "アクセストークンがIDトークンと一致しません");
    }
    Ok(ExternalAccount {
        subject: claims.subject().to_string(),
        username: claims
            .preferred_username()
            .map(|n| n.trim().to_string())
            .filter(|n| !n.is_empty()),
    })
}
