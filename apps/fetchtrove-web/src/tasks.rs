//! スクレイピングを「タスク」として保存し、手動または自動で実行できる
//! ようにするための永続データ(`tasks`テーブル、ユーザーごと)。
//!
//! 実行中フラグ・進捗スナップショットなど高頻度に書き換わる実行時状態は
//! ここでは持たず、[`crate::task_runtime::TaskRuntime`](プロセス内メモリ)
//! 側で管理する。「タスクの定義(このファイル、DB行)」と「実行中の
//! 一時状態(task_runtime.rs、メモリ)」を分離しているのがポイント。
//!
//! 自動実行のスケジューリング([`due_for_auto_run`])はここでは判定する
//! だけで、実際にワーカースレッドへコマンドを送るのは `main.rs` の
//! バックグラウンドループ側の役目。

use sea_orm::entity::prelude::*;
use sea_orm::{ActiveValue::Set, QueryOrder, QuerySelect};
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

use crate::db::Db;
use crate::task_runtime::TaskRuntime;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "tasks")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub user_id: String,
        pub name: String,
        pub url: String,
        pub output_dir: String,
        pub force: bool,
        pub enabled: bool,
        pub auto_run: bool,
        pub skip_known_listing: bool,
        pub use_page_cache: bool,
        pub download_external_links: bool,
        pub interval_minutes: i64,
        pub last_run_at: Option<i64>,
        pub last_result: Option<String>,
        pub last_succeeded: Option<i64>,
        pub last_failed: Option<i64>,
        pub last_skipped: Option<i64>,
        /// 直近実行で失敗した項目の一覧(JSON文字列、`FailedTaskItem`の配列)。
        /// SQLiteに配列型は無いため`favorites.tag_filters`と同じくJSON
        /// 文字列として保持する。
        pub last_failed_items: String,
        /// 直近実行で「取得待ち」だった件数(`UnavailableTaskItem`)。
        pub last_unavailable: Option<i64>,
        /// 直近実行で「取得待ち」だった項目の一覧(JSON文字列、`UnavailableTaskItem`の配列)。
        pub last_unavailable_items: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as TaskEntity, Model as TaskModel};

/// タスク実行で1件失敗した項目。URLを保持しているのは、UI側が失敗項目
/// ごとに「除外する」(`excluded_urls`への登録)操作を出せるようにする
/// ため(`DownloadEvent::ItemFailed`にもURLが乗っている)。
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct FailedTaskItem {
    pub url: String,
    pub title: String,
    pub error: String,
    /// HTTP 404等、恒久的に取得不可能と判断できる失敗だったか。UI側で
    /// 「404」バッジを出す判定にのみ使う(除外操作自体は404以外の
    /// 失敗項目にも出す)。
    pub not_found: bool,
}

/// タスク実行で「取得待ち」だった項目。取得元にまだ本体が無い(取得元で公開の
/// 準備が終わっていない等)ため今は取得できないが、失敗ではない。失敗履歴には
/// 残さず、次の実行で改めて試す。
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UnavailableTaskItem {
    pub url: String,
    pub title: String,
    /// 取得できない理由(プラグインが返したもの)。
    pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScrapeTask {
    pub id: String,
    pub name: String,
    pub url: String,
    pub output_dir: String,
    #[serde(default)]
    pub force: bool,
    /// 無効なタスクは、自動実行と一括実行の対象にしない(個別の「今すぐ実行」は
    /// 明示的な操作なので実行できる)。
    #[serde(default = "default_enabled")]
    pub enabled: bool,
    #[serde(default)]
    pub auto_run: bool,
    /// 一覧巡回(`crawl_top_listing`等)中、既にダウンロード済みのURLばかりの
    /// ページに到達した時点で打ち切る(対応しているプラグインでのみ意味を
    /// 持つ。対応していないプラグインでは何も変わらない)。
    #[serde(default)]
    pub skip_known_listing: bool,
    /// 一覧巡回中に実際にネットワークから取得したページをキャッシュし、
    /// 次回以降の実行では同じページ番号をネットワークからではなくキャッシュ
    /// から読み込む(対応しているプラグインでのみ意味を持つ)。
    ///
    /// 一覧に掲載される作品の表示順がクロールをまたいで変わらないことを
    /// 前提にした最適化であることに注意(新着順で新規作品が先頭に挿入
    /// される一覧のように順序が変わる一覧に対して有効にすると、キャッシュ
    /// された内容が実際の掲載内容とずれてしまう場合がある)。
    #[serde(default)]
    pub use_page_cache: bool,
    /// スクレイピングで保存した作品の本文に外部のファイル共有サービス(Mega・
    /// Rapidgator等)へのリンクがあれば、デブリッドサービス経由でダウンロードする
    /// (サーバー設定でデブリッドサービスが設定されている場合のみ)。
    #[serde(default)]
    pub download_external_links: bool,
    #[serde(default = "default_interval_minutes")]
    pub interval_minutes: i64,
    #[serde(default)]
    pub last_run_at: Option<i64>,
    #[serde(default)]
    pub last_result: Option<String>,
    /// 直近実行の成功/失敗/スキップ件数。UI側の「失敗あり」等の判定は、
    /// `last_result`(表示用の自由記述文字列)を正規表現でパースするのでは
    /// なく、こちらの構造化フィールドを見て行うこと(表示文言を変えても
    /// 判定ロジックが壊れないようにするため)。未実行なら`None`。
    #[serde(default)]
    pub last_succeeded: Option<i64>,
    #[serde(default)]
    pub last_failed: Option<i64>,
    #[serde(default)]
    pub last_skipped: Option<i64>,
    /// 直近実行で失敗した項目の一覧。UI(タスク詳細画面)がここから
    /// 個別に「除外する」操作を出す。
    #[serde(default)]
    pub last_failed_items: Vec<FailedTaskItem>,
    /// 直近実行で「取得待ち」だった件数(失敗には数えない)。未実行なら`None`。
    #[serde(default)]
    pub last_unavailable: Option<i64>,
    /// 直近実行で「取得待ち」だった項目の一覧。
    #[serde(default)]
    pub last_unavailable_items: Vec<UnavailableTaskItem>,
    #[serde(default)]
    pub created_at: i64,
}

fn default_enabled() -> bool {
    true
}

fn default_interval_minutes() -> i64 {
    60
}

impl From<TaskModel> for ScrapeTask {
    fn from(m: TaskModel) -> Self {
        ScrapeTask {
            id: m.id,
            name: m.name,
            url: m.url,
            output_dir: m.output_dir,
            force: m.force,
            enabled: m.enabled,
            auto_run: m.auto_run,
            skip_known_listing: m.skip_known_listing,
            use_page_cache: m.use_page_cache,
            download_external_links: m.download_external_links,
            interval_minutes: m.interval_minutes,
            last_run_at: m.last_run_at,
            last_result: m.last_result,
            last_succeeded: m.last_succeeded,
            last_failed: m.last_failed,
            last_skipped: m.last_skipped,
            last_failed_items: serde_json::from_str(&m.last_failed_items).unwrap_or_default(),
            last_unavailable: m.last_unavailable,
            last_unavailable_items: serde_json::from_str(&m.last_unavailable_items).unwrap_or_default(),
            created_at: m.created_at,
        }
    }
}

fn to_model(user_id: &str, t: &ScrapeTask) -> TaskModel {
    TaskModel {
        id: t.id.clone(),
        user_id: user_id.to_string(),
        name: t.name.clone(),
        url: t.url.clone(),
        output_dir: t.output_dir.clone(),
        force: t.force,
        enabled: t.enabled,
        auto_run: t.auto_run,
        skip_known_listing: t.skip_known_listing,
        use_page_cache: t.use_page_cache,
        download_external_links: t.download_external_links,
        interval_minutes: t.interval_minutes,
        last_run_at: t.last_run_at,
        last_result: t.last_result.clone(),
        last_succeeded: t.last_succeeded,
        last_failed: t.last_failed,
        last_skipped: t.last_skipped,
        last_failed_items: serde_json::to_string(&t.last_failed_items).unwrap_or_else(|_| "[]".to_string()),
        last_unavailable: t.last_unavailable,
        last_unavailable_items: serde_json::to_string(&t.last_unavailable_items).unwrap_or_else(|_| "[]".to_string()),
        created_at: t.created_at,
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

/// 単一プロセス内で衝突しなければ十分なので、時刻+連番の簡易IDを使う。
pub fn generate_id() -> String {
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!(
        "{:x}-{:x}",
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0),
        seq
    )
}

#[derive(Default, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TaskPatch {
    pub name: Option<String>,
    pub url: Option<String>,
    pub output_dir: Option<String>,
    pub force: Option<bool>,
    pub enabled: Option<bool>,
    pub auto_run: Option<bool>,
    pub skip_known_listing: Option<bool>,
    pub use_page_cache: Option<bool>,
    pub download_external_links: Option<bool>,
    pub interval_minutes: Option<i64>,
}

pub async fn list(db: &Db, user_id: &str) -> Result<Vec<ScrapeTask>, DbErr> {
    let rows = TaskEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .order_by_asc(Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// 全ユーザーのタスクの出力先(入力されたまま)。
pub async fn output_dirs(db: &Db) -> Result<Vec<String>, DbErr> {
    TaskEntity::find()
        .select_only()
        .column(Column::OutputDir)
        .distinct()
        .into_tuple()
        .all(db)
        .await
}

pub async fn get(db: &Db, user_id: &str, id: &str) -> Result<Option<ScrapeTask>, DbErr> {
    let row = TaskEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .filter(Column::Id.eq(id.to_string()))
        .one(db)
        .await?;
    Ok(row.map(Into::into))
}

pub async fn create(db: &Db, user_id: &str, mut task: ScrapeTask) -> Result<ScrapeTask, DbErr> {
    task.created_at = now_unix();
    let model = to_model(user_id, &task);
    let am: ActiveModel = model.into();
    am.insert(db).await?;
    Ok(task)
}

/// 旧グローバルJSON(`scrape-tasks.json`)からの一括移行専用。`create`と
/// 違い、渡された`created_at`/`last_run_at`/`last_result`をそのまま使う
/// (新規作成では常に空になるべきだが、移行時は元の値を保ちたいため)。
pub async fn restore(db: &Db, user_id: &str, task: &ScrapeTask) -> Result<(), DbErr> {
    let model = to_model(user_id, task);
    let am: ActiveModel = model.into();
    am.insert(db).await?;
    Ok(())
}

/// 既存タスクのURL/名前/オプションを更新する(実行結果フィールドは触らない)。
pub async fn update(db: &Db, user_id: &str, id: &str, patch: TaskPatch) -> Result<Option<ScrapeTask>, DbErr> {
    let Some(mut task) = get(db, user_id, id).await? else {
        return Ok(None);
    };
    if let Some(v) = patch.name {
        task.name = v;
    }
    if let Some(v) = patch.url {
        task.url = v;
    }
    if let Some(v) = patch.output_dir {
        task.output_dir = v;
    }
    if let Some(v) = patch.force {
        task.force = v;
    }
    if let Some(v) = patch.enabled {
        task.enabled = v;
    }
    if let Some(v) = patch.auto_run {
        task.auto_run = v;
    }
    if let Some(v) = patch.skip_known_listing {
        task.skip_known_listing = v;
    }
    if let Some(v) = patch.use_page_cache {
        task.use_page_cache = v;
    }
    if let Some(v) = patch.download_external_links {
        task.download_external_links = v;
    }
    if let Some(v) = patch.interval_minutes {
        task.interval_minutes = v;
    }
    let mut am = ActiveModel {
        id: Set(id.to_string()),
        ..Default::default()
    };
    am.name = Set(task.name.clone());
    am.url = Set(task.url.clone());
    am.output_dir = Set(task.output_dir.clone());
    am.force = Set(task.force);
    am.enabled = Set(task.enabled);
    am.auto_run = Set(task.auto_run);
    am.skip_known_listing = Set(task.skip_known_listing);
    am.use_page_cache = Set(task.use_page_cache);
    am.download_external_links = Set(task.download_external_links);
    am.interval_minutes = Set(task.interval_minutes);
    TaskEntity::update(am).exec(db).await?;
    Ok(Some(task))
}

pub async fn delete(db: &Db, user_id: &str, id: &str) -> Result<bool, DbErr> {
    let result = TaskEntity::delete_many()
        .filter(Column::UserId.eq(user_id.to_string()))
        .filter(Column::Id.eq(id.to_string()))
        .exec(db)
        .await?;
    Ok(result.rows_affected > 0)
}

/// 直近実行の成功/失敗/スキップ/取得待ち件数。[`record_result`]に渡す。
#[derive(Debug, Clone, Copy, Default)]
pub struct TaskResultCounts {
    pub succeeded: u32,
    pub failed: u32,
    pub skipped: u32,
    pub unavailable: u32,
}

/// 実行結果の表示用の要約(例:「成功3件 / スキップ0件 / 取得待ち2件 / 失敗1件」)。
/// 取得待ちは、1件も無ければ書かない。
pub fn result_summary(succeeded: i64, skipped: i64, unavailable: i64, failed: i64) -> String {
    let unavailable = if unavailable > 0 {
        format!(" / 取得待ち{unavailable}件")
    } else {
        String::new()
    };
    format!("成功{succeeded}件 / スキップ{skipped}件{unavailable} / 失敗{failed}件")
}

/// 実行結果(最終実行時刻・表示用の要約・構造化された件数・失敗項目一覧)を
/// 記録する。`summary`は表示用の自由記述文字列(例:「成功3件 / スキップ0件
/// / 失敗1件」)、`counts`はUI側のロジック判定に使う構造化フィールド
/// (`last_succeeded`等)、`failed_items`はタスク詳細画面が個別に「除外する」
/// 操作を出すための失敗項目一覧。
pub async fn record_result(
    db: &Db,
    user_id: &str,
    id: &str,
    summary: &str,
    counts: TaskResultCounts,
    failed_items: &[FailedTaskItem],
    unavailable_items: &[UnavailableTaskItem],
) -> Result<(), DbErr> {
    let Some(_) = get(db, user_id, id).await? else {
        return Ok(());
    };
    let mut am = ActiveModel {
        id: Set(id.to_string()),
        ..Default::default()
    };
    am.last_run_at = Set(Some(now_unix()));
    am.last_result = Set(Some(summary.to_string()));
    am.last_succeeded = Set(Some(counts.succeeded as i64));
    am.last_failed = Set(Some(counts.failed as i64));
    am.last_skipped = Set(Some(counts.skipped as i64));
    am.last_failed_items = Set(serde_json::to_string(failed_items).unwrap_or_else(|_| "[]".to_string()));
    am.last_unavailable = Set(Some(counts.unavailable as i64));
    am.last_unavailable_items = Set(serde_json::to_string(unavailable_items).unwrap_or_else(|_| "[]".to_string()));
    TaskEntity::update(am).exec(db).await?;
    Ok(())
}

/// 失敗項目1件を単独で再実行した結果。[`record_retry_result`]に渡す。
#[derive(Debug, Clone)]
pub enum RetryOutcome {
    /// ダウンロードに成功した。
    Succeeded,
    /// 既にダウンロード済み・除外設定済みでスキップされた(=もう失敗項目ではない)。
    Skipped,
    /// 再び失敗した(エラー内容を新しいものに差し替える)。
    Failed(FailedTaskItem),
    /// 取得元にまだ本体が無かった(失敗項目から取得待ちへ移す)。
    Unavailable(UnavailableTaskItem),
    /// 成否が分からないまま終わった(中断・プラグイン未検出等)。何も変えない。
    Unknown,
}

/// 失敗項目の単独再実行の結果を、直近実行の結果へ反映する。フル実行の
/// [`record_result`]と違い、`last_run_at`は更新しない(自動実行の間隔の
/// 起点をずらさないため)。`url`が現在の失敗項目一覧に無ければ何もしない。
pub async fn record_retry_result(
    db: &Db,
    user_id: &str,
    id: &str,
    url: &str,
    outcome: RetryOutcome,
) -> Result<(), DbErr> {
    let Some(mut task) = get(db, user_id, id).await? else {
        return Ok(());
    };
    let Some(pos) = task.last_failed_items.iter().position(|i| i.url == url) else {
        return Ok(());
    };
    let dec = |v: Option<i64>| v.map(|n| (n - 1).max(0));
    let inc = |v: Option<i64>| Some(v.unwrap_or(0) + 1);
    match outcome {
        RetryOutcome::Unknown => return Ok(()),
        RetryOutcome::Failed(item) => task.last_failed_items[pos] = item,
        RetryOutcome::Succeeded => {
            task.last_failed_items.remove(pos);
            task.last_failed = dec(task.last_failed);
            task.last_succeeded = inc(task.last_succeeded);
        }
        RetryOutcome::Skipped => {
            task.last_failed_items.remove(pos);
            task.last_failed = dec(task.last_failed);
            task.last_skipped = inc(task.last_skipped);
        }
        RetryOutcome::Unavailable(item) => {
            task.last_failed_items.remove(pos);
            task.last_failed = dec(task.last_failed);
            task.last_unavailable = inc(task.last_unavailable);
            task.last_unavailable_items.retain(|i| i.url != item.url);
            task.last_unavailable_items.push(item);
        }
    }
    let summary = result_summary(
        task.last_succeeded.unwrap_or(0),
        task.last_skipped.unwrap_or(0),
        task.last_unavailable.unwrap_or(0),
        task.last_failed.unwrap_or(0),
    );
    let mut am = ActiveModel {
        id: Set(id.to_string()),
        ..Default::default()
    };
    am.last_result = Set(Some(summary));
    am.last_succeeded = Set(task.last_succeeded);
    am.last_failed = Set(task.last_failed);
    am.last_skipped = Set(task.last_skipped);
    am.last_failed_items = Set(serde_json::to_string(&task.last_failed_items).unwrap_or_else(|_| "[]".to_string()));
    am.last_unavailable = Set(task.last_unavailable);
    am.last_unavailable_items =
        Set(serde_json::to_string(&task.last_unavailable_items).unwrap_or_else(|_| "[]".to_string()));
    TaskEntity::update(am).exec(db).await?;
    Ok(())
}

/// タスク自体と自動実行が有効で、実行中でもなく、かつ前回実行からの経過時間が
/// 間隔以上(未実行なら常に対象)のタスクを返す。「実行中でない」の
/// 判定はプロセス内メモリ([`TaskRuntime`])を見る必要があるため、
/// `runtime`を受け取る。
pub async fn due_for_auto_run(db: &Db, user_id: &str, runtime: &TaskRuntime) -> Result<Vec<ScrapeTask>, DbErr> {
    let now = now_unix();
    let tasks = list(db, user_id).await?;
    Ok(tasks
        .into_iter()
        .filter(|t| {
            if !t.enabled || !t.auto_run || runtime.is_running(&t.id) {
                return false;
            }
            match t.last_run_at {
                None => true,
                Some(last) => now.saturating_sub(last) >= t.interval_minutes.saturating_mul(60),
            }
        })
        .collect())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    fn sample_task(name: &str, url: &str) -> ScrapeTask {
        ScrapeTask {
            id: generate_id(),
            name: name.to_string(),
            url: url.to_string(),
            output_dir: "output".to_string(),
            force: false,
            enabled: true,
            auto_run: false,
            skip_known_listing: false,
            use_page_cache: false,
            download_external_links: false,
            interval_minutes: 60,
            last_run_at: None,
            last_result: None,
            last_succeeded: None,
            last_failed: None,
            last_skipped: None,
            last_failed_items: vec![],
            last_unavailable: None,
            last_unavailable_items: vec![],
            created_at: 0,
        }
    }

    pub(crate) fn task_saving_to(name: &str, output_dir: &str) -> ScrapeTask {
        ScrapeTask {
            output_dir: output_dir.to_string(),
            ..sample_task(name, "https://example.com/list")
        }
    }

    #[tokio::test]
    async fn create_list_update_delete_round_trip() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "alice", "pw", false).await.unwrap();

        let created = create(&db, &user.id, sample_task("Task A", "https://example.com/a"))
            .await
            .unwrap();
        assert_eq!(list(&db, &user.id).await.unwrap().len(), 1);

        let patch = TaskPatch {
            name: Some("Renamed".to_string()),
            ..Default::default()
        };
        let updated = update(&db, &user.id, &created.id, patch).await.unwrap().unwrap();
        assert_eq!(updated.name, "Renamed");
        assert_eq!(
            updated.url, "https://example.com/a",
            "パッチしていないフィールドは維持される"
        );

        assert!(delete(&db, &user.id, &created.id).await.unwrap());
        assert!(list(&db, &user.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn tasks_are_scoped_per_user() {
        let db = memory_db().await;
        let alice = crate::users::create(&db, "alice2", "pw", false).await.unwrap();
        let bob = crate::users::create(&db, "bob2", "pw", false).await.unwrap();

        create(&db, &alice.id, sample_task("Alice's task", "https://example.com/a"))
            .await
            .unwrap();

        assert_eq!(list(&db, &alice.id).await.unwrap().len(), 1);
        assert_eq!(list(&db, &bob.id).await.unwrap().len(), 0, "他人のタスクは見えない");
    }

    #[tokio::test]
    async fn due_for_auto_run_respects_interval_and_running_guard() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "carol", "pw", false).await.unwrap();
        let runtime = TaskRuntime::new();

        let mut task = sample_task("Auto task", "https://example.com/c");
        task.auto_run = true;
        let created = create(&db, &user.id, task).await.unwrap();

        // 未実行(last_run_at = None)なら常に対象。
        assert_eq!(due_for_auto_run(&db, &user.id, &runtime).await.unwrap().len(), 1);

        // 無効なタスクは自動実行が有効でも対象外。
        let patch = |enabled| TaskPatch {
            enabled: Some(enabled),
            ..Default::default()
        };
        update(&db, &user.id, &created.id, patch(false)).await.unwrap();
        assert_eq!(due_for_auto_run(&db, &user.id, &runtime).await.unwrap().len(), 0);
        update(&db, &user.id, &created.id, patch(true)).await.unwrap();

        // 直近実行済み(間隔未経過)なら対象外。
        record_result(
            &db,
            &user.id,
            &created.id,
            "成功1件",
            TaskResultCounts {
                succeeded: 1,
                ..Default::default()
            },
            &[],
            &[],
        )
        .await
        .unwrap();
        assert_eq!(due_for_auto_run(&db, &user.id, &runtime).await.unwrap().len(), 0);
    }

    #[tokio::test]
    async fn record_result_round_trips_failed_items() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "dave", "pw", false).await.unwrap();
        let created = create(&db, &user.id, sample_task("Task D", "https://example.com/d"))
            .await
            .unwrap();

        let failed_items = vec![FailedTaskItem {
            url: "https://example.com/d/1".to_string(),
            title: "作品1".to_string(),
            error: "404 Not Found".to_string(),
            not_found: true,
        }];
        record_result(
            &db,
            &user.id,
            &created.id,
            "成功0件 / スキップ0件 / 失敗1件",
            TaskResultCounts {
                failed: 1,
                ..Default::default()
            },
            &failed_items,
            &[],
        )
        .await
        .unwrap();

        let reloaded = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert_eq!(reloaded.last_failed_items.len(), 1);
        assert_eq!(reloaded.last_failed_items[0].url, "https://example.com/d/1");
        assert!(reloaded.last_failed_items[0].not_found);
        assert_eq!(reloaded.last_unavailable, Some(0));
        assert!(reloaded.last_unavailable_items.is_empty());
    }

    #[tokio::test]
    async fn record_result_keeps_unavailable_items_apart_from_failures() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "frank", "pw", false).await.unwrap();
        let created = create(&db, &user.id, sample_task("Task F", "https://example.com/f"))
            .await
            .unwrap();
        let unavailable = vec![UnavailableTaskItem {
            url: "https://example.com/f/1".to_string(),
            title: "作品1".to_string(),
            reason: "まだ取り込まれていません".to_string(),
        }];
        let counts = TaskResultCounts {
            succeeded: 2,
            unavailable: 1,
            ..Default::default()
        };
        let summary = result_summary(2, 0, 1, 0);
        assert_eq!(summary, "成功2件 / スキップ0件 / 取得待ち1件 / 失敗0件");
        record_result(&db, &user.id, &created.id, &summary, counts, &[], &unavailable)
            .await
            .unwrap();

        let reloaded = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert_eq!(reloaded.last_failed, Some(0), "取得待ちは失敗に数えない");
        assert!(reloaded.last_failed_items.is_empty());
        assert_eq!(reloaded.last_unavailable, Some(1));
        assert_eq!(reloaded.last_unavailable_items[0].reason, "まだ取り込まれていません");
    }

    #[tokio::test]
    async fn record_retry_result_updates_failed_items_and_counts() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "erin", "pw", false).await.unwrap();
        let created = create(&db, &user.id, sample_task("Task E", "https://example.com/e"))
            .await
            .unwrap();
        let item = |n: u32, error: &str| FailedTaskItem {
            url: format!("https://example.com/e/{n}"),
            title: format!("作品{n}"),
            error: error.to_string(),
            not_found: false,
        };
        record_result(
            &db,
            &user.id,
            &created.id,
            "成功2件 / スキップ0件 / 失敗2件",
            TaskResultCounts {
                succeeded: 2,
                failed: 2,
                ..Default::default()
            },
            &[item(1, "timeout"), item(2, "timeout")],
            &[],
        )
        .await
        .unwrap();
        let before = get(&db, &user.id, &created.id).await.unwrap().unwrap();

        // 再び失敗: エラー内容だけ差し替わり、件数は変わらない。
        record_retry_result(
            &db,
            &user.id,
            &created.id,
            "https://example.com/e/1",
            RetryOutcome::Failed(item(1, "503")),
        )
        .await
        .unwrap();
        let t = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert_eq!(t.last_failed, Some(2));
        assert_eq!(t.last_failed_items[0].error, "503");

        // 成功: 一覧から消え、失敗-1 / 成功+1。実行時刻は動かさない。
        record_retry_result(
            &db,
            &user.id,
            &created.id,
            "https://example.com/e/1",
            RetryOutcome::Succeeded,
        )
        .await
        .unwrap();
        let t = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert_eq!(t.last_failed_items.len(), 1);
        assert_eq!((t.last_succeeded, t.last_failed), (Some(3), Some(1)));
        assert_eq!(t.last_result.as_deref(), Some("成功3件 / スキップ0件 / 失敗1件"));
        assert_eq!(t.last_run_at, before.last_run_at);

        // 不明な結果・一覧に無いURLは何も変えない。
        record_retry_result(
            &db,
            &user.id,
            &created.id,
            "https://example.com/e/2",
            RetryOutcome::Unknown,
        )
        .await
        .unwrap();
        record_retry_result(
            &db,
            &user.id,
            &created.id,
            "https://example.com/e/9",
            RetryOutcome::Succeeded,
        )
        .await
        .unwrap();
        let t = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert_eq!((t.last_failed_items.len(), t.last_succeeded), (1, Some(3)));

        // 取得待ち: 失敗項目から取得待ちへ移り、失敗-1 / 取得待ち+1。
        record_retry_result(
            &db,
            &user.id,
            &created.id,
            "https://example.com/e/2",
            RetryOutcome::Unavailable(UnavailableTaskItem {
                url: "https://example.com/e/2".to_string(),
                title: "作品2".to_string(),
                reason: "まだ取り込まれていません".to_string(),
            }),
        )
        .await
        .unwrap();
        let t = get(&db, &user.id, &created.id).await.unwrap().unwrap();
        assert!(t.last_failed_items.is_empty());
        assert_eq!((t.last_failed, t.last_unavailable), (Some(0), Some(1)));
        assert_eq!(t.last_unavailable_items[0].url, "https://example.com/e/2");
        assert_eq!(
            t.last_result.as_deref(),
            Some("成功3件 / スキップ0件 / 取得待ち1件 / 失敗0件")
        );
    }
}
