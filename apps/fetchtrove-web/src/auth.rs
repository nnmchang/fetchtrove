//! `AuthUser`/`AdminUser`: axumのextractorとして使う認証ガード。
//! 対象ハンドラの引数に追加するだけで、本体の実行前にCookieのセッション
//! トークンを検証し、無効ならハンドラを実行せず401(管理者権限が無ければ
//! 403)を返す。ルーター全体にかけるミドルウェアは使わず、ハンドラ単位の
//! extractorだけで完結させている(axumの`FromRequestParts`は本体実行前に
//! 任意のレスポンスで拒否できるため)。

use std::net::SocketAddr;

use axum::extract::{ConnectInfo, FromRequestParts};
use axum::http::StatusCode;
use axum::http::request::Parts;
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use base64::Engine;
use time::Duration as CookieDuration;

use crate::permissions::Permission;
use crate::state::AppState;
use crate::users;
use crate::{api_tokens, session};

pub const SESSION_COOKIE: &str = "csid";
/// 管理者による代理ログイン(なりすまし)中、元の管理者のセッション
/// トークンを退避しておくCookie。`csid`は代理ログイン用のセッションに
/// 差し替わるため、元に戻れるようにこちらへ一時保存する。
/// なりすまし中セッションは`is_admin=false`の対象ユーザーとして扱われる
/// ため(`AuthUser`/`AdminUser`は毎回DBから引き直す)、`AdminUser`限定の
/// なりすまし開始エンドポイント自体を通過できず、なりすましの
/// ネスト(多重なりすまし)は自然に起こり得ない。
pub const IMPERSONATOR_COOKIE: &str = "impersonator_csid";
const COOKIE_MAX_AGE_DAYS: i64 = 30;

/// ログイン中のユーザー。認証が必要なハンドラの引数にこれを追加するだけで
/// 未ログインリクエストを401で弾ける。
#[derive(Debug, Clone)]
pub struct AuthUser {
    pub id: String,
    pub username: String,
    pub is_admin: bool,
    /// 実効権限(is_admin=trueなら常に`Permission::ALL`)。
    pub permissions: Vec<Permission>,
}

impl AuthUser {
    pub fn has_permission(&self, p: Permission) -> bool {
        self.permissions.contains(&p)
    }

    /// `users::User`から実効権限をDBから引いて`AuthUser`を組み立てる
    /// (Bearer/Basic/Cookieの3経路で共通)。
    async fn build(state: &AppState, user: users::User) -> Result<Self, (StatusCode, &'static str)> {
        let permissions = crate::permissions::effective_for_user(&state.db, &user.id, user.is_admin)
            .await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "権限の確認に失敗しました"))?;
        Ok(AuthUser {
            id: user.id,
            username: user.username,
            is_admin: user.is_admin,
            permissions,
        })
    }
}

impl FromRequestParts<AppState> for AuthUser {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        // `Authorization: Bearer <token>` が付いていれば、外部からのAPI
        // 操作用トークン(api_tokens.rs)として扱う。ヘッダーが明示的に
        // 付いているのにトークンが無効な場合はそのまま401にする
        // (Cookie側へ黙ってフォールバックすると、ブラウザのCookieが
        // たまたま有効な時だけ動く紛らわしい挙動になるため)。
        if let Some(token) = bearer_token(parts) {
            let user_id = api_tokens::find_user_id(&state.db, token)
                .await
                .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "トークンの確認に失敗しました"))?
                .ok_or((StatusCode::UNAUTHORIZED, "APIトークンが無効です"))?;
            let user = users::find_by_id(&state.db, &user_id)
                .await
                .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "ユーザー情報の取得に失敗しました"))?
                .ok_or((StatusCode::UNAUTHORIZED, "APIトークンが無効です"))?;
            return AuthUser::build(state, user).await;
        }

        // `Authorization: Basic <base64(user:pass)>` はOPDSクライアント
        // (KOReader/Chunky/Panels等)向け。これらのアプリの多くはBearer
        // トークン用のヘッダー設定UIを持たず、Basic認証か「URLに
        // `user:pass@host`を埋め込む」形式でしか認証できないため、通常の
        // ログインと同じユーザー名/パスワードで使えるようにする。
        // ログインフォームと同じブルートフォース対策(IPごとのレート制限)を
        // かける。
        if let Some((username, password)) = basic_auth_credentials(parts) {
            let ip = parts.extensions.get::<ConnectInfo<SocketAddr>>().map(|c| c.0.ip());
            if let Some(ip) = ip
                && !state.login_rate_limiter.is_allowed(ip)
            {
                return Err((
                    StatusCode::TOO_MANY_REQUESTS,
                    "ログイン試行が多すぎます。しばらく待ってから再試行してください",
                ));
            }
            let user = users::verify_password(&state.db, &username, &password)
                .await
                .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "ログイン処理に失敗しました"))?;
            let Some(user) = user else {
                if let Some(ip) = ip {
                    state.login_rate_limiter.record_failure(ip);
                }
                return Err((StatusCode::UNAUTHORIZED, "ユーザー名またはパスワードが違います"));
            };
            if let Some(ip) = ip {
                state.login_rate_limiter.record_success(ip);
            }
            return AuthUser::build(state, user).await;
        }

        let jar = CookieJar::from_headers(&parts.headers);
        let token = jar
            .get(SESSION_COOKIE)
            .map(|c| c.value().to_string())
            .ok_or((StatusCode::UNAUTHORIZED, "ログインが必要です"))?;

        let user_id = session::touch(&state.db, &token)
            .await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "セッションの確認に失敗しました"))?
            .ok_or((StatusCode::UNAUTHORIZED, "ログインが必要です"))?;

        // 権限(is_admin)は毎回DBから引き直す。降格/削除が次のリクエストから
        // 即座に反映されるようにするため(セッション自体は生きていても、
        // ユーザーが既に削除されていれば401にする)。
        let user = users::find_by_id(&state.db, &user_id)
            .await
            .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "ユーザー情報の取得に失敗しました"))?
            .ok_or((StatusCode::UNAUTHORIZED, "ログインが必要です"))?;

        AuthUser::build(state, user).await
    }
}

fn bearer_token(parts: &Parts) -> Option<&str> {
    parts
        .headers
        .get(axum::http::header::AUTHORIZATION)?
        .to_str()
        .ok()?
        .strip_prefix("Bearer ")
}

/// `Authorization: Basic <base64>` から `(username, password)` を取り出す。
/// 壊れた値(base64デコード失敗・`:`が無い・UTF-8として不正)は単に
/// `None`を返し、呼び出し側は他の認証方式(Cookie等)へフォールバックする。
fn basic_auth_credentials(parts: &Parts) -> Option<(String, String)> {
    let header = parts.headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let encoded = header.strip_prefix("Basic ")?;
    let decoded = base64::engine::general_purpose::STANDARD.decode(encoded).ok()?;
    let decoded = String::from_utf8(decoded).ok()?;
    let (username, password) = decoded.split_once(':')?;
    Some((username.to_string(), password.to_string()))
}

/// 管理者権限を要求するextractor。`AuthUser`の検証を内包する。
/// 現状のハンドラは`_admin: AdminUser`という形で権限チェックにしか
/// 使っておらず中の`AuthUser`(操作した管理者自身の情報)を読まないが、
/// 将来「誰が操作したか」を監査ログ等に残す用途で使う可能性があるため
/// フィールドとして残す。
#[allow(dead_code)]
pub struct AdminUser(pub AuthUser);

impl FromRequestParts<AppState> for AdminUser {
    type Rejection = (StatusCode, &'static str);

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
        let user = AuthUser::from_request_parts(parts, state).await?;
        if !user.is_admin {
            return Err((StatusCode::FORBIDDEN, "管理者権限が必要です"));
        }
        Ok(AdminUser(user))
    }
}

/// 機能ごとの権限([`Permission`])を要求する軽量extractorをまとめて
/// 生成する。`AuthUser`の実効権限(is_admin=trueなら常に全許可)を見るだけ
/// なので、`AdminUser`と違い「is_adminそのもの」は問わない。
macro_rules! permission_extractor {
    ($name:ident, $perm:expr, $message:expr) => {
        #[allow(dead_code)]
        pub struct $name(pub AuthUser);

        impl FromRequestParts<AppState> for $name {
            type Rejection = (StatusCode, &'static str);

            async fn from_request_parts(parts: &mut Parts, state: &AppState) -> Result<Self, Self::Rejection> {
                let user = AuthUser::from_request_parts(parts, state).await?;
                if !user.has_permission($perm) {
                    return Err((StatusCode::FORBIDDEN, $message));
                }
                Ok($name(user))
            }
        }
    };
}

permission_extractor!(TasksAccess, Permission::Tasks, "タスク機能を使う権限がありません");
permission_extractor!(
    PersonalLibraryAccess,
    Permission::PersonalLibrary,
    "お気に入り・評価機能を使う権限がありません"
);
permission_extractor!(
    ApiAccessGranted,
    Permission::ApiAccess,
    "API/OPDSアクセスの権限がありません"
);
permission_extractor!(
    AdminLibraryAccess,
    Permission::AdminLibrary,
    "ライブラリ更新の権限がありません"
);
permission_extractor!(AdminLogsAccess, Permission::AdminLogs, "ログ閲覧の権限がありません");
permission_extractor!(
    AdminSettingsAccess,
    Permission::AdminSettings,
    "サーバー設定を変更する権限がありません"
);
permission_extractor!(
    AdminUsersAccess,
    Permission::AdminUsers,
    "ユーザー管理の権限がありません"
);

/// ログイン成功時にセッションCookieを発行する。`Secure`は付けない
/// (このサーバーはLAN上の平文HTTP運用が前提のため。main.rsの0.0.0.0待受に
/// 関する注意書きと同じ許容リスク)。値自体がサーバー側lookup用の乱数
/// トークンなので、署名/暗号化はしていない(改ざんされても401になるだけ)。
fn build_session_cookie(name: &'static str, token: String) -> Cookie<'static> {
    Cookie::build((name, token))
        .path("/")
        .http_only(true)
        .same_site(SameSite::Lax)
        .max_age(CookieDuration::days(COOKIE_MAX_AGE_DAYS))
        .build()
}

pub fn issue_cookie(jar: CookieJar, token: String) -> CookieJar {
    jar.add(build_session_cookie(SESSION_COOKIE, token))
}

pub fn clear_cookie(jar: CookieJar) -> CookieJar {
    jar.remove(Cookie::build(SESSION_COOKIE).path("/").build())
}

/// 代理ログイン開始時、元の管理者のセッショントークンを退避するために使う。
pub fn issue_impersonator_cookie(jar: CookieJar, token: String) -> CookieJar {
    jar.add(build_session_cookie(IMPERSONATOR_COOKIE, token))
}

/// `path("/")` を明示しないと、発行時(`Path=/`)と異なるPathの削除用
/// Set-Cookieになってしまい、ブラウザ側で別Cookie扱いとなって元のCookieが
/// 消えずに残ってしまう(結果、代理ログイン終了後も古い`impersonator_csid`
/// が送られ続け、「自分自身に代理ログイン中」のような誤判定を招く)。
pub fn clear_impersonator_cookie(jar: CookieJar) -> CookieJar {
    jar.remove(Cookie::build(IMPERSONATOR_COOKIE).path("/").build())
}
