//! タスクの進捗・稼働状況をブラウザへ送るWebSocket(`GET /api/tasks/events`)。
//!
//! 以前はブラウザが実行中タスク1件ごとに`GET /tasks/{id}/progress`を1.5秒
//! おきにポーリングしていたため、同時に動かすタスクが増えるほどリクエストが
//! 比例して増えていた(50件で1タブあたり約33回/秒)。タブごとに1本のこの接続へ
//! まとめ、進捗が変わったときだけ送る。
//!
//! SSEではなくWebSocketにしているのは、このサーバーがHTTP/1.1で直接配信される
//! ため。SSEの接続はブラウザの同一ホスト同時接続数(6)の枠を占有し続け、
//! タブを複数開くと他のAPI・画像の読み込みが詰まる(NDJSONストリームから
//! ポーリングへ切り替えたのも同じ理由、`tasks::start`参照)。WebSocketはこの
//! 枠の外で数えられる。
//!
//! やり取りはJSONのテキストメッセージ:
//! - ブラウザ→サーバー: [`ClientMessage`](追跡するタスクの登録・解除、稼働状況の購読)
//! - サーバー→ブラウザ: [`ServerMessage`](進捗・終了・稼働状況)
//!
//! 認証はアップグレード時のCookie(またはBearer)で行い、接続中も定期的に
//! 確かめ直す(ログアウトや権限の剥奪の後も流し続けないため)。クロスサイトの
//! ページからの接続は、他のAPIと同じくセッションCookieの`SameSite=Lax`で
//! 防ぐ(クロスサイトのWebSocketのハンドシェイクにはCookieが付かない)。

use std::collections::HashMap;
use std::time::Duration;

use axum::extract::FromRequestParts;
use axum::extract::State;
use axum::extract::ws::{Message, WebSocket, WebSocketUpgrade};
use axum::http::{HeaderMap, Request};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use tokio::time::{Instant, MissedTickBehavior};

use crate::auth::{AuthUser, TasksAccess};
use crate::handlers::tasks::{TaskDashboardDto, build_dashboard};
use crate::state::AppState;
use crate::task_runtime::TaskProgress;
use crate::tasks;

/// 進捗を送る最短の間隔。進捗イベントはページ・バイト単位で頻繁に来るため、
/// 変わるたびには送らず、この間隔に間引いてまとめて送る。
const PROGRESS_MIN_INTERVAL: Duration = Duration::from_millis(500);
/// 稼働状況を購読している間に送る間隔(速度の推移が秒単位で動くため、変更
/// 通知ではなく一定間隔で送る)。
const DASHBOARD_INTERVAL: Duration = Duration::from_secs(2);
/// 接続中に認証を確かめ直す間隔。
const REAUTH_INTERVAL: Duration = Duration::from_secs(60);
/// 切れた接続(スリープ・回線断)を検出するためのPingの間隔。
const PING_INTERVAL: Duration = Duration::from_secs(30);

#[derive(Debug, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ClientMessage {
    /// 指定したタスクの進捗を追跡する。実行中でない(または他人の)タスクには
    /// すぐに`finished`を返す。
    Watch {
        ids: Vec<String>,
    },
    Unwatch {
        ids: Vec<String>,
    },
    /// 稼働状況画面のデータの購読を切り替える。
    Dashboard {
        enabled: bool,
    },
}

#[derive(Serialize)]
#[serde(tag = "type", rename_all = "camelCase")]
enum ServerMessage<'a> {
    /// 追跡中のタスクの変化をまとめたもの。タスクごとに別のメッセージにすると、
    /// 多数のタスクを同時に動かしたときにブラウザが受信のたびに画面を描き直す
    /// ため、1回の送信分を1つにまとめる。
    Updates {
        /// 最新の進捗(前回送った内容から変わったものだけ)。
        progress: Vec<ProgressUpdate<'a>>,
        /// 実行中でなくなった(完了・失敗・中断)タスク。結果はタスク一覧の
        /// `lastResult`等で確かめる。以後このタスクは追跡しない。
        finished: Vec<&'a str>,
    },
    Dashboard {
        dashboard: &'a TaskDashboardDto,
    },
}

#[derive(Serialize)]
struct ProgressUpdate<'a> {
    id: &'a str,
    progress: &'a TaskProgress,
}

/// タスクの進捗・稼働状況のWebSocket。メッセージの形はモジュールのドキュメント参照。
#[utoipa::path(
    get,
    path = "/api/tasks/events",
    tag = "tasks",
    responses((status = 101, description = "WebSocketへ切り替えました")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn events(
    TasksAccess(user): TasksAccess,
    State(state): State<AppState>,
    headers: HeaderMap,
    ws: WebSocketUpgrade,
) -> Response {
    ws.on_upgrade(move |socket| async move {
        Connection::new(state, user, headers).run(socket).await;
    })
}

struct Connection {
    state: AppState,
    user: AuthUser,
    /// 認証を確かめ直すために、アップグレード時のリクエストヘッダ(Cookie・
    /// Authorization)を覚えておく。
    headers: HeaderMap,
    /// 追跡中のタスクIDと、最後に送った進捗(JSON)。変わっていなければ送らない。
    watched: HashMap<String, Option<String>>,
    dashboard: bool,
}

/// 接続を閉じる理由(ログに残すほどではないので、ループを抜けるためだけに使う)。
struct Closed;

impl Connection {
    fn new(state: AppState, user: AuthUser, headers: HeaderMap) -> Self {
        Self {
            state,
            user,
            headers,
            watched: HashMap::new(),
            dashboard: false,
        }
    }

    async fn run(mut self, mut socket: WebSocket) {
        let mut changes = self.state.task_runtime.subscribe_changes();
        // 未送信の変更があるときの、次に送ってよい時刻。
        let mut flush_at: Option<Instant> = None;
        let mut last_flush = Instant::now() - PROGRESS_MIN_INTERVAL;

        let mut dashboard_tick = tokio::time::interval(DASHBOARD_INTERVAL);
        dashboard_tick.set_missed_tick_behavior(MissedTickBehavior::Delay);
        let mut reauth_tick = tokio::time::interval_at(Instant::now() + REAUTH_INTERVAL, REAUTH_INTERVAL);
        let mut ping_tick = tokio::time::interval_at(Instant::now() + PING_INTERVAL, PING_INTERVAL);

        loop {
            let result = tokio::select! {
                msg = socket.recv() => match msg {
                    Some(Ok(Message::Text(text))) => self.handle_client_message(&mut socket, &text, &mut dashboard_tick).await,
                    Some(Ok(Message::Close(_))) | None | Some(Err(_)) => Err(Closed),
                    // Pingへの応答はaxum(tungstenite)が自動で返す。
                    Some(Ok(_)) => Ok(()),
                },
                changed = changes.changed() => {
                    if changed.is_err() {
                        break;
                    }
                    if flush_at.is_none() && !self.watched.is_empty() {
                        flush_at = Some((last_flush + PROGRESS_MIN_INTERVAL).max(Instant::now()));
                    }
                    Ok(())
                }
                _ = tokio::time::sleep_until(flush_at.unwrap_or_else(Instant::now)), if flush_at.is_some() => {
                    flush_at = None;
                    last_flush = Instant::now();
                    self.flush_progress(&mut socket).await
                }
                _ = dashboard_tick.tick(), if self.dashboard => self.send_dashboard(&mut socket).await,
                _ = reauth_tick.tick() => self.reauthenticate().await,
                _ = ping_tick.tick() => socket.send(Message::Ping(Default::default())).await.map_err(|_| Closed),
            };
            if result.is_err() {
                break;
            }
        }
        let _ = socket.send(Message::Close(None)).await;
    }

    async fn handle_client_message(
        &mut self,
        socket: &mut WebSocket,
        text: &str,
        dashboard_tick: &mut tokio::time::Interval,
    ) -> Result<(), Closed> {
        // 不正なメッセージは無視する(接続は切らない)。
        let Ok(msg) = serde_json::from_str::<ClientMessage>(text) else {
            return Ok(());
        };
        match msg {
            ClientMessage::Watch { ids } => {
                let mut not_owned = Vec::new();
                for id in ids {
                    if self.watched.contains_key(&id) {
                        continue;
                    }
                    // 他人のタスクIDを推測されて進捗を覗かれないよう、`progress`と
                    // 同じく所有権をDBで確かめる。見つからなければ実行中でない
                    // ものと同じく`finished`を返す(存在を区別させない)。
                    let owned = matches!(tasks::get(&self.state.db, &self.user.id, &id).await, Ok(Some(_)));
                    if owned {
                        self.watched.insert(id, None);
                    } else {
                        not_owned.push(id);
                    }
                }
                // 登録した時点の状態をすぐ返す(既に終わっていれば`finished`)。
                self.flush_progress_with(socket, not_owned).await
            }
            ClientMessage::Unwatch { ids } => {
                for id in ids {
                    self.watched.remove(&id);
                }
                Ok(())
            }
            ClientMessage::Dashboard { enabled } => {
                self.dashboard = enabled;
                // 有効にしたらすぐに1回送る(次の`tick`は直後に即時発火する)。
                if enabled {
                    dashboard_tick.reset_immediately();
                }
                Ok(())
            }
        }
    }

    async fn flush_progress(&mut self, socket: &mut WebSocket) -> Result<(), Closed> {
        self.flush_progress_with(socket, Vec::new()).await
    }

    /// 追跡中のタスクの変化を1つのメッセージにまとめて送る。`finished`は
    /// 追跡中のもの以外に「実行中でない」と返すタスク。変化が無ければ何も送らない。
    async fn flush_progress_with(&mut self, socket: &mut WebSocket, mut finished: Vec<String>) -> Result<(), Closed> {
        let runtime = &self.state.task_runtime;
        let mut changed = Vec::new();
        for (id, last_sent) in &mut self.watched {
            match runtime.get_progress(id) {
                Some(progress) => {
                    let json = serde_json::to_string(&progress).unwrap_or_default();
                    if last_sent.as_deref() != Some(json.as_str()) {
                        *last_sent = Some(json);
                        changed.push((id.clone(), progress));
                    }
                }
                None => finished.push(id.clone()),
            }
        }
        for id in &finished {
            self.watched.remove(id);
        }
        if changed.is_empty() && finished.is_empty() {
            return Ok(());
        }
        let progress = changed
            .iter()
            .map(|(id, progress)| ProgressUpdate { id, progress })
            .collect();
        let finished = finished.iter().map(String::as_str).collect();
        send(socket, &ServerMessage::Updates { progress, finished }).await
    }

    async fn send_dashboard(&mut self, socket: &mut WebSocket) -> Result<(), Closed> {
        // DBの一時的なエラーでは接続を切らず、次の間隔で再試行する。
        match build_dashboard(&self.state, &self.user).await {
            Ok(dashboard) => send(socket, &ServerMessage::Dashboard { dashboard: &dashboard }).await,
            Err(e) => {
                crate::logging::log(&format!("警告: 稼働状況の取得に失敗しました: {e}"));
                Ok(())
            }
        }
    }

    /// アップグレード時と同じヘッダで認証を確かめ直す。セッションが無効に
    /// なった・タスク権限が外された場合は接続を閉じる(ブラウザは再接続を
    /// 試み、そこで401になる)。
    async fn reauthenticate(&mut self) -> Result<(), Closed> {
        let mut request = Request::new(());
        *request.headers_mut() = self.headers.clone();
        let (mut parts, ()) = request.into_parts();
        match TasksAccess::from_request_parts(&mut parts, &self.state).await {
            Ok(TasksAccess(user)) if user.id == self.user.id => {
                self.user = user;
                Ok(())
            }
            _ => Err(Closed),
        }
    }
}

async fn send(socket: &mut WebSocket, msg: &ServerMessage<'_>) -> Result<(), Closed> {
    let text = serde_json::to_string(msg).map_err(|_| Closed)?;
    socket.send(Message::Text(text.into())).await.map_err(|_| Closed)
}
