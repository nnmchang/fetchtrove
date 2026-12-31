//! 作品の本文にある外部のファイル共有サービス(Mega・Rapidgator等)へのリンクを、
//! デブリッドサービス経由でダウンロードする(`fetchtrove::debrid`)。
//!
//! ダウンロードは、タスク実行で作品を保存した直後(タスクの設定で有効な場合)か、
//! 作品の詳細画面からの操作で始まる。ファイルは数GBになりうるため、作品の
//! スクレイピング(ワーカースレッド)とは切り離し、ここで少数ずつ([`CONCURRENCY`])
//! バックグラウンドで落とす。状況は`external_downloads`テーブル(リンク単位)に
//! 記録し、受信中のバイト数だけはメモリ([`ExternalDownloads`])に持つ。
//!
//! 保存先は作品の隣の`<作品名>.files/`フォルダ([`files_dir_for`]。作品のページ以外の
//! 添付ファイルと同じ場所)。`ComicInfo.xml`を持たないフォルダなので、ライブラリの
//! 走査では作品として扱われない。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use serde::Serialize;
use tokio::sync::Semaphore;
use utoipa::ToSchema;

use fetchtrove::cbz::files_dir_for;
use fetchtrove::staging::StagingDir;

use crate::app_settings;
use crate::db::Db;
use crate::state::AppState;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "external_downloads")]
    pub struct Model {
        /// ダウンロードしたホスターのリンク。同じリンクは作品をまたいで1回だけ落とす。
        #[sea_orm(primary_key, auto_increment = false)]
        pub link_url: String,
        /// ダウンロードを始めた作品の実パス(保存先フォルダの基準)。
        pub work_path: String,
        /// [`super::DownloadStatus`]の値。
        pub status: String,
        /// 保存したファイルの実パス(完了時のみ)。フォルダのリンクなら、中のファイルを
        /// 入れたフォルダ。
        pub file_path: Option<String>,
        pub file_name: Option<String>,
        pub file_size: Option<i64>,
        /// 失敗時のエラーメッセージ。
        pub error: Option<String>,
        pub updated_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as ExternalDownloadEntity, Model};

/// 同時に行うダウンロードの数。デブリッドサービスは同時接続数を制限していることが
/// 多く、1件が数GBになりうるため、少なめにしている。
const CONCURRENCY: usize = 2;

/// リンク1件のダウンロード状況。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum DownloadStatus {
    /// 順番待ち(同時に行うダウンロードの数の枠が空くのを待っている)。
    Queued,
    Running,
    Done,
    Failed,
}

impl DownloadStatus {
    fn as_str(self) -> &'static str {
        match self {
            Self::Queued => "queued",
            Self::Running => "running",
            Self::Done => "done",
            Self::Failed => "failed",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [Self::Queued, Self::Running, Self::Done, Self::Failed]
            .into_iter()
            .find(|s| s.as_str() == value)
    }

    pub fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Running)
    }
}

/// `external_downloads`テーブルの1行を読みやすくしたもの。
#[derive(Debug, Clone)]
pub struct DownloadRecord {
    pub status: DownloadStatus,
    pub file_path: Option<PathBuf>,
    pub file_name: Option<String>,
    pub file_size: Option<u64>,
    pub error: Option<String>,
}

impl From<Model> for DownloadRecord {
    fn from(m: Model) -> Self {
        let mut status = DownloadStatus::parse(&m.status).unwrap_or(DownloadStatus::Failed);
        let file_path = m.file_path.map(PathBuf::from);
        // 完了済みでも、ファイルが消されていれば未ダウンロードと同じに扱う
        // (詳細画面から再度ダウンロードできるようにする)。
        if status == DownloadStatus::Done && !file_path.as_ref().is_some_and(|p| p.exists()) {
            status = DownloadStatus::Failed;
        }
        Self {
            status,
            file_path,
            file_name: m.file_name,
            file_size: m.file_size.map(|s| s.max(0) as u64),
            error: m.error,
        }
    }
}

/// 実行中のダウンロードの受信状況(プロセス内メモリ)。
pub struct ExternalDownloads {
    permits: Arc<Semaphore>,
    /// リンク → (受信済みバイト数, 全体の大きさ)。
    progress: Mutex<HashMap<String, (u64, Option<u64>)>>,
    /// ライブラリのルート → 受信中の一時ファイルを置く作業フォルダ。
    staging: Mutex<HashMap<PathBuf, Arc<StagingDir>>>,
}

impl ExternalDownloads {
    pub fn new() -> Self {
        Self {
            permits: Arc::new(Semaphore::new(CONCURRENCY)),
            progress: Mutex::new(HashMap::new()),
            staging: Mutex::new(HashMap::new()),
        }
    }

    /// ライブラリのルート`root`の作業フォルダ(初回に作る)。作れなければ`None`
    /// (一時ファイルは保存先のフォルダに作る)。
    fn staging_dir(&self, root: &Path) -> Option<Arc<StagingDir>> {
        let mut staging = self
            .staging
            .lock()
            .expect("外部ダウンロードの作業フォルダのMutexが破損しています");
        if let Some(dir) = staging.get(root) {
            return Some(Arc::clone(dir));
        }
        match StagingDir::create_in(root) {
            Ok(dir) => Some(Arc::clone(staging.entry(root.to_path_buf()).or_insert(Arc::new(dir)))),
            Err(e) => {
                crate::logging::log(&format!(
                    "警告: 一時ファイル用のフォルダを作れませんでした({}): {e}",
                    root.display()
                ));
                None
            }
        }
    }

    /// 受信中のリンクの(受信済みバイト数, 全体の大きさ)。
    pub fn progress(&self, link: &str) -> Option<(u64, Option<u64>)> {
        self.progress
            .lock()
            .expect("外部ダウンロードの進捗のMutexが破損しています")
            .get(link)
            .copied()
    }

    fn add_progress(&self, link: &str, bytes: u64, total: Option<u64>) {
        let mut progress = self
            .progress
            .lock()
            .expect("外部ダウンロードの進捗のMutexが破損しています");
        let entry = progress.entry(link.to_string()).or_insert((0, None));
        entry.0 += bytes;
        entry.1 = total;
    }

    fn clear_progress(&self, link: &str) {
        self.progress
            .lock()
            .expect("外部ダウンロードの進捗のMutexが破損しています")
            .remove(link);
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub async fn get(db: &Db, link: &str) -> Result<Option<DownloadRecord>, DbErr> {
    Ok(ExternalDownloadEntity::find_by_id(link.to_string())
        .one(db)
        .await?
        .map(Into::into))
}

/// `links`のうち記録があるものの状況。
pub async fn get_many(db: &Db, links: &[String]) -> Result<HashMap<String, DownloadRecord>, DbErr> {
    let rows = ExternalDownloadEntity::find()
        .filter(Column::LinkUrl.is_in(links.iter().cloned()))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|m| (m.link_url.clone(), m.into())).collect())
}

async fn save(db: &Db, link: &str, work_path: &Path, status: DownloadStatus) -> Result<(), DbErr> {
    let am = ActiveModel {
        link_url: Set(link.to_string()),
        work_path: Set(work_path.display().to_string()),
        status: Set(status.as_str().to_string()),
        file_path: Set(None),
        file_name: Set(None),
        file_size: Set(None),
        error: Set(None),
        updated_at: Set(now_unix()),
    };
    ExternalDownloadEntity::insert(am)
        .on_conflict(
            sea_orm::sea_query::OnConflict::column(Column::LinkUrl)
                .update_columns([
                    Column::WorkPath,
                    Column::Status,
                    Column::FilePath,
                    Column::FileName,
                    Column::FileSize,
                    Column::Error,
                    Column::UpdatedAt,
                ])
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

async fn update(db: &Db, link: &str, f: impl FnOnce(&mut ActiveModel)) -> Result<(), DbErr> {
    let mut am = ActiveModel {
        link_url: Set(link.to_string()),
        updated_at: Set(now_unix()),
        ..Default::default()
    };
    f(&mut am);
    ExternalDownloadEntity::update(am).exec(db).await?;
    Ok(())
}

/// 作品`work_path`の外部リンクに、順番待ち・ダウンロード中のものがあるか。
pub async fn has_active(db: &Db, work_path: &str) -> Result<bool, DbErr> {
    let active = ExternalDownloadEntity::find()
        .filter(Column::WorkPath.eq(work_path))
        .filter(Column::Status.is_in([DownloadStatus::Queued.as_str(), DownloadStatus::Running.as_str()]))
        .one(db)
        .await?;
    Ok(active.is_some())
}

/// フォルダ`folder`の中の作品に、順番待ち・実行中のダウンロードがあるか。
pub async fn has_active_in(db: &Db, folder: &Path) -> Result<bool, DbErr> {
    let active = ExternalDownloadEntity::find()
        .filter(Column::Status.is_in([DownloadStatus::Queued.as_str(), DownloadStatus::Running.as_str()]))
        .all(db)
        .await?;
    Ok(active.iter().any(|row| Path::new(&row.work_path).starts_with(folder)))
}

/// 前回の起動中に終わらなかった(順番待ち・実行中のまま止まった)ダウンロードを
/// 失敗として記録し直す。起動時に1回呼ぶ。
pub async fn mark_interrupted(db: &Db) -> Result<(), DbErr> {
    ExternalDownloadEntity::update_many()
        .col_expr(Column::Status, Expr::value(DownloadStatus::Failed.as_str()))
        .col_expr(Column::Error, Expr::value("サーバーの停止により中断されました"))
        .filter(Column::Status.is_in([DownloadStatus::Queued.as_str(), DownloadStatus::Running.as_str()]))
        .exec(db)
        .await?;
    Ok(())
}

/// [`enqueue`]の結果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EnqueueOutcome {
    /// ダウンロード待ちに追加した。
    Queued,
    /// 既に順番待ち・ダウンロード中。
    AlreadyActive,
    /// 既にダウンロード済み(ファイルがある)。
    AlreadyDone,
    /// 以前に試したことがある(`only_untried`の指定時のみ。失敗したものを自動では
    /// 繰り返さない)。
    AlreadyTried,
}

/// [`enqueue`]の失敗。
#[derive(Debug)]
pub enum EnqueueError {
    /// デブリッドサービスが設定されていない。
    NotConfigured,
    Db(DbErr),
}

impl std::fmt::Display for EnqueueError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::NotConfigured => write!(
                f,
                "デブリッドサービスが設定されていません(設定画面の「デブリッドサービス」で設定してください)"
            ),
            Self::Db(e) => write!(f, "ダウンロード状況の記録に失敗しました: {e}"),
        }
    }
}

/// 作品`work_path`のリンク`link`を、デブリッドサービス経由のダウンロード待ちに
/// 追加する(ダウンロードはバックグラウンドで行う)。`only_untried`なら、以前に
/// 試したことのあるリンク(失敗したものを含む)は追加しない(タスク実行からの
/// 自動のダウンロードで、失敗し続けるリンクを毎回試さないため)。
pub async fn enqueue(
    state: &AppState,
    work_path: &Path,
    link: &str,
    only_untried: bool,
) -> Result<EnqueueOutcome, EnqueueError> {
    let config = app_settings::get_debrid(&state.db)
        .await
        .map_err(EnqueueError::Db)?
        .config()
        .ok_or(EnqueueError::NotConfigured)?;
    match get(&state.db, link).await.map_err(EnqueueError::Db)? {
        Some(record) if record.status.is_active() => return Ok(EnqueueOutcome::AlreadyActive),
        Some(record) if record.status == DownloadStatus::Done => return Ok(EnqueueOutcome::AlreadyDone),
        Some(_) if only_untried => return Ok(EnqueueOutcome::AlreadyTried),
        _ => {}
    }
    save(&state.db, link, work_path, DownloadStatus::Queued)
        .await
        .map_err(EnqueueError::Db)?;

    let db = state.db.clone();
    let runtime = Arc::clone(&state.external_downloads);
    let manager = Arc::clone(&state.plugin_manager);
    let link = link.to_string();
    let dest_dir = files_dir_for(work_path);
    let library_root = state
        .library_roots
        .roots()
        .iter()
        .find(|root| work_path.starts_with(root))
        .cloned();
    tokio::spawn(async move {
        let _permit = Arc::clone(&runtime.permits)
            .acquire_owned()
            .await
            .expect("Semaphoreは閉じない");
        if let Err(e) = update(&db, &link, |am| {
            am.status = Set(DownloadStatus::Running.as_str().to_string())
        })
        .await
        {
            crate::logging::log(&format!("警告: 外部ダウンロードの状況の記録に失敗しました: {e}"));
        }
        crate::logging::log(&format!("外部ファイルのダウンロードを開始しました: {link}"));

        let result = {
            let runtime = Arc::clone(&runtime);
            let link = link.clone();
            tokio::task::spawn_blocking(move || {
                let staging = library_root.and_then(|root| runtime.staging_dir(&root));
                fetchtrove::debrid::download(
                    manager.fetcher(),
                    &config,
                    &link,
                    &dest_dir,
                    staging.as_deref().map(StagingDir::path),
                    &|| false,
                    &|bytes, total| runtime.add_progress(&link, bytes, total),
                )
            })
            .await
        };
        runtime.clear_progress(&link);

        let recorded = match result {
            Ok(Ok(file)) => {
                crate::logging::log(&format!(
                    "外部ファイルのダウンロードが完了しました: {link} -> {}",
                    file.path.display()
                ));
                update(&db, &link, |am| {
                    am.status = Set(DownloadStatus::Done.as_str().to_string());
                    am.file_path = Set(Some(file.path.display().to_string()));
                    am.file_name = Set(Some(file.file_name.clone()));
                    am.file_size = Set(Some(file.size as i64));
                    am.error = Set(None);
                })
                .await
            }
            failed => {
                let message = match failed {
                    Ok(Err(e)) => e.to_string(),
                    Err(e) => format!("ダウンロード処理が異常終了しました: {e}"),
                    Ok(Ok(_)) => unreachable!(),
                };
                crate::logging::log(&format!("外部ファイルのダウンロードに失敗しました: {link}: {message}"));
                update(&db, &link, |am| {
                    am.status = Set(DownloadStatus::Failed.as_str().to_string());
                    am.error = Set(Some(message));
                })
                .await
            }
        };
        if let Err(e) = recorded {
            crate::logging::log(&format!("警告: 外部ダウンロードの結果の記録に失敗しました: {e}"));
        }
    });
    Ok(EnqueueOutcome::Queued)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn records_round_trip_and_interrupted_downloads_become_failures() {
        let db = crate::db::test_db().await;
        let work = Path::new("/library/作品.cbz");
        save(&db, "https://mega.nz/file/a", work, DownloadStatus::Running)
            .await
            .unwrap();
        save(&db, "https://mega.nz/file/b", work, DownloadStatus::Failed)
            .await
            .unwrap();
        mark_interrupted(&db).await.unwrap();

        let records = get_many(&db, &["https://mega.nz/file/a".into(), "https://mega.nz/file/c".into()])
            .await
            .unwrap();
        assert_eq!(records.len(), 1);
        let a = &records["https://mega.nz/file/a"];
        assert_eq!(a.status, DownloadStatus::Failed);
        assert!(a.error.as_deref().unwrap().contains("中断"));
    }

    #[tokio::test]
    async fn a_done_download_whose_file_was_removed_reads_as_failed() {
        let db = crate::db::test_db().await;
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.zip");
        std::fs::write(&file, b"x").unwrap();
        let link = "https://mega.nz/file/a";
        save(&db, link, Path::new("/library/作品.cbz"), DownloadStatus::Queued)
            .await
            .unwrap();
        update(&db, link, |am| {
            am.status = Set(DownloadStatus::Done.as_str().to_string());
            am.file_path = Set(Some(file.display().to_string()));
        })
        .await
        .unwrap();
        assert_eq!(get(&db, link).await.unwrap().unwrap().status, DownloadStatus::Done);
        std::fs::remove_file(&file).unwrap();
        assert_eq!(get(&db, link).await.unwrap().unwrap().status, DownloadStatus::Failed);
    }
}
