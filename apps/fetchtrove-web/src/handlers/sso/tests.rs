//! 偽の認証サーバーを立てて、ログインの始めから終わりまでを通す。

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use axum::body::Body;
use axum::extract::{Form, State};
use axum::http::{Request, StatusCode};
use axum::routing::{get, post};
use axum::{Json, Router};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tower::ServiceExt;

use super::local_path;
use crate::auth::SESSION_COOKIE;
use crate::router::build_api_router;
use crate::router::tests::{get_with_cookie, send, test_state};
use crate::state::AppState;
use crate::{session, sso, users};

const SECRET: &str = "client-secret";

#[test]
fn return_paths_stay_on_this_server() {
    assert_eq!(local_path("/viewer?path=a%20b&x=1"), "/viewer?path=a%20b&x=1");
    for outside in [
        "https://evil.example/",
        "//evil.example/",
        "/\\evil.example",
        "/.//evil.example",
        "javascript:x",
    ] {
        assert_eq!(local_path(outside), "/", "{outside}");
    }
}

fn hmac_sha256(key: &[u8], message: &[u8]) -> Vec<u8> {
    let mut block = [0u8; 64];
    block[..key.len()].copy_from_slice(key);
    let pad = |byte: u8| block.map(|b| b ^ byte);
    let inner = Sha256::new().chain_update(pad(0x36)).chain_update(message).finalize();
    Sha256::new()
        .chain_update(pad(0x5c))
        .chain_update(inner)
        .finalize()
        .to_vec()
}

/// 偽の認証サーバー。`claims`はIDトークンの既定の値に上書きする。
#[derive(Clone)]
struct Idp {
    issuer: String,
    /// 認証画面のURLから読み取った`nonce`と`code_challenge`。
    request: Arc<Mutex<(String, String)>>,
    claims: Arc<Mutex<Value>>,
    signing_key: Arc<Mutex<String>>,
}

impl Idp {
    async fn start() -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let idp = Idp {
            issuer: format!("http://{}/application/o/fetchtrove/", listener.local_addr().unwrap()),
            request: Arc::default(),
            claims: Arc::new(Mutex::new(json!({}))),
            signing_key: Arc::new(Mutex::new(SECRET.to_string())),
        };
        let app = Router::new()
            .route(
                "/application/o/fetchtrove/.well-known/openid-configuration",
                get(Self::discovery),
            )
            .route(
                "/application/o/fetchtrove/jwks/",
                get(|| async { Json(json!({"keys": []})) }),
            )
            .route("/application/o/token/", post(Self::token))
            .with_state(idp.clone());
        tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
        idp
    }

    async fn discovery(State(idp): State<Idp>) -> Json<Value> {
        let base = idp.issuer.trim_end_matches("fetchtrove/");
        Json(json!({
            "issuer": idp.issuer,
            "authorization_endpoint": format!("{base}authorize/"),
            "token_endpoint": format!("{base}token/"),
            "jwks_uri": format!("{}jwks/", idp.issuer),
            "response_types_supported": ["code"],
            "subject_types_supported": ["public"],
            "id_token_signing_alg_values_supported": ["HS256"],
        }))
    }

    async fn token(
        State(idp): State<Idp>,
        Form(form): Form<HashMap<String, String>>,
    ) -> Result<Json<Value>, StatusCode> {
        let (nonce, challenge) = idp.request.lock().unwrap().clone();
        let verifier = URL_SAFE_NO_PAD.encode(Sha256::digest(&form["code_verifier"]));
        if form["code"] != "good-code" || verifier != challenge {
            return Err(StatusCode::BAD_REQUEST);
        }
        let now = time::OffsetDateTime::now_utc().unix_timestamp();
        let mut claims = json!({
            "iss": idp.issuer, "aud": "client", "sub": "subject-1", "iat": now, "exp": now + 300,
            "nonce": nonce, "preferred_username": "alice",
        });
        for (key, value) in idp.claims.lock().unwrap().as_object().unwrap() {
            claims[key] = value.clone();
        }
        let part = |v: Value| URL_SAFE_NO_PAD.encode(v.to_string());
        let body = format!("{}.{}", part(json!({"alg": "HS256", "typ": "JWT"})), part(claims));
        let key = idp.signing_key.lock().unwrap().clone();
        let signature = URL_SAFE_NO_PAD.encode(hmac_sha256(key.as_bytes(), body.as_bytes()));
        Ok(Json(json!({
            "access_token": "at", "token_type": "Bearer", "id_token": format!("{body}.{signature}"),
        })))
    }

    fn settings(&self, auto_create: bool) -> sso::SsoSettings {
        sso::SsoSettings {
            enabled: true,
            issuer: self.issuer.clone(),
            client_id: "client".to_string(),
            client_secret: SECRET.to_string(),
            auto_create,
            ..Default::default()
        }
    }
}

fn json_request(method: &str, uri: &str, session: Option<&str>, body: Value) -> Request<Body> {
    let mut req = Request::builder()
        .method(method)
        .uri(uri)
        .header("content-type", "application/json");
    if let Some(token) = session {
        req = req.header("cookie", format!("{SESSION_COOKIE}={token}"));
    }
    req.body(Body::from(body.to_string())).unwrap()
}

struct Env {
    idp: Idp,
    state: AppState,
    app: Router,
}

impl Env {
    async fn new(auto_create: bool) -> Self {
        let idp = Idp::start().await;
        let state = test_state().await;
        sso::set_settings(&state.db, &idp.settings(auto_create)).await.unwrap();
        let app = build_api_router(state.clone());
        Env { idp, state, app }
    }

    /// 認証を始め、`state`を返す。
    async fn begin(&self, uri: &str, session: Option<&str>) -> String {
        let body = json!({"origin": "https://books.example", "returnTo": "/library?q=a"});
        let resp = self
            .app
            .clone()
            .oneshot(json_request("POST", uri, session, body))
            .await
            .unwrap();
        assert_eq!(resp.status(), StatusCode::OK);
        let cookie = resp.headers()["set-cookie"].to_str().unwrap().to_string();
        let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX).await.unwrap();
        let body: Value = serde_json::from_slice(&bytes).unwrap();
        let url = url::Url::parse(body["url"].as_str().unwrap()).unwrap();
        let query: HashMap<String, String> = url.query_pairs().into_owned().collect();
        assert_eq!(query["redirect_uri"], "https://books.example/api/auth/sso/callback");
        assert_eq!(query["code_challenge_method"], "S256");
        assert!(
            cookie.starts_with(&format!("sso_state={};", query["state"])),
            "{cookie}"
        );
        *self.idp.request.lock().unwrap() = (query["nonce"].clone(), query["code_challenge"].clone());
        query["state"].clone()
    }

    /// 認証サーバーから戻る。転送先と、発行されたセッションを返す。
    async fn callback(&self, query: &str, cookie: &str) -> (String, Option<String>) {
        let req = Request::builder()
            .uri(format!("/auth/sso/callback?{query}"))
            .header("cookie", cookie)
            .body(Body::empty())
            .unwrap();
        let resp = self.app.clone().oneshot(req).await.unwrap();
        assert_eq!(resp.status(), StatusCode::SEE_OTHER);
        let session = resp.headers().get_all("set-cookie").iter().find_map(|v| {
            let value = v.to_str().unwrap().strip_prefix(&format!("{SESSION_COOKIE}="))?;
            Some(value.split(';').next().unwrap().to_string())
        });
        (resp.headers()["location"].to_str().unwrap().to_string(), session)
    }

    async fn login(&self) -> (String, Option<String>) {
        let state = self.begin("/auth/sso/start", None).await;
        self.callback(&format!("code=good-code&state={state}"), &format!("sso_state={state}"))
            .await
    }

    async fn link(&self, session: &str) -> String {
        let state = self.begin("/account/sso/link", Some(session)).await;
        let cookie = format!("sso_state={state}; {SESSION_COOKIE}={session}");
        self.callback(&format!("code=good-code&state={state}"), &cookie).await.0
    }

    async fn user(&self, name: &str) -> (users::User, String) {
        let user = users::create(&self.state.db, name, "password123", false).await.unwrap();
        let token = session::create(&self.state.db, &user.id).await.unwrap();
        (user, token)
    }

    async fn session_user(&self, token: &str) -> String {
        session::touch(&self.state.db, token).await.unwrap().unwrap()
    }
}

fn error(reason: &str) -> (String, Option<String>) {
    (format!("/?ssoError={reason}"), None)
}

#[tokio::test]
async fn an_existing_account_logs_in_only_after_its_owner_links_it() {
    let env = Env::new(false).await;
    let (alice, session) = env.user("alice").await;
    // 相手側のユーザー名が同じでも、連携するまでは入れない。
    assert_eq!(env.login().await, error("not_linked"));

    assert_eq!(env.link(&session).await, "/library?q=a");
    let (_, status) = send(&env.app, get_with_cookie("/account/sso", &session)).await;
    assert_eq!(
        (&status["linked"], &status["linkedName"]),
        (&json!(true), &json!("alice"))
    );

    let (location, token) = env.login().await;
    assert_eq!(location, "/library?q=a");
    assert_eq!(env.session_user(&token.unwrap()).await, alice.id);

    // 同じ相手を、別のアカウントには連携できない。
    let (_, bob) = env.user("bob").await;
    assert_eq!(env.link(&bob).await, "/settings?ssoError=already_linked");

    // 解除すると入れなくなる。
    let (status, _) = send(
        &env.app,
        json_request("DELETE", "/account/sso", Some(&session), json!({})),
    )
    .await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    assert_eq!(env.login().await, error("not_linked"));
}

#[tokio::test]
async fn auto_create_makes_a_normal_user_but_never_takes_over_an_existing_name() {
    let env = Env::new(true).await;
    let (_, token) = env.login().await;
    let id = env.session_user(&token.unwrap()).await;
    let user = users::find_by_id(&env.state.db, &id).await.unwrap().unwrap();
    assert_eq!((user.username.as_str(), user.is_admin), ("alice", false));
    // 2回目は同じアカウントに入る。
    let (_, token) = env.login().await;
    assert_eq!(env.session_user(&token.unwrap()).await, id);

    *env.idp.claims.lock().unwrap() = json!({"sub": "subject-2", "preferred_username": "ALICE"});
    assert_eq!(env.login().await, error("username_taken"));
}

#[tokio::test]
async fn forged_or_mismatched_tokens_are_rejected() {
    let env = Env::new(true).await;
    for claims in [
        json!({"nonce": "other"}),
        json!({"aud": "other-client"}),
        json!({"iss": "http://other.example/"}),
        json!({"exp": 1}),
    ] {
        *env.idp.claims.lock().unwrap() = claims.clone();
        assert_eq!(env.login().await, error("failed"), "{claims}");
    }
    *env.idp.claims.lock().unwrap() = json!({});
    *env.idp.signing_key.lock().unwrap() = "wrong".to_string();
    assert_eq!(env.login().await, error("failed"));
    assert!(users::list(&env.state.db).await.unwrap().is_empty());
}

#[tokio::test]
async fn a_login_is_finished_only_once_and_only_by_the_browser_that_started_it() {
    let env = Env::new(true).await;
    let state = env.begin("/auth/sso/start", None).await;
    let query = format!("code=good-code&state={state}");
    assert_eq!(env.callback(&query, "a=b").await, error("expired"));
    let cookie = format!("sso_state={state}");
    assert_eq!(
        env.callback(&format!("error=access_denied&state={state}"), &cookie)
            .await,
        error("denied")
    );
    assert_eq!(env.callback(&query, &cookie).await, error("expired"));

    // 途中で無効にされたら、続けられない。
    let state = env.begin("/auth/sso/start", None).await;
    let off = sso::SsoSettings {
        enabled: false,
        ..env.idp.settings(true)
    };
    sso::set_settings(&env.state.db, &off).await.unwrap();
    let query = format!("code=good-code&state={state}");
    assert_eq!(
        env.callback(&query, &format!("sso_state={state}")).await,
        error("expired")
    );
    let body = json!({"origin": "https://books.example"});
    let (status, _) = send(&env.app, json_request("POST", "/auth/sso/start", None, body)).await;
    assert_eq!(status, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn linking_stops_when_the_browser_is_no_longer_the_same_user() {
    let env = Env::new(false).await;
    let (_, alice) = env.user("alice").await;
    let (_, bob) = env.user("bob").await;
    let state = env.begin("/account/sso/link", Some(&alice)).await;
    let cookie = format!("sso_state={state}; {SESSION_COOKIE}={bob}");
    let (location, _) = env.callback(&format!("code=good-code&state={state}"), &cookie).await;
    assert_eq!(location, "/settings?ssoError=expired");
}

#[tokio::test]
async fn only_admins_change_the_settings_and_the_secret_is_never_returned_or_reused_elsewhere() {
    let idp = Idp::start().await;
    let state = test_state().await;
    let app = build_api_router(state.clone());
    let admin = users::create(&state.db, "admin", "password123", true).await.unwrap();
    let admin = session::create(&state.db, &admin.id).await.unwrap();
    let user = users::create(&state.db, "user", "password123", false).await.unwrap();
    // 「サーバー設定」の権限があっても、管理者でなければ変えられない。
    crate::permissions::replace_for_user(&state.db, &user.id, &[crate::permissions::Permission::AdminSettings])
        .await
        .unwrap();
    let user = session::create(&state.db, &user.id).await.unwrap();

    let body = |issuer: &str, secret: Option<&str>| {
        json!({
            "enabled": true, "displayName": "", "issuer": issuer, "clientId": "client",
            "clientSecret": secret, "autoCreate": false,
        })
    };
    let put = |session: &str, body: Value| json_request("PUT", "/admin/sso", Some(session), body);
    let (status, _) = send(&app, put(&user, body(&idp.issuer, Some(SECRET)))).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = send(&app, put(&admin, body("http://127.0.0.1:1/", Some(SECRET)))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);

    // 設定用のURLを貼り付けても、発行者のURLに直して保存する。
    let pasted = format!("{}.well-known/openid-configuration", idp.issuer);
    let (status, message) = send(&app, put(&admin, body(&pasted, Some(SECRET)))).await;
    assert_eq!(status, StatusCode::NO_CONTENT, "{message}");
    let (_, saved) = send(&app, get_with_cookie("/admin/sso", &admin)).await;
    assert_eq!(
        saved,
        json!({
            "enabled": true, "displayName": "Authentik", "issuer": idp.issuer, "clientId": "client",
            "hasClientSecret": true, "autoCreate": false,
        })
    );
    // 省略すれば保存済みのシークレットを使い、発行者を変えるときは使い回さない。
    let (status, _) = send(&app, put(&admin, body(&idp.issuer, None))).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let other = Idp::start().await;
    let (status, _) = send(&app, put(&admin, body(&other.issuer, None))).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
