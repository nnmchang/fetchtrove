//! タスクの実行時状態(実行中フラグ・進捗スナップショット)。進捗イベントの
//! たびに書き換わる高頻度な状態なのでDBには入れず、プロセス内メモリで
//! 保持する(サーバー再起動で消えるが、実行中タスク自体もプロセスと
//! 一緒に終了するため実害はない)。タスクIDはシステム全体で一意なので、
//! ユーザーごとに分ける必要はない([`crate::tasks`]の永続データと違い、
//! ここはグローバルな1つの状態を全ユーザーで共有する)。

use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::Serialize;
use tokio::sync::watch;
use utoipa::ToSchema;

/// 実行中タスクの直近の進捗スナップショット(履歴ではなく最新状態のみ)。
/// ブラウザがリロードされてもポーリングで復元できるよう、進捗イベントが
/// 飛ぶたびにここへ書き込んでおく。実行中でなければエントリ自体が
/// 存在しない([`TaskRuntime::get_progress`] が `None` を返す)。
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskProgress {
    /// ワーカースレッドプールが全て塞がっており、まだ実際の処理(検索/
    /// ダウンロード)が始まっていない状態。`start_progress`で`true`のまま
    /// 登録され、ワーカーが[`crate::worker::DownloadEvent::Started`]を
    /// 送ってきた時点で`false`になる(それ以降は再び`true`に戻らない)。
    pub queued: bool,
    pub status: String,
    /// 検索/一覧展開フェーズ(`list_items`/`expand_urls`)の進捗。ダウンロード
    /// 対象の件数(`item_total`)が確定する前の段階なので、意味が異なる
    /// 別フィールドにしている。
    pub search_current: Option<u64>,
    pub search_total: Option<u64>,
    pub item_current: Option<u64>,
    pub item_total: Option<u64>,
    pub page_current: Option<u64>,
    pub page_total: Option<u64>,
    /// 実行開始からここまでに実際にダウンロードした累積バイト数。
    /// 速度表示はクライアント側でこれと経過時間から計算する
    /// (サーバー側では単位時間あたりのレートまでは持たない)。
    pub bytes_total: u64,
    /// この実行で成功/スキップ(既存・除外設定・削除した作品)/失敗した作品の件数。
    /// 稼働状況画面で実行中タスクの内訳を出すために使う。
    pub succeeded: u64,
    pub skipped: u64,
    pub failed: u64,
    /// 取得元にまだ本体が無く、今は取得できなかった作品の件数(失敗には数えない)。
    pub unavailable: u64,
    /// 実処理を始めた時刻(unix秒)。キュー待ちの間は実行を受け付けた時刻で、
    /// ワーカーが処理を始めた時点で置き換わる(残り時間の目安の計算に
    /// キュー待ちの時間を混ぜないため)。
    pub started_at: u64,
    /// 直近の完了ログ(発生順、最大[`MAX_PROGRESS_LOG_LINES`]件)。
    pub log: Vec<String>,
}

/// 進捗スナップショットに保持するログ行数の上限。長時間実行される
/// タスクでも無制限に増え続けないようにする。
pub const MAX_PROGRESS_LOG_LINES: usize = 20;

/// ダウンロード速度の履歴として保持する秒数(1秒単位のバケット)。
/// 稼働状況画面の速度グラフはこの範囲を描く。
pub const SPEED_HISTORY_SECS: usize = 600;

pub struct TaskRuntime {
    /// 実行中のタスクIDごとの中断フラグ。フラグ自体はワーカースレッド側
    /// (`worker.rs`)にも渡してあり、アイテム単位のループでこれが立って
    /// いれば処理を打ち切る。マップに存在すること自体が「実行中」の
    /// ガード(自動実行スケジューラが同じタスクを二重起動しないための
    /// ものでもある。手動実行時も入れる)。
    running: Mutex<HashMap<String, Arc<AtomicBool>>>,
    /// 実行中タスクIDごとの進捗スナップショット。
    progress: Mutex<HashMap<String, TaskProgress>>,
    /// ユーザーごとの、秒単位のダウンロードバイト数(`(unix秒, バイト数)`、
    /// 古い順)。ブラウザを閉じていても速度の推移を後から見られるよう
    /// サーバー側で集計する。タスクは他人のものと混ぜて見せないため
    /// ユーザー単位に分ける。
    transfer: Mutex<HashMap<String, VecDeque<(u64, u64)>>>,
    /// 進捗スナップショットが変わったことの通知。値そのものに意味は無く、
    /// 受信側(タスクの進捗のWebSocket、`handlers/task_events.rs`)は
    /// 「何か変わった」ことだけを受け取り、必要な分をスナップショットから
    /// 読み直す(イベントごとに送ると頻度が高すぎるため、受信側で間引く)。
    changed: watch::Sender<()>,
}

impl Default for TaskRuntime {
    fn default() -> Self {
        Self {
            running: Default::default(),
            progress: Default::default(),
            transfer: Default::default(),
            changed: watch::Sender::new(()),
        }
    }
}

impl TaskRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// 進捗スナップショットの変更通知を受け取る。
    pub fn subscribe_changes(&self) -> watch::Receiver<()> {
        self.changed.subscribe()
    }

    fn notify_changed(&self) {
        self.changed.send_replace(());
    }

    /// 実行開始を試みる。既に実行中なら`None`を返す(呼び出し側は実行
    /// しない)。成功した場合、ワーカースレッドに渡す中断フラグを返す
    /// (まだ`false`。`request_cancel`で立てるまでは中断されない)。
    pub fn try_start(&self, id: &str) -> Option<Arc<AtomicBool>> {
        let mut map = self.running.lock().expect("running mutex poisoned");
        if map.contains_key(id) {
            return None;
        }
        let flag = Arc::new(AtomicBool::new(false));
        map.insert(id.to_string(), flag.clone());
        Some(flag)
    }

    pub fn finish(&self, id: &str) {
        self.running.lock().expect("running mutex poisoned").remove(id);
    }

    pub fn is_running(&self, id: &str) -> bool {
        self.running.lock().expect("running mutex poisoned").contains_key(id)
    }

    /// `user_id`の`run_once`実行(IDが`"once:{user_id}:"`で始まるもの、
    /// `handlers/tasks.rs::run_once`参照)が今何件同時に走っているかを返す。
    ///
    /// `run_once`のIDはクライアントが自由な文字列を選べるため、連打される
    /// と際限なくこのマップに溜まりうる(ワーカー側のコマンドキューも
    /// 無制限のチャネルなので、背圧が無いと肥大し続ける)。呼び出し側で
    /// この件数に上限を設けることでバックプレッシャーをかける。
    pub fn count_running_once_for_user(&self, user_id: &str) -> usize {
        let prefix = format!("once:{user_id}:");
        self.running
            .lock()
            .expect("running mutex poisoned")
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .count()
    }

    /// 実行中タスクに中断を要求する。フラグを立てるだけで、実際に処理が
    /// 止まるのは次のアイテム境界(`worker.rs`のダウンロードループ)まで
    /// 待つ必要がある。対象が実行中でなければ`false`を返す。
    pub fn request_cancel(&self, id: &str) -> bool {
        match self.running.lock().expect("running mutex poisoned").get(id) {
            Some(flag) => {
                flag.store(true, Ordering::Relaxed);
                true
            }
            None => false,
        }
    }

    /// 進捗スナップショットの記録を開始する。ワーカースレッドがまだ
    /// このコマンドを処理し始めていない可能性があるため、`queued: true`
    /// で登録する(実際に処理が始まれば`update_progress`で`false`になる)。
    pub fn start_progress(&self, id: &str) {
        self.progress.lock().expect("progress mutex poisoned").insert(
            id.to_string(),
            TaskProgress {
                queued: true,
                status: "待機中(実行待ち)...".to_string(),
                started_at: now_unix(),
                ..Default::default()
            },
        );
        self.notify_changed();
    }

    /// 実行中であれば進捗スナップショットを更新する。実行中でなければ
    /// (既に完了して`clear_progress`済みなら)何もしない。
    pub fn update_progress(&self, id: &str, f: impl FnOnce(&mut TaskProgress)) {
        let mut map = self.progress.lock().expect("progress mutex poisoned");
        if let Some(p) = map.get_mut(id) {
            f(p);
            drop(map);
            self.notify_changed();
        }
    }

    /// リロード後のブラウザがポーリングで参照する用途。実行中でなければ
    /// `None`(=完了しているので一覧の`lastRunAt`/`lastResult`を見ればよい)。
    pub fn get_progress(&self, id: &str) -> Option<TaskProgress> {
        self.progress.lock().expect("progress mutex poisoned").get(id).cloned()
    }

    pub fn clear_progress(&self, id: &str) {
        let removed = self.progress.lock().expect("progress mutex poisoned").remove(id);
        if removed.is_some() {
            self.notify_changed();
        }
    }

    /// 実行中の全タスクの進捗スナップショット(IDとの組)。稼働状況画面が
    /// ワーカーの使用数を数えたり、自分のタスク分を抜き出したりするのに使う。
    pub fn all_progress(&self) -> Vec<(String, TaskProgress)> {
        self.progress
            .lock()
            .expect("progress mutex poisoned")
            .iter()
            .map(|(id, p)| (id.clone(), p.clone()))
            .collect()
    }

    /// `user_id`のタスクがダウンロードした`bytes`を、現在の秒のバケットへ足す。
    pub fn record_bytes(&self, user_id: &str, bytes: u64) {
        self.record_bytes_at(user_id, bytes, now_unix());
    }

    fn record_bytes_at(&self, user_id: &str, bytes: u64, now: u64) {
        let mut map = self.transfer.lock().expect("transfer mutex poisoned");
        let buckets = map.entry(user_id.to_string()).or_default();
        match buckets.back_mut() {
            Some((sec, total)) if *sec == now => *total += bytes,
            _ => buckets.push_back((now, bytes)),
        }
        let oldest = now.saturating_sub(SPEED_HISTORY_SECS as u64 - 1);
        while buckets.front().is_some_and(|(sec, _)| *sec < oldest) {
            buckets.pop_front();
        }
    }

    /// `user_id`の直近[`SPEED_HISTORY_SECS`]秒ぶんの、1秒ごとのダウンロード
    /// バイト数(古い順、最後の要素が`now`の秒)。記録の無い秒は0で埋める。
    pub fn speed_history(&self, user_id: &str, now: u64) -> Vec<u64> {
        let mut out = vec![0u64; SPEED_HISTORY_SECS];
        let map = self.transfer.lock().expect("transfer mutex poisoned");
        let Some(buckets) = map.get(user_id) else {
            return out;
        };
        let oldest = now.saturating_sub(SPEED_HISTORY_SECS as u64 - 1);
        for &(sec, bytes) in buckets {
            if sec >= oldest && sec <= now {
                out[(sec - oldest) as usize] += bytes;
            }
        }
        out
    }
}

pub fn now_unix() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_start_rejects_double_start_and_finish_frees_the_slot() {
        let runtime = TaskRuntime::new();
        assert!(runtime.try_start("t1").is_some());
        assert!(runtime.try_start("t1").is_none(), "既に実行中なら二重に開始できない");
        assert!(runtime.is_running("t1"));

        runtime.finish("t1");
        assert!(!runtime.is_running("t1"));
        assert!(runtime.try_start("t1").is_some(), "finish後は再度開始できる");
    }

    #[test]
    fn request_cancel_sets_the_flag_returned_by_try_start() {
        let runtime = TaskRuntime::new();
        let flag = runtime.try_start("t1").unwrap();
        assert!(!flag.load(Ordering::Relaxed));

        assert!(runtime.request_cancel("t1"), "実行中タスクへの中断要求は成功する");
        assert!(flag.load(Ordering::Relaxed), "try_startが返したのと同じフラグが立つ");
    }

    #[test]
    fn request_cancel_on_unknown_or_finished_task_returns_false() {
        let runtime = TaskRuntime::new();
        assert!(!runtime.request_cancel("no-such-task"));

        runtime.try_start("t1").unwrap();
        runtime.finish("t1");
        assert!(!runtime.request_cancel("t1"), "完了済みタスクへの中断要求は失敗する");
    }

    #[test]
    fn speed_history_sums_bytes_per_second_and_fills_gaps_with_zero() {
        let runtime = TaskRuntime::new();
        runtime.record_bytes_at("u1", 100, 1000);
        runtime.record_bytes_at("u1", 50, 1000);
        runtime.record_bytes_at("u1", 30, 1002);
        runtime.record_bytes_at("u2", 999, 1002);

        let history = runtime.speed_history("u1", 1002);
        assert_eq!(history.len(), SPEED_HISTORY_SECS);
        assert_eq!(&history[SPEED_HISTORY_SECS - 3..], &[150, 0, 30]);
        assert_eq!(history.iter().sum::<u64>(), 180, "他ユーザーの分は混ざらない");
    }

    #[test]
    fn speed_history_drops_buckets_older_than_the_window() {
        let runtime = TaskRuntime::new();
        runtime.record_bytes_at("u1", 100, 1000);
        let later = 1000 + SPEED_HISTORY_SECS as u64;
        runtime.record_bytes_at("u1", 7, later);

        let history = runtime.speed_history("u1", later);
        assert_eq!(history.iter().sum::<u64>(), 7);
        assert_eq!(runtime.transfer.lock().unwrap()["u1"].len(), 1, "古いバケットは捨てる");
        assert!(runtime.speed_history("nobody", later).iter().all(|&b| b == 0));
    }
}
