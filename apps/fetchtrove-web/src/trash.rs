//! 作品とページのゴミ箱。台帳(`trash_items`テーブル)を持ち、ファイルの移動
//! ([`fetchtrove::trash`]・[`fetchtrove::page_edit`])と、パスに紐づく記録
//! ([`crate::path_records`])・再収集のブロック([`crate::blocked_urls`])・ダウンロード履歴の
//! 付け替えを、決まった順に行う。
//!
//! ファイルを動かす前に台帳へ書き、終わってから確定する。どこで止まっても、次の起動時に
//! [`settle_interrupted`]が、ファイルがどちらにあるかを見て続きを行うか元に戻す。起動中に
//! DBの更新などに失敗して残ったものは、同じ作品・項目の次の操作の前に片付ける
//! ([`settle_related`])。
//!
//! 作品に紐づく記録は、ファイルより先に付け替える。後にすると、その間に止まったとき、同じ
//! 名前で新しく保存された作品の記録と区別できなくなるため。
//!
//! 作品を別のフォルダへ移すとき([`relocate_work`])も、台帳と隠しフォルダを途中だけ使う。
//!
//! フォルダの改名([`rename_folder`])は、専用の台帳を使う([`folder_rename`])。
//!
//! 操作はプロセス全体で1つずつ行う([`run`])。同じ項目の復元と完全な削除などが重なると、
//! 台帳とファイルが食い違うため。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::PoisonError;
use std::time::{SystemTime, UNIX_EPOCH};

use fetchtrove::append::work_exists;
use fetchtrove::cbz::files_dir_of;
use fetchtrove::download::{history_urls_of, relocation_target, repoint_history, restore_history};
use fetchtrove::library;
use fetchtrove::page_edit::{EditError, EditedPages, edit_pages, insert_page, removed_page_name};
use fetchtrove::staging::StagingDir;
use fetchtrove::trash::{
    THUMBNAIL_FILE_NAME, TRASH_DIR_NAME, TrashError, free_restore_path, has_trashed_files, move_to_trash,
    restore_from_trash, settle, trashed_path, tree_size,
};
use fetchtrove::user_folder::{FolderError, folder_of, remove_empty_parents, require_folder};
use sea_orm::entity::prelude::*;
use sea_orm::{ActiveValue::Set, Condition, IntoActiveModel, QueryOrder, TransactionTrait};
use serde::Serialize;
use utoipa::ToSchema;

use crate::db::Db;
use crate::logging::log;
use crate::state::AppState;
use crate::{external_downloads, path_records, settings};

mod folder_rename;

pub use folder_rename::rename_folder;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "trash_items")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub kind: super::Kind,
        /// 作品の元のパス(ページなら、入っていた作品のパス)。
        pub original_path: String,
        /// 作品の題名(ページなら、入っていた作品の題名)。
        pub title: String,
        /// ゴミ箱の中のフォルダ。1回の編集で外したページは、同じフォルダに入る。
        pub trash_dir: String,
        /// `trash_dir`の中のファイル名(ページだけ)。
        pub stored_name: Option<String>,
        /// 元の位置(0始まり。ページだけ)。
        pub position: Option<i64>,
        /// 作品もゴミ箱にあるページの、作品の項目。
        pub parent_id: Option<String>,
        pub bytes: i64,
        pub deleted_by: Option<String>,
        pub deleted_at: i64,
        pub state: super::State,
        /// 復元先・移動先(途中だけ)。
        pub restore_path: Option<String>,
        /// 削除したときに集めた、作品の取得元と履歴のURL(JSONの配列)。ブロックを個別に
        /// 解除しても、復元時に履歴を付け替えられるように残す。
        pub urls: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as TrashEntity, Model};

#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum, Serialize, ToSchema)]
#[sea_orm(rs_type = "String", db_type = "Text")]
#[serde(rename_all = "camelCase")]
pub enum Kind {
    #[sea_orm(string_value = "work")]
    Work,
    #[sea_orm(string_value = "page")]
    Page,
}

/// 項目の状態。[`Self::Stored`]以外は処理の途中で、画面には出さない。
#[derive(Debug, Clone, Copy, PartialEq, Eq, EnumIter, DeriveActiveEnum)]
#[sea_orm(rs_type = "String", db_type = "Text")]
pub enum State {
    /// ゴミ箱への移動を始めた。
    #[sea_orm(string_value = "moving")]
    Moving,
    #[sea_orm(string_value = "stored")]
    Stored,
    /// `restore_path`への復元を始めた。
    #[sea_orm(string_value = "restoring")]
    Restoring,
    /// 完全な削除を始めた。中身が欠けているかもしれないので、もう復元させない。
    #[sea_orm(string_value = "purging")]
    Purging,
    /// `restore_path`へ移すため、`trash_dir`への移動を始めた([`relocate_work`])。
    #[sea_orm(string_value = "relocating_out")]
    RelocatingOut,
    /// `trash_dir`から`restore_path`への移動を始めた。
    #[sea_orm(string_value = "relocating_in")]
    RelocatingIn,
}

/// ゴミ箱の画面に出す項目。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct TrashItem {
    pub id: String,
    pub kind: Kind,
    pub title: String,
    pub original_path: String,
    /// ページの元の位置(0始まり)。
    pub position: Option<i64>,
    pub bytes: i64,
    pub deleted_at: i64,
    pub deleted_by: Option<String>,
    /// 先に作品を復元しないと戻せないページか。
    pub waits_for_work: bool,
}

impl From<Model> for TrashItem {
    fn from(m: Model) -> Self {
        Self {
            id: m.id,
            kind: m.kind,
            title: m.title,
            original_path: m.original_path,
            position: m.position,
            bytes: m.bytes,
            deleted_at: m.deleted_at,
            deleted_by: m.deleted_by,
            waits_for_work: m.parent_id.is_some(),
        }
    }
}

#[derive(Debug)]
pub enum TrashOpError {
    BadRequest(String),
    Forbidden(String),
    NotFound(String),
    Conflict(String),
    Internal(String),
}

impl std::fmt::Display for TrashOpError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(msg)
            | Self::Forbidden(msg)
            | Self::NotFound(msg)
            | Self::Conflict(msg)
            | Self::Internal(msg) => f.write_str(msg),
        }
    }
}

impl From<DbErr> for TrashOpError {
    fn from(e: DbErr) -> Self {
        Self::Internal(format!("ゴミ箱の記録を読み書きできませんでした: {e}"))
    }
}

impl From<tokio::task::JoinError> for TrashOpError {
    fn from(e: tokio::task::JoinError) -> Self {
        Self::Internal(format!("処理が異常終了しました: {e}"))
    }
}

impl From<TrashError> for TrashOpError {
    fn from(e: TrashError) -> Self {
        match e {
            TrashError::NotFound(msg) => Self::NotFound(msg),
            TrashError::Write(_) => Self::Internal(e.to_string()),
        }
    }
}

impl From<EditError> for TrashOpError {
    fn from(e: EditError) -> Self {
        match e {
            EditError::Invalid(msg) => Self::BadRequest(msg),
            EditError::NotFound(msg) => Self::NotFound(msg),
            EditError::Conflict(msg) => Self::Conflict(msg),
            EditError::Write(_) => Self::Internal(e.to_string()),
        }
    }
}

impl From<FolderError> for TrashOpError {
    fn from(e: FolderError) -> Self {
        match e {
            FolderError::Invalid(msg) => Self::BadRequest(msg),
            FolderError::Exists(_) => Self::Conflict(e.to_string()),
            FolderError::NotFound(msg) => Self::NotFound(msg),
            FolderError::Write(_) => Self::Internal(e.to_string()),
        }
    }
}

type OpResult<T> = Result<T, TrashOpError>;

/// 復元先に別の作品が現れたときに、名前を選び直す回数の上限。
const RESTORE_ATTEMPTS: usize = 5;

/// 作品`path`をゴミ箱へ移す。`user`は、画面に出す削除した人の名前。
pub async fn trash_work(state: &AppState, user: &str, path: &str) -> OpResult<()> {
    let (user, path) = (user.to_string(), path.to_string());
    run(state, async move |state| {
        let (work, root) = resolve_work(&state, &path)?;
        let original_path = work.display().to_string();
        settle_related(&state, &original_path, &[]).await?;
        let facts = {
            let (work, root) = (work.clone(), root.clone());
            let outputs = output_dirs(&state).await?;
            tokio::task::spawn_blocking(move || WorkFacts::read(&work, &root, &outputs)).await??
        };
        // ダウンロードは今も始まりうるので、移動のなるべく直前に確かめる。
        if external_downloads::has_active(&state.db, &original_path).await? {
            return Err(TrashOpError::Conflict(
                "外部リンクをダウンロード中です。終わってから削除してください".to_string(),
            ));
        }

        let id = crate::tasks::generate_id();
        let trash_dir = root.join(TRASH_DIR_NAME).join(&id);
        let row = Model {
            id: id.clone(),
            kind: Kind::Work,
            original_path,
            title: facts.title.clone(),
            trash_dir: trash_dir.display().to_string(),
            stored_name: None,
            position: None,
            parent_id: None,
            bytes: 0,
            deleted_by: Some(user),
            deleted_at: now_unix(),
            state: State::Moving,
            restore_path: None,
            urls: serde_json::to_string(&facts.urls).unwrap_or_else(|_| "[]".to_string()),
        };
        insert_rows(&state.db, std::slice::from_ref(&row)).await?;
        if let Err(e) = claim_records(&state.db, &row).await {
            delete_row(&state.db, &row.id).await?;
            return Err(e.into());
        }
        if let Err(e) = block_urls(&state, &row, facts.urls).await {
            cancel_move(&state, &row).await?;
            return Err(e);
        }

        let moved = tokio::task::spawn_blocking(move || move_to_trash(&work, &trash_dir)).await?;
        match moved {
            Ok(bytes) => finish_move(&state, &row, bytes).await,
            Err(e) => {
                // 元に戻し切れていないこともあるので、実際の場所を見て揃える。
                if let Err(settling) = settle_move(&state, &row).await {
                    log(&format!(
                        "警告: 失敗した作品の削除を片付けられませんでした({}): {settling}",
                        row.original_path
                    ));
                }
                Err(e.into())
            }
        }
    })
    .await
}

/// ライブラリ`dir`の作品`path`を、フォルダ`folder`(`None`ならどのフォルダでもない場所)へ移し、
/// 移した後のパスを返す。もうそこにあれば何もしない。`user`は、操作した人の名前。
///
/// ゴミ箱と同じ隠しフォルダを経由し、記録の付け替えと、途中で止まったときの片付けを共用する。
pub async fn relocate_work(
    state: &AppState,
    user: &str,
    dir: &Path,
    path: &str,
    folder: Option<&str>,
) -> OpResult<String> {
    let (user, dir, path) = (user.to_string(), dir.to_path_buf(), path.to_string());
    let folder = folder.map(str::to_string);
    run(state, async move |state| {
        let (work, root) = resolve_work(&state, &path)?;
        if work == dir || !work.starts_with(&dir) {
            return Err(TrashOpError::BadRequest(
                "このライブラリの作品ではありません".to_string(),
            ));
        }
        let original_path = work.display().to_string();
        settle_related(&state, &original_path, &[]).await?;
        let planned = {
            let outputs = output_dirs(&state).await?;
            let (manager, work, root, dir) = (state.plugin_manager.clone(), work.clone(), root.clone(), dir.clone());
            tokio::task::spawn_blocking(move || {
                if let Some(folder) = &folder {
                    require_folder(&dir, folder)?;
                }
                let facts = WorkFacts::read(&work, &root, &outputs)?;
                if folder_of(&dir, &work) == folder {
                    return Ok(None);
                }
                let target = relocation_target(&work, &dir, &manager, folder.as_deref());
                Ok::<_, TrashOpError>((target != work).then_some((facts, target)))
            })
            .await??
        };
        let Some((facts, target)) = planned else {
            return Ok(original_path);
        };
        if external_downloads::has_active(&state.db, &original_path).await? {
            return Err(TrashOpError::Conflict(
                "外部リンクをダウンロード中です。終わってから移動してください".to_string(),
            ));
        }

        let id = crate::tasks::generate_id();
        let trash_dir = root.join(TRASH_DIR_NAME).join(&id);
        let row = Model {
            id,
            kind: Kind::Work,
            original_path,
            title: facts.title,
            trash_dir: trash_dir.display().to_string(),
            stored_name: None,
            position: None,
            parent_id: None,
            bytes: 0,
            deleted_by: Some(user),
            deleted_at: now_unix(),
            state: State::RelocatingOut,
            restore_path: Some(target.display().to_string()),
            urls: serde_json::to_string(&facts.urls).unwrap_or_else(|_| "[]".to_string()),
        };
        insert_rows(&state.db, std::slice::from_ref(&row)).await?;
        if let Err(e) = claim_records(&state.db, &row).await {
            delete_row(&state.db, &row.id).await?;
            return Err(e.into());
        }
        let moved = {
            let work = work.clone();
            tokio::task::spawn_blocking(move || move_to_trash(&work, &trash_dir)).await?
        };
        if let Err(e) = moved {
            // 元に戻し切れていないこともあるので、実際の場所を見て揃える。
            if let Err(settling) = settle_relocation(&state, &row).await {
                log(&format!(
                    "警告: 失敗した作品の移動を片付けられませんでした({}): {settling}",
                    row.original_path
                ));
            }
            return Err(e.into());
        }
        let placed = place_relocated(&state, &row, target).await?;
        tokio::task::spawn_blocking(move || remove_empty_parents(&work, &dir)).await?;
        Ok(placed)
    })
    .await
}

/// `trash_dir`に入れた作品を`wanted`へ置く。埋まっていれば番号を付ける。置けなければ、元の
/// 場所へ戻してその理由を返す。
async fn place_relocated(state: &AppState, row: &Model, wanted: PathBuf) -> OpResult<String> {
    let trash_dir = PathBuf::from(&row.trash_dir);
    let place = async |target: &Path| -> OpResult<Option<TrashError>> {
        let restore_path = Some(target.display().to_string());
        set_state(&state.db, &row.id, State::RelocatingIn, restore_path).await?;
        let (trash_dir, target) = (trash_dir.clone(), target.to_path_buf());
        Ok(tokio::task::spawn_blocking(move || try_restore(&trash_dir, &target)).await??)
    };
    let wanted = wanted.display().to_string();
    let mut target = free_path(&wanted).await?;
    for attempt in 1.. {
        let Some(error) = place(&target).await? else {
            finish_relocation(state, row, &target).await?;
            return Ok(target.display().to_string());
        };
        let next = free_path(&wanted).await?;
        if matches!(error, TrashError::NotFound(_)) || next == target || attempt >= RESTORE_ATTEMPTS {
            let back = free_path(&row.original_path).await?;
            if place(&back).await?.is_none() {
                finish_relocation(state, row, &back).await?;
            }
            return Err(error.into());
        }
        target = next;
    }
    unreachable!()
}

/// 作品を`target`へ置き終えた後の処理。途中で止まれば、最初からやり直してよい。
async fn finish_relocation(state: &AppState, row: &Model, target: &Path) -> OpResult<()> {
    let original = PathBuf::from(&row.original_path);
    if original != target {
        let is_replaced = {
            let original = original.clone();
            tokio::task::spawn_blocking(move || work_exists(&original)).await?
        };
        // 移している間に付いた記録も拾う([`finish_move`]と同じ)。
        if !is_replaced {
            claim_records(&state.db, row).await?;
        }
        let unindexed = tokio::task::spawn_blocking(move || {
            library::unindex_work(&original)?;
            // 移した直後に同じ名前で保存された作品まで、消したままにしない。
            if work_exists(&original) {
                library::index_work(&original)?;
            }
            anyhow::Ok(())
        })
        .await?;
        // 索引は次の「更新」でも直るため、失敗しても移動は成功とする。
        if let Err(e) = unindexed {
            log(&format!(
                "警告: 移動した作品の元の場所を索引から消せませんでした({}): {e:#}",
                row.original_path
            ));
        }
    }
    finish_restore(state, row, target).await
}

/// 途中で止まった移動([`relocate_work`])を、移動先に置くか、無かったことにする。
async fn settle_relocation(state: &AppState, row: &Model) -> OpResult<()> {
    let target = PathBuf::from(row.restore_path.as_deref().unwrap_or(&row.original_path));
    let is_out = row.state == State::RelocatingOut;
    let outside = if is_out {
        PathBuf::from(&row.original_path)
    } else {
        target.clone()
    };
    let in_transit = {
        let trash_dir = PathBuf::from(&row.trash_dir);
        tokio::task::spawn_blocking(move || settle(&trash_dir, &outside)).await??
    };
    match (in_transit, is_out) {
        (true, _) => place_relocated(state, row, target).await.map(drop),
        (false, true) => cancel_move(state, row).await,
        (false, false) => finish_relocation(state, row, &target).await,
    }
}

/// 作品`path`のページを`order`の並びにし、外したページをゴミ箱へ入れる。引数は
/// [`edit_pages`]を参照。`user`は、画面に出す削除した人の名前。
pub async fn edit_work_pages(
    state: &AppState,
    user: &str,
    path: &str,
    version: String,
    expected: Vec<String>,
    order: Vec<String>,
) -> OpResult<EditedPages> {
    let (user, path) = (user.to_string(), path.to_string());
    run(state, async move |state| {
        let (work, root) = resolve_work(&state, &path)?;
        let original_path = work.display().to_string();
        settle_related(&state, &original_path, &[]).await?;
        let title = {
            let work = work.clone();
            tokio::task::spawn_blocking(move || title_and_source_url(&work))
                .await??
                .0
        };

        let trash_dir = root.join(TRASH_DIR_NAME).join(crate::tasks::generate_id());
        let kept: HashSet<&String> = order.iter().collect();
        let deleted_at = now_unix();
        let rows: Vec<Model> = expected
            .iter()
            .enumerate()
            .filter(|(_, name)| !kept.contains(name))
            .map(|(position, name)| Model {
                id: crate::tasks::generate_id(),
                kind: Kind::Page,
                original_path: original_path.clone(),
                title: title.clone(),
                trash_dir: trash_dir.display().to_string(),
                stored_name: Some(removed_page_name(position, name)),
                position: Some(position as i64),
                parent_id: None,
                bytes: 0,
                deleted_by: Some(user.clone()),
                deleted_at,
                state: State::Moving,
                restore_path: None,
                urls: "[]".to_string(),
            })
            .collect();
        insert_rows(&state.db, &rows).await?;

        let result = {
            let (expected, order) = (expected.clone(), order.clone());
            tokio::task::spawn_blocking(move || {
                let staging = StagingDir::create_in(&root).map_err(|e| EditError::Write(e.to_string()))?;
                edit_pages(&work, &version, &expected, &order, &trash_dir, staging.path())
            })
            .await
        };
        // 失敗しても、作品に戻せなかったページがゴミ箱に残っていることがある。編集自体の
        // 結果は変わらないので、台帳を確定できなければ次の起動時に任せる。
        if let Err(e) = settle_pages(&state.db, rows).await {
            log(&format!(
                "警告: 削除したページの記録を確定できませんでした({original_path}): {e}"
            ));
        }
        let edited = result??;
        remap_read_pages(&state.db, &original_path, &expected, &order).await;
        Ok(edited)
    })
    .await
}

/// ゴミ箱の項目`id`を元の場所へ戻し、作品のパスを返す。元のパスが使われていれば、番号を
/// 付けた名前にする。ページは、元の番号に最も近い位置に入れる。
pub async fn restore(state: &AppState, id: &str) -> OpResult<String> {
    let id = id.to_string();
    run(state, async move |state| {
        settle_item(&state, &id).await?;
        let row = stored_row(&state.db, &id).await?;
        // 許可ルートの設定が変わり、今は触れないパスになっていることがある。
        state
            .library_roots
            .resolve(&row.original_path)
            .map_err(TrashOpError::Forbidden)?;
        match row.kind {
            Kind::Work => {
                let target = free_path(&row.original_path).await?;
                restore_work(&state, row, target).await
            }
            Kind::Page => restore_page(&state, row).await,
        }
    })
    .await
}

/// ゴミ箱の項目`id`を完全に削除する。作品なら、その作品から外したページも一緒に消す。
/// 再収集のブロックは続ける。
pub async fn purge(state: &AppState, id: &str) -> OpResult<()> {
    let id = id.to_string();
    run(state, async move |state| {
        let before = find_row(&state.db, &id).await?;
        settle_item(&state, &id).await?;
        // 前に途中で止まった完全な削除の続きが、今終わった。
        if before.state == State::Purging {
            return Ok(());
        }
        let row = stored_row(&state.db, &id).await?;
        ensure_trash_root(&row).await?;
        match row.kind {
            Kind::Work => {
                set_state(&state.db, &row.id, State::Purging, None).await?;
                finish_purge(&state.db, &row).await.map_err(|e| {
                    TrashOpError::Internal(format!("{e}(次にサーバーを起動したときに、続きから削除します)"))
                })
            }
            Kind::Page => purge_page(&state.db, &row).await,
        }
    })
    .await
}

/// ゴミ箱の項目(削除日時の新しい順)。1回の編集で外したページは元の並び順にし、この順に
/// 復元すれば元の並びに戻るようにする。
pub async fn list(db: &Db) -> Result<Vec<TrashItem>, DbErr> {
    let rows = TrashEntity::find()
        .filter(Column::State.eq(State::Stored))
        .order_by_desc(Column::DeletedAt)
        .order_by_desc(Column::TrashDir)
        .order_by_asc(Column::Position)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// ゴミ箱の項目`id`のサムネイル。作品は一覧用に作ってあったもの、ページは画像を縮小したもの。
/// 動画のページと、作っていなかった作品・読めない画像には無い。
pub async fn thumbnail(db: &Db, id: &str) -> OpResult<Vec<u8>> {
    let row = find_row(db, id).await?;
    let bytes = tokio::task::spawn_blocking(move || match row.kind {
        Kind::Work => std::fs::read(Path::new(&row.trash_dir).join(THUMBNAIL_FILE_NAME)).ok(),
        Kind::Page => {
            // 動画は大きいので、画像かどうかを名前で見てから読む。
            let name = row.stored_name.as_deref()?;
            let bytes = library::is_page_image_entry(name).then(|| std::fs::read(page_file(&row)))?;
            library::resize_thumbnail(&bytes.ok()?)
        }
    })
    .await?;
    bytes.ok_or_else(|| TrashOpError::NotFound("サムネイルがありません".to_string()))
}

/// 前回の起動中に途中で止まった操作を、完了か差し戻しに揃える。受付とタスクの開始前に
/// 1回呼ぶ。片付けられない項目は、ファイルにも台帳にも触れずに残して続ける。
pub async fn settle_interrupted(state: &AppState) -> anyhow::Result<()> {
    run(state, async |state| {
        let rows = TrashEntity::find()
            .filter(Column::State.ne(State::Stored))
            .all(&state.db)
            .await?;
        for row in rows {
            if let Err(e) = settle_row(&state, &row).await {
                log_unsettled(&row, &e);
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| anyhow::anyhow!("{e}"))
}

/// 途中で止まった項目を、完了か差し戻しに揃える。
async fn settle_row(state: &AppState, row: &Model) -> OpResult<()> {
    match (row.kind, row.state) {
        (_, State::Stored) => Ok(()),
        (Kind::Page, _) => settle_pages(&state.db, vec![row.clone()]).await,
        (Kind::Work, State::Moving) => settle_move(state, row).await,
        (Kind::Work, State::Restoring) => settle_restore(state, row).await,
        (Kind::Work, State::Purging) => finish_purge(&state.db, row).await,
        (Kind::Work, State::RelocatingOut | State::RelocatingIn) => settle_relocation(state, row).await,
    }
}

fn log_unsettled(row: &Model, e: &TrashOpError) {
    log(&format!(
        "警告: 途中で止まったゴミ箱の操作を片付けられませんでした({}、{}): {e}",
        row.original_path, row.trash_dir
    ));
}

/// パス`path`の作品の移動・復元と、項目`ids`のうち、途中で止まったものを片付ける。残したまま
/// 次の操作を行うと、記録やページが取り残されたり、別の作品と混ざったりするため、
/// 片付けられなければその操作も行わない。
async fn settle_related(state: &AppState, path: &str, ids: &[&str]) -> OpResult<()> {
    let same_path = Condition::any()
        .add(Column::OriginalPath.eq(path))
        .add(Column::RestorePath.eq(path));
    let moving_work = Condition::all()
        .add(Column::Kind.eq(Kind::Work))
        .add(Column::State.is_in([
            State::Moving,
            State::Restoring,
            State::RelocatingOut,
            State::RelocatingIn,
        ]))
        .add(same_path);
    let rows = TrashEntity::find()
        .filter(Column::State.ne(State::Stored))
        .filter(
            Condition::any()
                .add(Column::Id.is_in(ids.iter().copied()))
                .add(moving_work),
        )
        .all(&state.db)
        .await?;
    for row in rows {
        match settle_row(state, &row).await {
            // 実体がどこにも無いものは片付けようが無く、他の作品とも混ざらない。
            Err(e @ TrashOpError::NotFound(_)) => log_unsettled(&row, &e),
            settled => settled?,
        }
    }
    Ok(())
}

/// 項目`id`と、それに関わる作品の、途中で止まった操作を片付ける。
async fn settle_item(state: &AppState, id: &str) -> OpResult<()> {
    let row = find_row(&state.db, id).await?;
    let ids: Vec<&str> = [Some(id), row.parent_id.as_deref()].into_iter().flatten().collect();
    settle_related(state, &row.original_path, &ids).await
}

/// `operation`を、他のゴミ箱の操作と重ならないように行う。別のタスクで進めるので、
/// 呼び出し側のHTTP接続が切れても途中で止まらない。
async fn run<T, F>(state: &AppState, operation: impl FnOnce(AppState) -> F) -> OpResult<T>
where
    T: Send + 'static,
    F: Future<Output = OpResult<T>> + Send + 'static,
{
    static OPERATIONS: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let state = state.clone();
    let operation = operation(state.clone());
    tokio::spawn(async move {
        let _guard = OPERATIONS.lock().await;
        folder_rename::settle_all(&state).await?;
        operation.await
    })
    .await?
}

/// 作品のパスと、それを含む許可ルート。許可ルート自体とその親は、作品として扱わない。
pub(crate) fn resolve_work(state: &AppState, path: &str) -> OpResult<(PathBuf, PathBuf)> {
    let roots = &state.library_roots;
    let work = roots.resolve(path).map_err(TrashOpError::Forbidden)?;
    if roots.roots().iter().any(|root| root.starts_with(&work)) {
        return Err(TrashOpError::BadRequest(
            "ライブラリのフォルダ自体は指定できません".to_string(),
        ));
    }
    let root = roots
        .root_of(&work)
        .ok_or_else(|| TrashOpError::Forbidden("許可されていないパスです".to_string()))?;
    let root = root.to_path_buf();
    Ok((work, root))
}

/// 削除する前に作品から読み取るもの。
struct WorkFacts {
    title: String,
    urls: Vec<String>,
}

impl WorkFacts {
    fn read(work: &Path, root: &Path, outputs: &[PathBuf]) -> OpResult<Self> {
        let (title, source_url) = title_and_source_url(work)?;
        // 集め損ねると再収集されてしまうため、読めなければ削除しない。
        let mut urls = history_urls_of(work, root, outputs).map_err(|e| TrashOpError::Internal(format!("{e:#}")))?;
        if let Some(url) = source_url.filter(|url| !url.is_empty() && !urls.contains(url)) {
            urls.push(url);
        }
        Ok(Self { title, urls })
    }
}

/// 作品の題名と取得元URL。壊れて開けない作品も削除できるよう、読めなければファイル名を
/// 題名にする。
fn title_and_source_url(work: &Path) -> OpResult<(String, Option<String>)> {
    if !work_exists(work) {
        return Err(TrashOpError::NotFound(
            "作品が見つかりません。移動または削除された可能性があります".to_string(),
        ));
    }
    Ok(match library::comic_info(work) {
        Ok(info) => (info.title, info.source_url),
        Err(_) => {
            let name = if work.is_dir() {
                work.file_name()
            } else {
                work.file_stem()
            };
            (name.unwrap_or_default().to_string_lossy().into_owned(), None)
        }
    })
}

/// 全ユーザーのタスクの出力先と、起動してから使った出力先。作品をフォルダへ移すと、出力先の
/// 外に出ることがあり、作品の場所からは出力先の履歴を見つけられない。
async fn output_dirs(state: &AppState) -> OpResult<Vec<PathBuf>> {
    let mut dirs = state.downloader_registry.output_dirs();
    for dir in crate::tasks::output_dirs(&state.db).await? {
        dirs.extend(state.library_roots.resolve(&dir));
    }
    dirs.sort();
    dirs.dedup();
    Ok(dirs)
}

/// 項目`id`の記録を、ゴミ箱にある間だけ付け替えておくキー。
fn record_key(id: &str) -> String {
    format!("trash:{id}")
}

async fn insert_rows(db: &Db, rows: &[Model]) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    for row in rows {
        TrashEntity::insert(row.clone().into_active_model().reset_all())
            .exec(&txn)
            .await?;
    }
    txn.commit().await
}

async fn find_row(db: &Db, id: &str) -> OpResult<Model> {
    let row = TrashEntity::find_by_id(id.to_string()).one(db).await?;
    row.ok_or_else(|| {
        TrashOpError::NotFound("ゴミ箱にありません。復元または完全に削除された可能性があります".to_string())
    })
}

/// 操作を始められる(ゴミ箱に入り終えている)項目。
async fn stored_row(db: &Db, id: &str) -> OpResult<Model> {
    let row = find_row(db, id).await?;
    if row.state != State::Stored {
        return Err(TrashOpError::Conflict(
            "前の操作が途中で止まったままです。ライブラリの保存先に接続できるか確認してください".to_string(),
        ));
    }
    Ok(row)
}

async fn set_state(db: &Db, id: &str, state: State, restore_path: Option<String>) -> Result<(), DbErr> {
    let row = ActiveModel {
        id: Set(id.to_string()),
        state: Set(state),
        restore_path: Set(restore_path),
        ..Default::default()
    };
    TrashEntity::update(row).exec(db).await?;
    Ok(())
}

async fn delete_row(db: &Db, id: &str) -> Result<(), DbErr> {
    TrashEntity::delete_by_id(id.to_string()).exec(db).await?;
    Ok(())
}

/// 削除したときに集めた、作品の取得元と履歴のURL。
fn urls_of(row: &Model) -> Vec<String> {
    serde_json::from_str(&row.urls).unwrap_or_default()
}

/// 正規化でプラグイン(wasm)を呼ぶため、ブロッキング用のスレッドで進める。
async fn block_urls(state: &AppState, row: &Model, urls: Vec<String>) -> OpResult<()> {
    let (state, id, title) = (state.clone(), row.id.clone(), row.title.clone());
    let runtime = tokio::runtime::Handle::current();
    let added = tokio::task::spawn_blocking(move || {
        let blocked = &state.blocked_urls;
        runtime.block_on(blocked.add(&state.db, &state.plugin_manager, &id, &title, &urls))
    });
    Ok(added.await??)
}

/// 途中で終わった作品の移動を、作品のある側に揃える。
async fn settle_move(state: &AppState, row: &Model) -> OpResult<()> {
    let (trash_dir, original) = (PathBuf::from(&row.trash_dir), PathBuf::from(&row.original_path));
    let bytes = tokio::task::spawn_blocking(move || {
        let trashed = settle(&trash_dir, &original)?;
        Ok::<_, TrashError>(trashed.then(|| tree_size(&trash_dir)))
    })
    .await??;
    match bytes {
        Some(bytes) => finish_move(state, row, bytes).await,
        None => cancel_move(state, row).await,
    }
}

/// 作品`row`の記録を項目のキーへ付け替え、その作品から外したページを項目に紐づける。
async fn claim_records(db: &Db, row: &Model) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    path_records::move_records(&txn, &row.original_path, &record_key(&row.id)).await?;
    TrashEntity::update_many()
        .col_expr(Column::ParentId, Expr::value(row.id.as_str()))
        .filter(Column::Kind.eq(Kind::Page))
        .filter(Column::OriginalPath.eq(row.original_path.as_str()))
        .filter(Column::ParentId.is_null())
        .exec(&txn)
        .await?;
    txn.commit().await
}

/// 作品をゴミ箱へ移し終えた後の処理。途中で止まれば、最初からやり直してよい。
async fn finish_move(state: &AppState, row: &Model, bytes: u64) -> OpResult<()> {
    let original = PathBuf::from(&row.original_path);
    let is_replaced = {
        let original = original.clone();
        tokio::task::spawn_blocking(move || work_exists(&original)).await?
    };
    // 移している間に付いた記録も拾う。同じ名前の新しい作品があれば、その作品のものとみなす。
    if !is_replaced {
        claim_records(&state.db, row).await?;
    }
    let trashed = trashed_path(Path::new(&row.trash_dir), &original);
    let urls = urls_of(row);
    let root = state.library_roots.root_of(&original).map(Path::to_path_buf);
    let outputs = output_dirs(state).await?;
    let registry = state.downloader_registry.clone();
    let unindexed = tokio::task::spawn_blocking(move || {
        let unindexed = library::unindex_work(&original);
        // ブロックを解除したらまた取得できるよう、履歴がゴミ箱を指すようにする。失敗しても
        // 作品は移し終えているので、削除は成功とする。
        if let Some(root) = root
            && let Err(e) = repoint_history(&original, &trashed, &root, &outputs, &urls)
        {
            log(&format!(
                "警告: 削除した作品のダウンロード履歴を直せませんでした({}): {e:#}",
                original.display()
            ));
        }
        for downloader in registry.loaded() {
            let mut downloader = downloader.lock().unwrap_or_else(PoisonError::into_inner);
            downloader.trash_known(&original, &trashed, &urls);
        }
        unindexed?;
        // 移した直後に同じ名前で保存された作品まで、消したままにしない。
        if work_exists(&original) {
            library::index_work(&original)?;
        }
        anyhow::Ok(())
    })
    .await?;
    // 索引は次の「更新」でも直るため、失敗しても削除は成功とする。
    if let Err(e) = unindexed {
        log(&format!(
            "警告: 削除した作品を索引から消せませんでした({}): {e:#}",
            row.original_path
        ));
    }
    let stored = ActiveModel {
        id: Set(row.id.clone()),
        bytes: Set(bytes as i64),
        state: Set(State::Stored),
        ..Default::default()
    };
    TrashEntity::update(stored).exec(&state.db).await?;
    Ok(())
}

/// 作品が元の場所にあるときに、削除を無かったことにする。
async fn cancel_move(state: &AppState, row: &Model) -> OpResult<()> {
    path_records::move_records(&state.db, &record_key(&row.id), &row.original_path).await?;
    TrashEntity::update_many()
        .col_expr(Column::ParentId, Expr::value(Option::<String>::None))
        .filter(Column::ParentId.eq(row.id.as_str()))
        .exec(&state.db)
        .await?;
    state.blocked_urls.remove_of(&state.db, &row.id).await?;
    Ok(delete_row(&state.db, &row.id).await?)
}

/// 作品を`target`([`free_path`]で決めたパス)へ戻す。決めてから移すまでの間に別の作品が
/// 保存されていれば、選び直す。
async fn restore_work(state: &AppState, row: Model, mut target: PathBuf) -> OpResult<String> {
    let trash_dir = PathBuf::from(&row.trash_dir);
    for attempt in 1.. {
        let target_path = target.display().to_string();
        set_state(&state.db, &row.id, State::Restoring, Some(target_path.clone())).await?;
        let restored = {
            let (trash_dir, target) = (trash_dir.clone(), target.clone());
            tokio::task::spawn_blocking(move || try_restore(&trash_dir, &target)).await??
        };
        let Some(error) = restored else {
            finish_restore(state, &row, &target).await?;
            return Ok(target_path);
        };
        let next = free_path(&row.original_path).await?;
        if matches!(error, TrashError::NotFound(_)) || next == target || attempt >= RESTORE_ATTEMPTS {
            set_state(&state.db, &row.id, State::Stored, None).await?;
            return Err(error.into());
        }
        target = next;
    }
    unreachable!()
}

/// 作品を`target`へ戻す。戻せなければ、作品も付随するファイルもゴミ箱に揃えてから、その
/// 理由を返す。揃えられなければ`Err`(項目は復元の途中のまま残し、次の操作か起動時に
/// 片付ける)。
fn try_restore(trash_dir: &Path, target: &Path) -> Result<Option<TrashError>, TrashError> {
    let had_files = has_trashed_files(trash_dir);
    match restore_from_trash(trash_dir, target) {
        Ok(()) => Ok(None),
        Err(e) if settle_failed_restore(trash_dir, target, had_files)? => Ok(Some(e)),
        Err(_) => Ok(None),
    }
}

/// 失敗した復元で外に出たままの、付随するファイルを戻す。作品がゴミ箱側にあれば`true`。
///
/// ゴミ箱から出ていなければ何もしない。そのとき`target`の隣にある付随するファイルは、
/// 今まさに保存されている別の作品のものかもしれないため。
fn settle_failed_restore(trash_dir: &Path, target: &Path, had_files: bool) -> Result<bool, TrashError> {
    if had_files && !has_trashed_files(trash_dir) {
        settle(trash_dir, target)
    } else {
        Ok(true)
    }
}

async fn free_path(original: &str) -> OpResult<PathBuf> {
    let original = PathBuf::from(original);
    Ok(tokio::task::spawn_blocking(move || free_restore_path(&original)).await?)
}

/// 途中で終わった復元を、作品のある側に揃える。
async fn settle_restore(state: &AppState, row: &Model) -> OpResult<()> {
    let target = PathBuf::from(row.restore_path.as_deref().unwrap_or(&row.original_path));
    let trashed = {
        let (trash_dir, target) = (PathBuf::from(&row.trash_dir), target.clone());
        tokio::task::spawn_blocking(move || settle(&trash_dir, &target)).await??
    };
    if trashed {
        Ok(set_state(&state.db, &row.id, State::Stored, None).await?)
    } else {
        finish_restore(state, row, &target).await
    }
}

/// 作品を`target`へ戻し終えた後の処理。途中で止まれば、最初からやり直してよい。
async fn finish_restore(state: &AppState, row: &Model, target: &Path) -> OpResult<()> {
    let original = PathBuf::from(&row.original_path);
    let target_path = target.display().to_string();

    let txn = state.db.begin().await?;
    path_records::move_records(&txn, &record_key(&row.id), &target_path).await?;
    if original != target {
        let is_folder = target.is_dir();
        let (from, to) = (files_dir_of(&original, is_folder), files_dir_of(target, is_folder));
        path_records::move_downloaded_files(&txn, &target_path, &from, &to).await?;
    }
    TrashEntity::update_many()
        .col_expr(Column::OriginalPath, Expr::value(target_path))
        .col_expr(Column::ParentId, Expr::value(Option::<String>::None))
        .filter(Column::ParentId.eq(row.id.as_str()))
        .exec(&txn)
        .await?;
    txn.commit().await?;

    let urls = urls_of(row);
    let root = state.library_roots.root_of(&original).map(Path::to_path_buf);
    let outputs = output_dirs(state).await?;
    let (registry, target) = (state.downloader_registry.clone(), target.to_path_buf());
    tokio::task::spawn_blocking(move || {
        // どちらも作品自体は戻っているので、失敗しても復元は成功とする。
        // 履歴は、削除したときに直せていなければ元の場所を指したままになっている。
        let repointed = root.map_or(Ok(()), |root| {
            restore_history(&original, &target, &root, &outputs, &urls)?;
            if original == target {
                return Ok(());
            }
            repoint_history(&original, &target, &root, &outputs, &urls)
        });
        if let Err(e) = repointed {
            log(&format!(
                "警告: 復元した作品のダウンロード履歴を直せませんでした({}): {e:#}",
                target.display()
            ));
        }
        for downloader in registry.loaded() {
            let mut downloader = downloader.lock().unwrap_or_else(PoisonError::into_inner);
            downloader.repoint_known(&original, &target, &urls);
        }
        if let Err(e) = library::index_work(&target) {
            log(&format!(
                "警告: 復元した作品を索引に足せませんでした({}): {e:#}",
                target.display()
            ));
        }
    })
    .await?;

    // 履歴を直す前に解除すると、実行中のタスクが未取得とみなして取り直してしまう。
    state.blocked_urls.remove_of(&state.db, &row.id).await?;
    Ok(delete_row(&state.db, &row.id).await?)
}

async fn restore_page(state: &AppState, row: Model) -> OpResult<String> {
    if row.parent_id.is_some() {
        return Err(TrashOpError::Conflict("先に作品を復元してください".to_string()));
    }
    let (work, root) = resolve_work(state, &row.original_path)?;
    let file = page_file(&row);
    let wanted = row.position.and_then(|p| usize::try_from(p).ok()).unwrap_or(0);
    let edited = tokio::task::spawn_blocking(move || {
        let staging = StagingDir::create_in(&root).map_err(|e| EditError::Write(e.to_string()))?;
        insert_page(&work, &file, wanted, staging.path())
    })
    .await??;

    // 戻し終えているので、片付けに失敗しても成功とする(ゴミ箱にも残るだけで、失われない)。
    if let Err(e) = purge_page(&state.db, &row).await {
        log(&format!(
            "警告: 復元したページをゴミ箱から消せませんでした({}): {e}",
            row.trash_dir
        ));
    }
    let mut after = edited.previous.clone();
    // ページ名は空にならないので、挿入したページの目印に使える。
    after.insert(wanted.min(after.len()), String::new());
    remap_read_pages(&state.db, &row.original_path, &edited.previous, &after).await;
    Ok(row.original_path)
}

/// 全ユーザーの読書位置を直す。編集は終わっているので、失敗しても警告に留める。
async fn remap_read_pages(db: &Db, path: &str, before: &[String], after: &[String]) {
    if let Err(e) = settings::remap_read_pages(db, path, before, after).await {
        log(&format!("警告: 読書位置を直せませんでした({path}): {e}"));
    }
}

/// 作品から外したページの行を、ファイルがゴミ箱にあれば確定し、無ければ消す。同じページが
/// 作品にも残っていることがあるが、失うより良いので見ない。
async fn settle_pages(db: &Db, rows: Vec<Model>) -> OpResult<()> {
    let Some(trash_dir) = rows.first().map(|row| PathBuf::from(&row.trash_dir)) else {
        return Ok(());
    };
    for row in rows {
        let (file, original) = (page_file(&row), PathBuf::from(&row.original_path));
        let (bytes, work_is_there) = tokio::task::spawn_blocking(move || {
            let bytes = match std::fs::metadata(&file) {
                Ok(metadata) => Some(metadata.len()),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => None,
                // 読めないだけで、ファイルはあるかもしれない。
                Err(e) => return Err(TrashOpError::Internal(format!("{}: {e}", file.display()))),
            };
            Ok((bytes, work_exists(&original)))
        })
        .await??;
        match bytes {
            Some(bytes) => {
                let stored = ActiveModel {
                    id: Set(row.id),
                    bytes: Set(bytes as i64),
                    state: Set(State::Stored),
                    ..Default::default()
                };
                TrashEntity::update(stored).exec(db).await?;
            }
            None if work_is_there => delete_row(db, &row.id).await?,
            // ライブラリのドライブが繋がっていないだけかもしれない。
            None => {
                return Err(TrashOpError::NotFound("ページも作品も見つかりません".to_string()));
            }
        }
    }
    // 空のときだけ消える。
    let _ = tokio::fs::remove_dir(trash_dir).await;
    Ok(())
}

fn page_file(row: &Model) -> PathBuf {
    Path::new(&row.trash_dir).join(row.stored_name.as_deref().unwrap_or_default())
}

/// 作品を、その作品から外したページごと消す。途中で止まれば、最初からやり直してよい。
async fn finish_purge(db: &Db, row: &Model) -> OpResult<()> {
    ensure_trash_root(row).await?;
    let pages = TrashEntity::find()
        .filter(Column::ParentId.eq(row.id.as_str()))
        .all(db)
        .await?;
    for page in &pages {
        purge_page(db, page).await?;
    }
    ignore_missing(tokio::fs::remove_dir_all(&row.trash_dir).await)?;
    path_records::delete_records(db, &record_key(&row.id)).await?;
    Ok(delete_row(db, &row.id).await?)
}

/// ゴミ箱のフォルダが見えることを確かめる。ライブラリのドライブが外れている間に、項目の
/// ファイルが無いのを削除済みとみなすと、台帳だけが消えてファイルが取り残されるため。
async fn ensure_trash_root(row: &Model) -> OpResult<()> {
    let root = Path::new(&row.trash_dir).parent().unwrap_or(Path::new(""));
    match tokio::fs::metadata(root).await {
        Ok(metadata) if metadata.is_dir() => Ok(()),
        _ => Err(TrashOpError::Internal(format!(
            "ゴミ箱のフォルダがありません。ライブラリの保存先に接続できるか確認してください: {}",
            root.display()
        ))),
    }
}

async fn purge_page(db: &Db, row: &Model) -> OpResult<()> {
    ignore_missing(tokio::fs::remove_file(page_file(row)).await)?;
    delete_row(db, &row.id).await?;
    // 同じ編集で外した他のページが残っていれば、フォルダは消えない。
    let _ = tokio::fs::remove_dir(&row.trash_dir).await;
    Ok(())
}

fn ignore_missing(removed: std::io::Result<()>) -> OpResult<()> {
    match removed {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => {
            Err(TrashOpError::Internal(format!("ゴミ箱から削除できませんでした: {e}")))
        }
        _ => Ok(()),
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::downloader_registry::SharedDownloader;
    use crate::external_downloads::entity as external;
    use crate::library_roots::LibraryRoots;
    use crate::settings::ViewerSettings;
    use crate::{ratings, settings};
    use fetchtrove::download::BatchDownloader;
    use fetchtrove::import::{ImportError, ImportFile, ImportMetadata, import_work};
    use fetchtrove::library::{IndexQuery, query_dir_indexed, scan_dir_indexed};
    use fetchtrove::model::{PageImage, ScrapedWork, WorkKind, WorkMetadata};
    use fetchtrove::user_folder::create_folder;
    use futures_util::FutureExt;
    use sea_orm::ConnectionTrait;
    use std::sync::Arc;

    const URL: &str = "https://example.com/1";
    const ALIAS: &str = "https://example.com/alias";

    struct Fixture {
        state: AppState,
        dir: tempfile::TempDir,
        user: String,
    }

    /// `BatchDownloader`はTokioランタイムを持つので、非同期の文脈では破棄できない。
    impl Drop for Fixture {
        fn drop(&mut self) {
            let registry = std::mem::take(&mut self.state.downloader_registry);
            let _ = std::thread::spawn(move || drop(registry)).join();
        }
    }

    impl Fixture {
        async fn new() -> Self {
            let dir = tempfile::tempdir().unwrap();
            let mut state = crate::router::tests::test_state().await;
            state.library_roots = Arc::new(LibraryRoots::new(&[dir.path()]));
            let user = crate::users::create(&state.db, "alice", "pw", false).await.unwrap().id;
            Self { state, dir, user }
        }

        /// `name`は`/`区切り。Windowsでも、実際のパスと同じ区切り文字にそろえる。
        fn path(&self, name: &str) -> String {
            let mut path = self.dir.path().to_path_buf();
            path.extend(name.split('/'));
            path.display().to_string()
        }

        /// `pages`を中身とする作品。
        fn work(&self, name: &str, url: &str, pages: &[&str]) -> String {
            let kind = if name.ends_with(".cbz") {
                WorkKind::Manga
            } else {
                WorkKind::Illustration
            };
            let work = ScrapedWork {
                metadata: WorkMetadata::new("作品", url).kind(kind),
                pages: pages
                    .iter()
                    .enumerate()
                    .map(|(i, page)| PageImage::in_memory(i as u32, "p.png", page.as_bytes().to_vec()))
                    .collect(),
            };
            fetchtrove::cbz::write_work(&self.dir.path().join(name), work).unwrap();
            self.path(name)
        }

        async fn trash(&self, path: &str) {
            trash_work(&self.state, "alice", path).await.unwrap();
        }

        async fn edit(&self, path: &str, order: &[&str]) -> Result<EditedPages, TrashOpError> {
            let order = order.iter().copied().map(String::from).collect();
            edit_work_pages(&self.state, "alice", path, version(path), page_names(path), order).await
        }

        async fn items(&self) -> Vec<TrashItem> {
            list(&self.state.db).await.unwrap()
        }

        /// すべての行(確定していないものも)。
        async fn rows(&self) -> Vec<Model> {
            TrashEntity::find().all(&self.state.db).await.unwrap()
        }

        async fn rate(&self, path: &str, rating: u8) {
            ratings::set(&self.state.db, &self.user, path, rating).await.unwrap();
        }

        async fn rating(&self, path: &str) -> Option<u8> {
            ratings::all(&self.state.db, &self.user)
                .await
                .unwrap()
                .get(path)
                .copied()
        }

        async fn read_to(&self, path: &str, page: i64) {
            let settings = ViewerSettings {
                last_read_page: Some(page),
                ..Default::default()
            };
            settings::set(&self.state.db, &self.user, path, settings).await.unwrap();
        }

        async fn read_page(&self, path: &str) -> Option<i64> {
            let settings = settings::get(&self.state.db, &self.user, path).await.unwrap();
            settings?.last_read_page
        }

        /// ダウンロード履歴に、`path`を指す行を足す。
        async fn write_history(&self, url: &str, path: &str) {
            self.write_history_in(self.dir.path(), url, path).await;
        }

        /// 出力先`output`のダウンロード履歴に、`path`を指す行を足す。
        async fn write_history_in(&self, output: &Path, url: &str, path: &str) {
            let file = output.join(".comic-scraper-downloaded.sqlite3");
            let db = sea_orm::Database::connect(format!("sqlite://{}?mode=rwc", file.display()))
                .await
                .unwrap();
            db.execute_unprepared("CREATE TABLE IF NOT EXISTS downloads (url TEXT PRIMARY KEY, path TEXT NOT NULL)")
                .await
                .unwrap();
            db.execute_unprepared(&format!("INSERT INTO downloads VALUES ('{url}', '{path}')"))
                .await
                .unwrap();
            db.close().await.unwrap();
        }

        /// ダウンロード履歴の`url`の行を、`path`を指すように変える。
        async fn replace_history(&self, url: &str, path: &str) {
            let file = self.dir.path().join(".comic-scraper-downloaded.sqlite3");
            let db = sea_orm::Database::connect(format!("sqlite://{}", file.display()))
                .await
                .unwrap();
            db.execute_unprepared(&format!("UPDATE downloads SET path = '{path}' WHERE url = '{url}'"))
                .await
                .unwrap();
            db.close().await.unwrap();
        }

        async fn external_download(&self, work: &str, status: &str, file: Option<String>) {
            let row = external::ActiveModel {
                link_url: Set(format!("https://mega.nz/file/{status}")),
                work_path: Set(work.to_string()),
                status: Set(status.to_string()),
                file_path: Set(file),
                file_name: Set(None),
                file_size: Set(None),
                error: Set(None),
                updated_at: Set(0),
            };
            external::Entity::insert(row).exec(&self.state.db).await.unwrap();
        }

        /// 削除の途中で止まったときの、台帳の行。
        async fn insert_row(&self, id: &str, kind: Kind, original: &str, state: State) -> PathBuf {
            let trash_dir = self.dir.path().join(TRASH_DIR_NAME).join(id);
            let row = Model {
                id: id.to_string(),
                kind,
                original_path: original.to_string(),
                title: "作品".to_string(),
                trash_dir: trash_dir.display().to_string(),
                stored_name: (kind == Kind::Page).then(|| "00001.png".to_string()),
                position: (kind == Kind::Page).then_some(1),
                parent_id: None,
                bytes: 0,
                deleted_by: None,
                deleted_at: 0,
                state,
                restore_path: None,
                urls: "[]".to_string(),
            };
            let row = row.into_active_model().reset_all();
            TrashEntity::insert(row).exec(&self.state.db).await.unwrap();
            trash_dir
        }

        async fn block(&self, id: &str, url: &str) {
            self.state
                .blocked_urls
                .add(
                    &self.state.db,
                    &self.state.plugin_manager,
                    id,
                    "作品",
                    &[url.to_string()],
                )
                .await
                .unwrap();
        }

        /// 索引を作る(索引の処理は、非同期の文脈では呼べない)。
        async fn scan(&self) {
            let dir = self.dir.path().to_path_buf();
            tokio::task::spawn_blocking(move || scan_dir_indexed(&dir).unwrap())
                .await
                .unwrap();
        }

        /// 索引にある作品のパス。
        async fn listed(&self) -> Vec<String> {
            let dir = self.dir.path().to_path_buf();
            let (_, entries) =
                tokio::task::spawn_blocking(move || query_dir_indexed(&dir, &IndexQuery::default()).unwrap())
                    .await
                    .unwrap();
            entries.into_iter().map(|e| e.path.display().to_string()).collect()
        }

        async fn assert_trash_is_empty(&self) {
            assert!(self.rows().await.is_empty());
            let trash = self.dir.path().join(TRASH_DIR_NAME);
            assert!(std::fs::read_dir(trash).map_or(0, |entries| entries.count()) == 0);
        }
    }

    fn version(path: &str) -> String {
        library::work_version(Path::new(path)).unwrap()
    }

    /// 書き出したときの名前(`000.png`から)を、今のページ数だけ並べたもの。
    fn page_names(path: &str) -> Vec<String> {
        (0..contents(path).len()).map(|i| format!("{i:03}.png")).collect()
    }

    fn contents(path: &str) -> Vec<String> {
        let mut pages = Vec::new();
        while let Ok(page) = fetchtrove::library::read_page(Path::new(path), pages.len()) {
            pages.push(String::from_utf8(page.bytes).unwrap());
        }
        pages
    }

    #[tokio::test]
    async fn a_trashed_work_is_listed_and_comes_back() {
        for name in ["作品.cbz", "作品"] {
            let f = Fixture::new().await;
            let work = f.work(name, URL, &["p0", "p1"]);
            f.scan().await;
            f.trash(&work).await;

            assert!(!Path::new(&work).exists() && f.listed().await.is_empty());
            let items = f.items().await;
            assert_eq!(items.len(), 1);
            let item = &items[0];
            assert_eq!((item.kind, item.title.as_str()), (Kind::Work, "作品"));
            assert_eq!(item.original_path, work);
            assert_eq!(item.deleted_by.as_deref(), Some("alice"));
            assert!(item.bytes > 0 && item.deleted_at > 0 && !item.waits_for_work);

            assert_eq!(restore(&f.state, &item.id).await.unwrap(), work);
            assert_eq!(contents(&work), ["p0", "p1"]);
            assert_eq!(f.listed().await, [work.as_str()]);
            f.assert_trash_is_empty().await;
        }
    }

    #[tokio::test]
    async fn a_new_work_with_the_same_name_does_not_inherit_records() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["古い"]);
        f.rate(&work, 5).await;
        f.read_to(&work, 3).await;
        let attachment = f.dir.path().join("作品.files/a.zip");
        std::fs::create_dir(attachment.parent().unwrap()).unwrap();
        std::fs::write(&attachment, b"zip").unwrap();
        f.external_download(&work, "done", Some(attachment.display().to_string()))
            .await;
        f.trash(&work).await;

        f.work("作品.cbz", "https://example.com/2", &["新しい"]);
        assert_eq!(f.rating(&work).await, None);
        assert_eq!(f.read_page(&work).await, None);
        f.rate(&work, 2).await;

        let restored = restore(&f.state, &f.items().await[0].id).await.unwrap();
        assert_eq!(restored, f.path("作品 (2).cbz"));
        assert_eq!((f.rating(&restored).await, f.rating(&work).await), (Some(5), Some(2)));
        assert_eq!(
            (f.read_page(&restored).await, f.read_page(&work).await),
            (Some(3), None)
        );
        assert_eq!(
            (contents(&restored), contents(&work)),
            (vec!["古い".into()], vec!["新しい".into()])
        );
        let record = external::Entity::find().one(&f.state.db).await.unwrap().unwrap();
        assert_eq!(record.work_path, restored);
        let moved = f.dir.path().join("作品 (2).files").join("a.zip");
        assert!(moved.is_file());
        assert_eq!(record.file_path, Some(moved.display().to_string()));
    }

    #[tokio::test]
    async fn trashing_blocks_every_url_of_the_work() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.write_history(ALIAS, &work).await;
        let blocked = || [URL, ALIAS].map(|url| f.state.blocked_urls.contains(url));

        f.trash(&work).await;
        assert_eq!(blocked(), [true, true]);
        restore(&f.state, &f.items().await[0].id).await.unwrap();
        assert_eq!(blocked(), [false, false]);

        f.trash(&work).await;
        purge(&f.state, &f.items().await[0].id).await.unwrap();
        assert_eq!(blocked(), [true, true]);
        f.assert_trash_is_empty().await;
    }

    /// ゴミ箱にある間にブロックを解除していても、履歴は付け替わる。
    #[tokio::test]
    async fn restoring_under_another_name_keeps_it_downloaded() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.write_history(ALIAS, &work).await;
        let (registry, dir) = (f.state.downloader_registry.clone(), f.dir.path().to_path_buf());
        let downloader: SharedDownloader = tokio::task::spawn_blocking(move || registry.get_or_create(&dir).unwrap())
            .await
            .unwrap();
        let is_known = |url: &str| {
            let mut downloader = downloader.lock().unwrap();
            downloader.refresh_existing_file_names();
            downloader.is_known(url)
        };
        assert!(is_known(URL) && is_known(ALIAS));

        f.trash(&work).await;
        assert!(!is_known(URL) && !is_known(ALIAS));
        f.state.blocked_urls.unblock(&f.state.db, ALIAS).await.unwrap();
        f.work("作品.cbz", "https://example.com/2", &["新しい"]);
        let restored = restore(&f.state, &f.items().await[0].id).await.unwrap();
        assert_ne!(restored, work);
        let path = |url: &str| downloader.lock().unwrap().already_downloaded(url);
        assert_eq!(path(URL), Some(PathBuf::from(&restored)));
        assert_eq!(path(ALIAS), Some(PathBuf::from(&restored)));

        // `BatchDownloader`はTokioランタイムを持つので、非同期の文脈では破棄できない。
        drop(f);
        tokio::task::spawn_blocking(move || drop(downloader)).await.unwrap();
    }

    /// サーバーが使い続けている、ダウンロードの履歴。
    async fn shared_downloader(f: &Fixture) -> SharedDownloader {
        let (registry, dir) = (f.state.downloader_registry.clone(), f.dir.path().to_path_buf());
        tokio::task::spawn_blocking(move || registry.get_or_create(&dir).unwrap())
            .await
            .unwrap()
    }

    /// `url`が取得済みとされている作品のパス。使い続けている履歴と、サーバーを起動し直して
    /// 読み込んだ履歴が同じになることも確かめる。
    async fn saved_as(f: &Fixture, url: &str) -> Option<String> {
        let (shared, dir, url) = (shared_downloader(f).await, f.dir.path().to_path_buf(), url.to_string());
        tokio::task::spawn_blocking(move || {
            // タスクは、始めにファイルの一覧を読み直す。
            let mut shared = shared.lock().unwrap();
            shared.refresh_existing_file_names();
            let saved = shared.already_downloaded(&url);
            let mut reloaded = BatchDownloader::try_new(dir).unwrap();
            assert_eq!(reloaded.already_downloaded(&url), saved, "{url}");
            saved.map(|path| path.display().to_string())
        })
        .await
        .unwrap()
    }

    async fn unblock(f: &Fixture, url: &str) {
        assert!(f.state.blocked_urls.unblock(&f.state.db, url).await.unwrap());
    }

    async fn register(f: &Fixture, url: &str) -> Result<PathBuf, ImportError> {
        let downloader = shared_downloader(f).await;
        let (state, url) = (f.state.clone(), url.to_string());
        tokio::task::spawn_blocking(move || {
            let mut file = tempfile::NamedTempFile::new().unwrap();
            std::io::Write::write_all(&mut file, b"page").unwrap();
            let file = ImportFile {
                name: "1.png".to_string(),
                path: file.into_temp_path(),
            };
            let metadata = ImportMetadata {
                title: Some("作品".to_string()),
                source_url: Some(url),
                ..Default::default()
            };
            import_work(&downloader, &state.plugin_manager, metadata, vec![file])
        })
        .await
        .unwrap()
    }

    /// 間違って登録した作品を削除して、同じ取得元URLで登録し直せる。
    #[tokio::test]
    async fn a_deleted_work_can_be_registered_again() {
        let f = Fixture::new().await;
        let work = register(&f, URL).await.unwrap().display().to_string();
        assert!(matches!(register(&f, URL).await, Err(ImportError::Duplicate(_))));
        f.trash(&work).await;
        // 同じ名前の別の作品があっても同じ。
        f.work("作品.cbz", "https://example.com/2", &["別"]);
        let again = register(&f, URL).await.unwrap();
        assert!(again.is_file());
        assert!(matches!(register(&f, URL).await, Err(ImportError::Duplicate(_))));
    }

    /// ブロックを解除したら、同じ名前の別の作品があっても、また取得できる。
    #[tokio::test]
    async fn an_unblocked_url_can_be_collected_beside_a_work_with_the_same_name() {
        const OTHER: &str = "https://example.com/2";
        const OTHER_ALIAS: &str = "https://example.com/2-alias";
        for loaded_before in [true, false] {
            let f = Fixture::new().await;
            std::fs::create_dir(f.dir.path().join("a")).unwrap();
            std::fs::create_dir(f.dir.path().join("b")).unwrap();
            let work = f.work("a/日記.cbz", URL, &["p0"]);
            f.write_history(URL, &work).await;
            f.write_history(ALIAS, &work).await;
            if loaded_before {
                assert_eq!(saved_as(&f, ALIAS).await, Some(work.clone()));
            }
            f.trash(&work).await;
            // 同じ場所と、別のフォルダに。
            f.work("a/日記.cbz", OTHER, &["別"]);
            f.write_history(OTHER, &work).await;
            f.write_history(OTHER_ALIAS, &work).await;
            f.work("b/日記.cbz", "https://example.com/3", &["別"]);

            unblock(&f, URL).await;
            unblock(&f, ALIAS).await;
            assert_eq!(saved_as(&f, URL).await, None);
            assert_eq!(saved_as(&f, ALIAS).await, None);
            if !loaded_before {
                assert_eq!(saved_as(&f, OTHER_ALIAS).await, Some(work.clone()));
            }
            assert_eq!(contents(&work), ["別"]);

            // ゴミ箱に残っているので復元でき、別の名前でも、兼ねていたURLごと取得済みに戻る。
            let restored = restore(&f.state, &f.items().await[0].id).await.unwrap();
            assert_eq!(restored, f.path("a/日記 (2).cbz"));
            for url in [URL, ALIAS] {
                assert_eq!(saved_as(&f, url).await, Some(restored.clone()));
            }
        }
    }

    /// 元の場所に戻したときも、兼ねていたURLごと取得済みに戻る。
    #[tokio::test]
    async fn restoring_in_place_after_unblocking_keeps_every_url_known() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.write_history(URL, &work).await;
        f.write_history(ALIAS, &work).await;
        assert_eq!(saved_as(&f, ALIAS).await, Some(work.clone()));
        f.trash(&work).await;
        unblock(&f, URL).await;
        unblock(&f, ALIAS).await;
        assert_eq!(saved_as(&f, ALIAS).await, None);
        assert_eq!(restore(&f.state, &f.items().await[0].id).await.unwrap(), work);
        for url in [URL, ALIAS] {
            assert_eq!(saved_as(&f, url).await, Some(work.clone()));
        }
    }

    /// 同じURLの作品がほかにもあれば、ブロックを解除しても取得済みのまま。
    #[tokio::test]
    async fn unblocking_a_url_whose_work_exists_keeps_it_known() {
        let f = Fixture::new().await;
        let kept = f.work("残す.cbz", URL, &["p0"]);
        // 後から保存した方が、履歴に残る。
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.write_history(URL, &work).await;
        f.write_history(ALIAS, &work).await;
        saved_as(&f, URL).await;
        f.trash(&work).await;
        unblock(&f, URL).await;
        unblock(&f, ALIAS).await;
        assert_eq!(saved_as(&f, URL).await, Some(kept));
        assert_eq!(saved_as(&f, ALIAS).await, None);
    }

    /// 2つの作品が同じURLを兼ねていた。両方を削除して一方を戻せば、そのURLは取得済みに戻る。
    #[tokio::test]
    async fn a_url_shared_by_two_deleted_works_follows_the_restored_one() {
        let f = Fixture::new().await;
        let old = f.work("古い.cbz", URL, &["p0"]);
        f.write_history(ALIAS, &old).await;
        saved_as(&f, ALIAS).await;
        f.trash(&old).await;
        let old_id = f.items().await[0].id.clone();
        unblock(&f, ALIAS).await;
        // 解除した後に、`ALIAS`を兼ねる別の作品を取得した。
        let new = f.work("新しい.cbz", "https://example.com/2", &["p0"]);
        f.replace_history(ALIAS, &new).await;
        f.trash(&new).await;
        let new_id = f.items().await.into_iter().find(|i| i.id != old_id).unwrap().id;

        restore(&f.state, &old_id).await.unwrap();
        let reloaded = async || {
            let dir = f.dir.path().to_path_buf();
            tokio::task::spawn_blocking(move || BatchDownloader::try_new(dir).unwrap().already_downloaded(ALIAS))
                .await
                .unwrap()
        };
        assert_eq!(reloaded().await, Some(PathBuf::from(&old)));
        assert!(f.state.blocked_urls.contains(ALIAS), "もう一方はまだゴミ箱にある");
        restore(&f.state, &new_id).await.unwrap();
        assert_eq!(reloaded().await, Some(PathBuf::from(&old)));
        assert!(!f.state.blocked_urls.contains(ALIAS));
    }

    #[tokio::test]
    async fn a_work_with_an_active_external_download_is_refused() {
        for status in ["queued", "running"] {
            let f = Fixture::new().await;
            let work = f.work("作品.cbz", URL, &["p0"]);
            f.external_download(&work, status, None).await;
            let result = trash_work(&f.state, "alice", &work).await;
            assert!(matches!(result, Err(TrashOpError::Conflict(_))), "{result:?}");
            assert_eq!(contents(&work), ["p0"]);
            assert!(!f.state.blocked_urls.contains(URL));
            f.assert_trash_is_empty().await;
        }
    }

    #[tokio::test]
    async fn pages_come_back_near_their_place() {
        for name in ["作品.cbz", "作品"] {
            let f = Fixture::new().await;
            let work = f.work(name, URL, &["p0", "p1", "p2"]);
            f.read_to(&work, 3).await;
            f.edit(&work, &["000.png", "002.png"]).await.unwrap();
            assert_eq!(contents(&work), ["p0", "p2"]);
            assert_eq!(f.read_page(&work).await, Some(2));
            let items = f.items().await;
            assert_eq!(items.len(), 1);
            assert_eq!(
                (items[0].kind, items[0].position, items[0].bytes),
                (Kind::Page, Some(1), 2)
            );

            assert_eq!(restore(&f.state, &items[0].id).await.unwrap(), work);
            assert_eq!(contents(&work), ["p0", "p1", "p2"]);
            assert_eq!(f.read_page(&work).await, Some(3));
            f.assert_trash_is_empty().await;

            // 2枚まとめて外し、一覧に出る順に戻しても元の順になる。
            f.edit(&work, &["000.png"]).await.unwrap();
            for item in f.items().await {
                restore(&f.state, &item.id).await.unwrap();
            }
            assert_eq!(contents(&work), ["p0", "p1", "p2"]);

            // 戻す前に1枚に減らしていれば、末尾に入る。
            f.edit(&work, &["000.png", "001.png"]).await.unwrap();
            let last = f.items().await[0].id.clone();
            f.edit(&work, &["001.png"]).await.unwrap();
            restore(&f.state, &last).await.unwrap();
            assert_eq!(contents(&work), ["p1", "p2"]);
        }
    }

    #[tokio::test]
    async fn a_refused_edit_leaves_nothing_in_the_trash() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0", "p1"]);
        let stale = vec!["000.png".to_string(), "x.png".to_string()];
        let result = edit_work_pages(
            &f.state,
            "alice",
            &work,
            version(&work),
            stale,
            vec!["000.png".to_string()],
        )
        .await;
        assert!(matches!(result, Err(TrashOpError::Conflict(_))), "{result:?}");
        let result = f.edit(&work, &[]).await;
        assert!(matches!(result, Err(TrashOpError::BadRequest(_))), "{result:?}");
        assert_eq!(contents(&work), ["p0", "p1"]);
        f.assert_trash_is_empty().await;
    }

    #[tokio::test]
    async fn a_page_waits_for_its_trashed_work() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0", "p1"]);
        f.edit(&work, &["000.png"]).await.unwrap();
        f.trash(&work).await;
        let items = f.items().await;
        let find = |kind| items.iter().find(|item| item.kind == kind).unwrap();
        let (page, trashed) = (find(Kind::Page), find(Kind::Work));
        assert!(page.waits_for_work && !trashed.waits_for_work);
        match restore(&f.state, &page.id).await {
            Err(TrashOpError::Conflict(message)) => assert!(message.contains("先に作品を復元してください")),
            result => panic!("{result:?}"),
        }

        f.work("作品.cbz", "https://example.com/2", &["別"]);
        let restored = restore(&f.state, &trashed.id).await.unwrap();
        assert_ne!(restored, work);
        assert_eq!(restore(&f.state, &page.id).await.unwrap(), restored);
        assert_eq!(contents(&restored), ["p0", "p1"]);
        assert_eq!(contents(&work), ["別"]);
        f.assert_trash_is_empty().await;
    }

    #[tokio::test]
    async fn purging_a_work_purges_its_pages() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0", "p1", "p2"]);
        f.rate(&work, 5).await;
        f.edit(&work, &["000.png"]).await.unwrap();
        let other = f.work("別.cbz", "https://example.com/2", &["p0", "p1"]);
        f.edit(&other, &["000.png"]).await.unwrap();
        f.trash(&work).await;
        let id = f.items().await.into_iter().find(|i| i.kind == Kind::Work).unwrap().id;
        assert_eq!(f.rating(&record_key(&id)).await, Some(5));

        purge(&f.state, &id).await.unwrap();
        assert_eq!(f.rating(&record_key(&id)).await, None);
        let items = f.items().await;
        assert_eq!(items.len(), 1, "別の作品のページは残る");
        assert_eq!(items[0].original_path, other);
        assert!(matches!(purge(&f.state, &id).await, Err(TrashOpError::NotFound(_))));

        purge(&f.state, &items[0].id).await.unwrap();
        f.assert_trash_is_empty().await;
        assert_eq!(contents(&other), ["p0"]);
    }

    /// 1回の編集で外したページは同じフォルダに入る。1枚を消しても、残りは戻せる。
    #[tokio::test]
    async fn purging_a_page_keeps_the_others_of_the_same_edit() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0", "p1", "p2"]);
        f.edit(&work, &["000.png"]).await.unwrap();
        let items = f.items().await;
        purge(&f.state, &items[0].id).await.unwrap();
        restore(&f.state, &items[1].id).await.unwrap();
        assert_eq!(contents(&work), ["p0", "p2"]);
        f.assert_trash_is_empty().await;
    }

    #[tokio::test]
    async fn concurrent_requests_on_one_item_do_not_lose_it() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0", "p1"]);
        let (a, b) = tokio::join!(
            trash_work(&f.state, "alice", &work),
            trash_work(&f.state, "alice", &work)
        );
        assert!(a.is_ok() && matches!(b, Err(TrashOpError::NotFound(_))), "{b:?}");
        assert!(f.state.blocked_urls.contains(URL));

        let id = f.items().await[0].id.clone();
        let (a, b, c) = tokio::join!(restore(&f.state, &id), restore(&f.state, &id), purge(&f.state, &id));
        assert_eq!(a.unwrap(), work);
        assert!(matches!(b, Err(TrashOpError::NotFound(_))));
        assert!(matches!(c, Err(TrashOpError::NotFound(_))));
        assert_eq!(contents(&work), ["p0", "p1"]);
        f.assert_trash_is_empty().await;
    }

    /// 呼び出し側(HTTPの接続)が途中でいなくなっても、最後まで進む。
    #[tokio::test]
    async fn an_operation_finishes_even_if_the_caller_goes_away() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        // 1回だけ進めて破棄する。`timeout`では、長さが0でもタイマーの次の刻み(Windowsでは
        // 約15ms)まで待つため、その間に操作が終わることがある。
        assert!(trash_work(&f.state, "alice", &work).now_or_never().is_none());
        for _ in 0..500 {
            if !f.items().await.is_empty() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        assert_eq!(f.items().await.len(), 1);
    }

    /// まとめて操作する途中で接続が切れても、残りの項目まで進む。
    #[tokio::test]
    async fn a_bulk_request_finishes_even_if_the_client_disconnects() {
        use crate::handlers::trash::{PurgeTrashRequest, RestoreTrashRequest, TrashWorksRequest};
        use crate::handlers::trash::{create, purge, restore};
        use axum::Json;
        use axum::extract::State as Extracted;

        let f = Fixture::new().await;
        let paths: Vec<String> = (0..3)
            .map(|i| f.work(&format!("{i}.cbz"), &format!("https://example.com/{i}"), &["p"]))
            .collect();
        let user = || {
            crate::auth::TasksAccess(crate::auth::AuthUser {
                id: f.user.clone(),
                username: "alice".to_string(),
                is_admin: true,
                permissions: Vec::new(),
            })
        };
        let state = || Extracted(f.state.clone());
        // 処理を始めたところで切れる。
        fn disconnect(request: impl Future) {
            assert!(request.now_or_never().is_none());
        }
        let wait_for = async |count: usize| {
            for _ in 0..500 {
                let rows = f.rows().await;
                if rows.len() == count && rows.iter().all(|row| row.state == State::Stored) {
                    return;
                }
                tokio::time::sleep(std::time::Duration::from_millis(10)).await;
            }
            panic!("{count}件にならない: {:?}", f.rows().await);
        };

        disconnect(create(
            user(),
            state(),
            Json(TrashWorksRequest { paths: paths.clone() }),
        ));
        wait_for(3).await;
        let ids = async || f.items().await.into_iter().map(|item| item.id).collect::<Vec<_>>();
        let request = RestoreTrashRequest { ids: ids().await };
        disconnect(restore(user(), state(), Json(request)));
        wait_for(0).await;
        assert!(paths.iter().all(|path| Path::new(path).is_file()));

        for path in &paths {
            f.trash(path).await;
        }
        let request = PurgeTrashRequest {
            ids: Some(ids().await),
            all: false,
        };
        disconnect(purge(user(), state(), Json(request)));
        wait_for(0).await;
        f.assert_trash_is_empty().await;
    }

    #[tokio::test]
    async fn interrupted_moves_are_settled() {
        let f = Fixture::new().await;
        // ゴミ箱に移し終えていた。
        let moved = f.work("移動済み.cbz", URL, &["p0", "p1"]);
        f.edit(&moved, &["000.png"]).await.unwrap();
        f.rate(&moved, 5).await;
        f.scan().await;
        let dir = f.insert_row("moved", Kind::Work, &moved, State::Moving).await;
        f.block("moved", URL).await;
        fetchtrove::trash::move_to_trash(Path::new(&moved), &dir).unwrap();
        // まだ元の場所にあった(記録だけ付け替えた後でも戻す)。
        let kept = f.work("元のまま.cbz", ALIAS, &["p0"]);
        f.insert_row("kept", Kind::Work, &kept, State::Moving).await;
        f.block("kept", ALIAS).await;
        f.rate(&record_key("kept"), 4).await;
        // どちらにも無い。
        let gone = f.path("無い.cbz");
        let gone_dir = f.insert_row("gone", Kind::Work, &gone, State::Moving).await;
        std::fs::create_dir_all(gone_dir.join("files")).unwrap();
        std::fs::write(gone_dir.join("files/a.zip"), b"zip").unwrap();
        // ページ。
        let page_dir = f.insert_row("page", Kind::Page, &kept, State::Moving).await;
        std::fs::create_dir_all(&page_dir).unwrap();
        std::fs::write(page_dir.join("00001.png"), b"page").unwrap();
        f.insert_row("no-page", Kind::Page, &kept, State::Moving).await;
        let unreadable = f.insert_row("unreadable", Kind::Page, &kept, State::Moving).await;
        std::fs::write(&unreadable, "フォルダとして開けない").unwrap();
        f.insert_row("unmounted", Kind::Page, &gone, State::Moving).await;

        settle_interrupted(&f.state).await.unwrap();

        let rows = f.rows().await;
        let row = |id: &str| rows.iter().find(|row| row.id == id);
        assert_eq!(row("moved").unwrap().state, State::Stored);
        assert!(row("moved").unwrap().bytes > 0);
        assert!(!f.listed().await.contains(&moved));
        assert_eq!(
            (f.rating(&moved).await, f.rating(&record_key("moved")).await),
            (None, Some(5))
        );
        assert!(f.state.blocked_urls.contains(URL));
        let page_of_moved = rows
            .iter()
            .find(|row| row.original_path == moved && row.kind == Kind::Page);
        assert_eq!(page_of_moved.unwrap().parent_id.as_deref(), Some("moved"));

        assert!(row("kept").is_none());
        assert_eq!(f.rating(&kept).await, Some(4));
        assert!(!f.state.blocked_urls.contains(ALIAS));
        assert_eq!(
            row("gone").unwrap().state,
            State::Moving,
            "付随するファイルが残っている"
        );
        assert!(gone_dir.join("files/a.zip").is_file());
        assert_eq!(
            (row("page").unwrap().state, row("page").unwrap().bytes),
            (State::Stored, 4)
        );
        assert!(row("no-page").is_none());
        #[cfg(unix)]
        assert_eq!(
            row("unreadable").unwrap().state,
            State::Moving,
            "あるか分からなければ残す"
        );
        assert_eq!(row("unmounted").unwrap().state, State::Moving, "作品も無ければ残す");
    }

    /// ファイルを移し終えて止まった後に、同じ名前の作品が保存されていても、その記録や
    /// ページ・索引を巻き込まない。
    #[tokio::test]
    async fn settling_a_moved_work_leaves_a_new_one_with_the_same_name() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["古い"]);
        f.rate(&work, 5).await;
        f.trash(&work).await;
        let id = f.items().await[0].id.clone();
        set_state(&f.state.db, &id, State::Moving, None).await.unwrap();
        f.work("作品.cbz", ALIAS, &["新しい", "p1"]);
        f.rate(&work, 2).await;
        f.edit(&work, &["000.png"]).await.unwrap();
        set_state(&f.state.db, &id, State::Moving, None).await.unwrap();
        f.scan().await;

        settle_interrupted(&f.state).await.unwrap();
        let items = f.items().await;
        assert_eq!(items.len(), 2);
        assert!(items.iter().all(|item| !item.waits_for_work));
        assert_eq!(
            (f.rating(&work).await, f.rating(&record_key(&id)).await),
            (Some(2), Some(5))
        );
        assert_eq!(f.listed().await, [work]);
    }

    /// 移し終えた後の記録に失敗して止まった項目は、同じパスの次の操作の前に片付ける。
    #[tokio::test]
    async fn an_unfinished_move_is_settled_before_the_next_operation() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["古い"]);
        f.rate(&work, 5).await;
        f.trash(&work).await;
        let old = f.items().await[0].id.clone();
        set_state(&f.state.db, &old, State::Moving, None).await.unwrap();
        f.work("作品.cbz", ALIAS, &["新しい"]);
        f.rate(&work, 2).await;

        f.trash(&work).await;
        let items = f.items().await;
        assert_eq!(items.len(), 2);
        let new = items.iter().find(|item| item.id != old).unwrap().id.clone();
        for (id, rating, content) in [(&new, 2, "新しい"), (&old, 5, "古い")] {
            // 項目を指定した操作の前にも片付ける。
            set_state(&f.state.db, id, State::Moving, None).await.unwrap();
            let restored = restore(&f.state, id).await.unwrap();
            assert_eq!(f.rating(&restored).await, Some(rating));
            assert_eq!(contents(&restored), [content]);
        }
        f.assert_trash_is_empty().await;
    }

    /// 復元した後の記録に失敗して止まった作品を、もう一度削除・編集しても、記録とページは
    /// 取り残されない。
    #[tokio::test]
    async fn an_unfinished_restore_is_settled_before_the_next_operation() {
        for edit_first in [false, true] {
            let f = Fixture::new().await;
            let work = f.work("作品.cbz", URL, &["p0", "p1", "p2"]);
            f.rate(&work, 5).await;
            f.edit(&work, &["000.png", "002.png"]).await.unwrap();
            let page = f.items().await[0].id.clone();
            f.trash(&work).await;
            let id = f.items().await.into_iter().find(|i| i.kind == Kind::Work).unwrap().id;
            let trash_dir = f.dir.path().join(TRASH_DIR_NAME).join(&id);
            let target = f.path("作品 (2).cbz");
            fetchtrove::trash::restore_from_trash(&trash_dir, Path::new(&target)).unwrap();
            set_state(&f.state.db, &id, State::Restoring, Some(target.clone()))
                .await
                .unwrap();

            if edit_first {
                // 作品を待っているページも、先に作品の方を片付けて戻せる。
                assert_eq!(restore(&f.state, &page).await.unwrap(), target);
                assert_eq!(f.rating(&target).await, Some(5));
                continue;
            }
            f.trash(&target).await;
            assert!(f.rows().await.iter().all(|row| row.id != id));
            let again = f.items().await.into_iter().find(|i| i.kind == Kind::Work).unwrap().id;
            assert_eq!(restore(&f.state, &again).await.unwrap(), target);
            assert_eq!(f.rating(&target).await, Some(5));
            assert_eq!(restore(&f.state, &page).await.unwrap(), target);
            f.assert_trash_is_empty().await;
        }
    }

    /// 名前を決めてから移すまでの間に、その名前で別の作品が保存された。
    #[tokio::test]
    async fn restoring_picks_another_name_when_it_was_taken_meanwhile() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["古い"]);
        f.rate(&work, 5).await;
        std::fs::create_dir(f.path("作品.files")).unwrap();
        std::fs::write(f.path("作品.files/a.zip"), b"old").unwrap();
        f.trash(&work).await;
        let row = f.rows().await.remove(0);
        f.work("作品.cbz", ALIAS, &["新しい"]);
        std::fs::create_dir(f.path("作品.files")).unwrap();
        std::fs::write(f.path("作品.files/b.zip"), b"new").unwrap();

        let restored = restore_work(&f.state, row, PathBuf::from(&work)).await.unwrap();
        assert_eq!(restored, f.path("作品 (2).cbz"));
        assert_eq!(
            (contents(&restored), contents(&work)),
            (vec!["古い".into()], vec!["新しい".into()])
        );
        assert_eq!((f.rating(&restored).await, f.rating(&work).await), (Some(5), None));
        assert_eq!(std::fs::read(f.path("作品 (2).files/a.zip")).unwrap(), b"old");
        assert_eq!(std::fs::read(f.path("作品.files/b.zip")).unwrap(), b"new");
        assert!(!Path::new(&f.path("作品.files/a.zip")).exists());
        f.assert_trash_is_empty().await;
    }

    /// 作品を移せず、先に出した付随するファイルも戻せなかったときは、名前を選び直す前に戻す。
    #[tokio::test]
    async fn files_left_outside_by_a_failed_restore_go_back_to_the_trash() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        let files = f.dir.path().join("作品.files");
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join("a.zip"), b"zip").unwrap();
        f.trash(&work).await;
        let row = f.rows().await.remove(0);
        let trash_dir = Path::new(&row.trash_dir);

        // ゴミ箱から出ていなければ、保存先にあるのは別の作品のもの。
        std::fs::create_dir(&files).unwrap();
        std::fs::write(files.join("b.zip"), b"other").unwrap();
        assert!(settle_failed_restore(trash_dir, Path::new(&work), true).unwrap());
        assert!(files.join("b.zip").is_file());
        std::fs::remove_dir_all(&files).unwrap();

        std::fs::rename(trash_dir.join("files"), &files).unwrap();
        assert!(settle_failed_restore(trash_dir, Path::new(&work), true).unwrap());
        assert!(!files.exists());
        assert_eq!(restore(&f.state, &row.id).await.unwrap(), work);
        assert_eq!(std::fs::read(files.join("a.zip")).unwrap(), b"zip");
    }

    /// ライブラリのドライブが外れている間は、消えたものとみなさない。
    #[tokio::test]
    async fn purging_while_the_drive_is_gone_keeps_the_items() {
        let f = Fixture::new().await;
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.rate(&work, 5).await;
        let other = f.work("別.cbz", ALIAS, &["p0", "p1"]);
        f.edit(&other, &["000.png"]).await.unwrap();
        f.trash(&work).await;
        let find = |items: &[TrashItem], kind| items.iter().find(|i| i.kind == kind).unwrap().id.clone();
        let items = f.items().await;
        let (work_id, page_id) = (find(&items, Kind::Work), find(&items, Kind::Page));

        let trash_root = f.dir.path().join(TRASH_DIR_NAME);
        let away = f.dir.path().join("away");
        std::fs::rename(&trash_root, &away).unwrap();
        for id in [&work_id, &page_id] {
            let result = purge(&f.state, id).await;
            assert!(matches!(result, Err(TrashOpError::Internal(_))), "{result:?}");
        }
        assert_eq!(f.items().await.len(), 2, "まだ復元できる");
        set_state(&f.state.db, &work_id, State::Purging, None).await.unwrap();
        settle_interrupted(&f.state).await.unwrap();
        assert_eq!(f.rows().await.len(), 2);
        assert_eq!(f.rating(&record_key(&work_id)).await, Some(5));

        std::fs::rename(&away, &trash_root).unwrap();
        restore(&f.state, &page_id).await.unwrap();
        assert_eq!(contents(&other), ["p0", "p1"]);
        // 止まっていた完全な削除は、もう一度頼めば終わる。
        purge(&f.state, &work_id).await.unwrap();
        f.assert_trash_is_empty().await;
    }

    #[tokio::test]
    async fn interrupted_restores_and_purges_are_settled() {
        let f = Fixture::new().await;
        let set = |id: String, state: State, restore_path: Option<String>| {
            let db = f.state.db.clone();
            async move { set_state(&db, &id, state, restore_path).await.unwrap() }
        };
        // 戻し終えていた。
        let done = f.work("戻し済み.cbz", URL, &["p0", "p1"]);
        f.rate(&done, 5).await;
        f.edit(&done, &["000.png"]).await.unwrap();
        f.trash(&done).await;
        let done_id = f.items().await.into_iter().find(|i| i.kind == Kind::Work).unwrap().id;
        let target = f.path("戻し済み (2).cbz");
        fetchtrove::trash::restore_from_trash(&f.dir.path().join(TRASH_DIR_NAME).join(&done_id), Path::new(&target))
            .unwrap();
        set(done_id.clone(), State::Restoring, Some(target.clone())).await;
        // まだゴミ箱にあった。
        let half = f.work("途中.cbz", ALIAS, &["p0"]);
        f.rate(&half, 4).await;
        f.trash(&half).await;
        let half_id = f.items().await[0].id.clone();
        set(half_id.clone(), State::Restoring, Some(half.clone())).await;
        // 消している途中だった。
        let purged = f.work("消す.cbz", "https://example.com/3", &["p0"]);
        f.trash(&purged).await;
        let purged_id = f.items().await[0].id.clone();
        set(purged_id.clone(), State::Purging, None).await;

        settle_interrupted(&f.state).await.unwrap();

        let rows = f.rows().await;
        assert!(rows.iter().all(|row| row.id != done_id && row.id != purged_id));
        assert_eq!(f.rating(&target).await, Some(5));
        assert!(!f.state.blocked_urls.contains(URL));
        let page = rows.iter().find(|row| row.kind == Kind::Page).unwrap();
        assert_eq!((page.original_path.as_str(), &page.parent_id), (target.as_str(), &None));

        let row = rows.iter().find(|row| row.id == half_id).unwrap();
        assert_eq!((row.state, &row.restore_path), (State::Stored, &None));
        assert!(f.state.blocked_urls.contains(ALIAS));
        assert_eq!(restore(&f.state, &half_id).await.unwrap(), half);
        assert_eq!(f.rating(&half).await, Some(4));

        assert!(!f.dir.path().join(TRASH_DIR_NAME).join(&purged_id).exists());
        assert!(f.state.blocked_urls.contains("https://example.com/3"));
    }

    #[tokio::test]
    async fn paths_outside_the_roots_are_forbidden() {
        let f = Fixture::new().await;
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("a.cbz"), b"x").unwrap();
        let work = f.work("作品.cbz", URL, &["p0"]);
        f.trash(&work).await;
        let trashed = f
            .dir
            .path()
            .join(TRASH_DIR_NAME)
            .join(&f.items().await[0].id)
            .join("work/作品.cbz");
        assert!(trashed.is_file());
        std::fs::create_dir(f.dir.path().join("フォルダ")).unwrap();
        std::fs::write(f.dir.path().join("フォルダ/a.txt"), b"x").unwrap();

        let attempt = async |path: &str| {
            let edited = edit_work_pages(
                &f.state,
                "alice",
                path,
                String::new(),
                vec!["a".into()],
                vec!["a".into()],
            )
            .await;
            (trash_work(&f.state, "alice", path).await, edited)
        };
        for path in [
            outside.path().join("a.cbz").display().to_string(),
            f.path("../a.cbz"),
            trashed.display().to_string(),
        ] {
            let results = attempt(&path).await;
            assert!(
                matches!(
                    results,
                    (Err(TrashOpError::Forbidden(_)), Err(TrashOpError::Forbidden(_)))
                ),
                "{path}: {results:?}"
            );
        }
        for path in [f.path(""), f.path("フォルダ"), f.path("無い.cbz")] {
            let (trash, edit) = attempt(&path).await;
            for error in [trash.unwrap_err(), edit.unwrap_err()] {
                assert!(
                    matches!(error, TrashOpError::BadRequest(_) | TrashOpError::NotFound(_)),
                    "{path}: {error:?}"
                );
            }
        }
        assert!(outside.path().join("a.cbz").is_file() && trashed.is_file());
        assert!(f.dir.path().join("フォルダ/a.txt").is_file());
        assert_eq!(f.rows().await.len(), 1);
    }

    /// 作者のいる作品を、フォルダごと作る。
    fn work_by(f: &Fixture, name: &str, url: &str, author: Option<&str>) -> String {
        let path = PathBuf::from(f.path(name));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let kind = if name.ends_with(".cbz") {
            WorkKind::Manga
        } else {
            WorkKind::Illustration
        };
        let work = ScrapedWork {
            metadata: WorkMetadata::new("作品", url)
                .kind(kind)
                .author(author.map(str::to_string)),
            pages: ["p0", "p1"]
                .iter()
                .enumerate()
                .map(|(i, page)| PageImage::in_memory(i as u32, "p.png", page.as_bytes().to_vec()))
                .collect(),
        };
        fetchtrove::cbz::write_work(&path, work).unwrap();
        f.path(name)
    }

    fn folder(f: &Fixture, name: &str) {
        create_folder(f.dir.path(), name, false, &[]).unwrap();
    }

    async fn relocate(f: &Fixture, path: &str, folder: Option<&str>) -> OpResult<String> {
        // 許可ルートと同じく、正規化したパスを渡す。
        let dir = f
            .state
            .library_roots
            .resolve(&f.dir.path().display().to_string())
            .unwrap();
        relocate_work(&f.state, "alice", &dir, path, folder).await
    }

    fn modified(path: &str) -> SystemTime {
        std::fs::metadata(path).unwrap().modified().unwrap()
    }

    #[tokio::test]
    async fn a_relocated_work_keeps_everything() {
        for name in ["作品.cbz", "作品"] {
            let f = Fixture::new().await;
            folder(&f, "F");
            let work = work_by(&f, &format!("作者/{name}"), URL, Some("作者"));
            let old = SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_600_000_000);
            if name.ends_with(".cbz") {
                let file = std::fs::File::options().write(true).open(&work).unwrap();
                file.set_modified(old).unwrap();
            }
            let before = modified(&work);
            let files = files_dir_of(Path::new(&work), !name.ends_with(".cbz"));
            std::fs::create_dir(&files).unwrap();
            std::fs::write(files.join("a.zip"), b"zip").unwrap();
            f.external_download(&work, "done", Some(files.join("a.zip").display().to_string()))
                .await;
            f.rate(&work, 5).await;
            f.read_to(&work, 2).await;
            f.scan().await;
            let cache = library::thumbnail_cache_path(Path::new(&work)).unwrap();
            std::fs::create_dir_all(cache.parent().unwrap()).unwrap();
            std::fs::write(&cache, b"thumbnail").unwrap();

            let moved = relocate(&f, &work, Some("F")).await.unwrap();
            assert_eq!(moved, f.path(&format!("F/作者/{name}")));
            assert_eq!(contents(&moved), ["p0", "p1"]);
            assert_eq!(modified(&moved), before);
            assert_eq!((f.rating(&moved).await, f.read_page(&moved).await), (Some(5), Some(2)));
            assert_eq!((f.rating(&work).await, f.read_page(&work).await), (None, None));
            assert_eq!(f.listed().await, [moved.as_str()]);
            let record = external::Entity::find().one(&f.state.db).await.unwrap().unwrap();
            let file = files_dir_of(Path::new(&moved), !name.ends_with(".cbz")).join("a.zip");
            assert!(file.is_file());
            assert_eq!(record.work_path, moved);
            assert_eq!(record.file_path, Some(file.display().to_string()));
            let cache = library::thumbnail_cache_path(Path::new(&moved)).unwrap();
            assert_eq!(std::fs::read(cache).unwrap(), b"thumbnail");
            assert!(!f.dir.path().join("作者").exists(), "空になったフォルダは消す");
            f.assert_trash_is_empty().await;
        }
    }

    #[tokio::test]
    async fn a_relocated_work_is_not_collected_again() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let work = work_by(&f, "example.com/作品.cbz", URL, None);
        // 同じ名前の別の作品が行き先にあり、名前だけでは見分けられない。
        work_by(&f, "F/作品.cbz", "", None);
        f.write_history(ALIAS, &work).await;
        let history = f.dir.path().join(".comic-scraper-downloaded.sqlite3");
        let connect = || async {
            sea_orm::Database::connect(format!("sqlite://{}", history.display()))
                .await
                .unwrap()
        };
        let db = connect().await;
        db.execute_unprepared(
            "CREATE TABLE IF NOT EXISTS pending_works (url TEXT PRIMARY KEY, reason TEXT NOT NULL, path TEXT)",
        )
        .await
        .unwrap();
        db.execute_unprepared(&format!(
            "INSERT INTO pending_works VALUES ('https://example.com/pending', 'まだ', '{work}')"
        ))
        .await
        .unwrap();
        db.close().await.unwrap();
        assert_eq!(saved_as(&f, URL).await.as_deref(), Some(work.as_str()));

        let moved = relocate(&f, &work, Some("F")).await.unwrap();
        assert_eq!(moved, f.path("F/作品 (2).cbz"));
        for url in [URL, ALIAS] {
            assert_eq!(saved_as(&f, url).await.as_deref(), Some(moved.as_str()));
            assert!(!f.state.blocked_urls.contains(url));
        }
        let db = connect().await;
        let row = db
            .query_one_raw(sea_orm::Statement::from_string(
                db.get_database_backend(),
                "SELECT path FROM pending_works",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get::<String>("", "path").unwrap(), moved);
        db.close().await.unwrap();
    }

    /// 作品が出力先の外へ出た後も、出力先の履歴は作品を追い続ける。
    #[tokio::test]
    async fn a_work_outside_its_output_dir_is_not_collected_again() {
        // 履歴を開いているとき(実行中のタスク)と、タスクがあるだけのとき。
        for is_loaded in [true, false] {
            let f = Fixture::new().await;
            folder(&f, "F");
            folder(&f, "G");
            let work = work_by(&f, "tasks/example.com/作品.cbz", URL, None);
            let output = f.state.library_roots.resolve(&f.path("tasks")).unwrap();
            f.write_history_in(&output, ALIAS, &work).await;
            let registry = f.state.downloader_registry.clone();
            let shared = if is_loaded {
                let output = output.clone();
                let shared = tokio::task::spawn_blocking(move || registry.get_or_create(&output).unwrap()).await;
                Some(shared.unwrap())
            } else {
                let task = crate::tasks::tests::task_saving_to("t", &output.display().to_string());
                crate::tasks::create(&f.state.db, &f.user, task).await.unwrap();
                None
            };
            let saved = async || {
                let (shared, output) = (shared.clone(), output.clone());
                tokio::task::spawn_blocking(move || {
                    let reloaded = BatchDownloader::try_new(output).unwrap().already_downloaded(ALIAS);
                    if let Some(shared) = shared {
                        let mut shared = shared.lock().unwrap();
                        shared.refresh_existing_file_names();
                        assert_eq!(shared.already_downloaded(ALIAS), reloaded);
                    }
                    reloaded
                })
                .await
                .unwrap()
            };

            let first = relocate(&f, &work, Some("F")).await.unwrap();
            assert_eq!(saved().await, Some(PathBuf::from(&first)), "{is_loaded}");
            let second = relocate(&f, &first, Some("G")).await.unwrap();
            assert_eq!(saved().await, Some(PathBuf::from(&second)), "{is_loaded}");

            f.trash(&second).await;
            assert_eq!(saved().await, None, "{is_loaded}");
            assert!(f.state.blocked_urls.contains(ALIAS), "{is_loaded}");
            f.work("G/作品.cbz", "https://example.com/2", &["別"]);
            let restored = restore(&f.state, &f.items().await[0].id).await.unwrap();
            assert_ne!(restored, second);
            assert_eq!(saved().await, Some(PathBuf::from(&restored)), "{is_loaded}");
            drop(f);
            tokio::task::spawn_blocking(move || drop(shared)).await.unwrap();
        }
    }

    /// ファイルを移している間に、元の場所へ付けた評価も引き継ぐ。
    #[tokio::test]
    async fn records_made_while_relocating_follow_the_work() {
        for is_replaced in [false, true] {
            let f = Fixture::new().await;
            folder(&f, "F");
            let (work, target) = (f.work("作品.cbz", URL, &["移す"]), f.path("F/作品.cbz"));
            let trash_dir = f.insert_row("id", Kind::Work, &work, State::RelocatingOut).await;
            set_state(&f.state.db, "id", State::RelocatingOut, Some(target.clone()))
                .await
                .unwrap();
            move_to_trash(Path::new(&work), &trash_dir).unwrap();
            if is_replaced {
                f.work("作品.cbz", "https://example.com/2", &["別"]);
            }
            f.rate(&work, 5).await;

            settle_interrupted(&f.state).await.unwrap();
            let expected = if is_replaced { (Some(5), None) } else { (None, Some(5)) };
            assert_eq!((f.rating(&work).await, f.rating(&target).await), expected);
        }
    }

    #[tokio::test]
    async fn pages_in_the_trash_follow_a_relocated_work() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let work = work_by(&f, "作品.cbz", "", None);
        f.edit(&work, &["001.png"]).await.unwrap();
        let moved = relocate(&f, &work, Some("F")).await.unwrap();
        let items = f.items().await;
        assert_eq!((items.len(), items[0].kind), (1, Kind::Page));
        assert_eq!(items[0].original_path, moved);
        assert!(!items[0].waits_for_work);
        restore(&f.state, &items[0].id).await.unwrap();
        assert_eq!(contents(&moved), ["p0", "p1"]);
    }

    #[tokio::test]
    async fn relocating_never_overwrites() {
        for occupant in ["F/作品.cbz", "F/作品"] {
            let f = Fixture::new().await;
            folder(&f, "F");
            let other = work_by(&f, occupant, "https://example.com/2", None);
            f.rate(&other, 1).await;
            let work = work_by(&f, "作品.cbz", URL, None);
            f.rate(&work, 5).await;
            let moved = relocate(&f, &work, Some("F")).await.unwrap();
            assert_eq!(moved, f.path("F/作品 (2).cbz"));
            assert_eq!(contents(&other), ["p0", "p1"]);
            assert_eq!((f.rating(&other).await, f.rating(&moved).await), (Some(1), Some(5)));
        }
    }

    #[tokio::test]
    async fn relocating_to_the_same_folder_does_nothing() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let inside = work_by(&f, "F/別の階層/作品.cbz", URL, Some("作者"));
        let outside = work_by(&f, "どこか/作品.cbz", URL, Some("作者"));
        assert_eq!(relocate(&f, &inside, Some("F")).await.unwrap(), inside);
        assert_eq!(relocate(&f, &outside, None).await.unwrap(), outside);
        assert!(Path::new(&inside).is_file() && Path::new(&outside).is_file());
        assert!(f.rows().await.is_empty());
    }

    #[tokio::test]
    async fn a_work_leaves_a_folder() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let with_url = work_by(&f, "F/作者/一.cbz", URL, Some("作者"));
        let without = work_by(&f, "F/作者/二.cbz", "", Some("作者"));
        assert_eq!(
            relocate(&f, &with_url, None).await.unwrap(),
            f.path("example.com/作者/一.cbz")
        );
        assert!(f.dir.path().join("F").join("作者").exists());
        assert_eq!(relocate(&f, &without, None).await.unwrap(), f.path("作者/二.cbz"));
        assert!(!f.dir.path().join("F").join("作者").exists());
        assert!(f.dir.path().join("F").is_dir());
    }

    #[tokio::test]
    async fn a_broken_cbz_can_be_relocated() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let work = f.path("壊れた.cbz");
        std::fs::write(&work, b"not a zip").unwrap();
        let moved = relocate(&f, &work, Some("F")).await.unwrap();
        assert_eq!(moved, f.path("F/壊れた.cbz"));
        assert_eq!(std::fs::read(&moved).unwrap(), b"not a zip");
    }

    #[tokio::test]
    async fn relocating_is_refused() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let work = work_by(&f, "作品.cbz", URL, None);
        f.rate(&work, 5).await;
        let refused = relocate(&f, &work, Some("無い")).await.unwrap_err();
        assert!(matches!(refused, TrashOpError::NotFound(_)), "{refused:?}");
        let refused = relocate(&f, &f.path("無い.cbz"), Some("F")).await.unwrap_err();
        assert!(matches!(refused, TrashOpError::NotFound(_)), "{refused:?}");
        let refused = relocate_work(&f.state, "alice", &f.dir.path().join("F"), &work, None)
            .await
            .unwrap_err();
        assert!(matches!(refused, TrashOpError::BadRequest(_)), "{refused:?}");
        f.external_download(&work, "queued", None).await;
        let refused = relocate(&f, &work, Some("F")).await.unwrap_err();
        assert!(matches!(refused, TrashOpError::Conflict(_)), "{refused:?}");
        assert!(Path::new(&work).is_file());
        assert_eq!(f.rating(&work).await, Some(5));
        assert!(f.rows().await.is_empty());
    }

    #[tokio::test]
    async fn an_interrupted_relocation_is_settled() {
        for (state, place, taken, expected) in [
            (State::RelocatingOut, "original", false, "作品.cbz"),
            (State::RelocatingOut, "trash", false, "F/作品.cbz"),
            (State::RelocatingIn, "trash", false, "F/作品.cbz"),
            (State::RelocatingIn, "trash", true, "F/作品 (2).cbz"),
            (State::RelocatingIn, "target", false, "F/作品.cbz"),
        ] {
            let f = Fixture::new().await;
            folder(&f, "F");
            let (work, target) = (f.work("作品.cbz", URL, &["移す"]), f.path("F/作品.cbz"));
            f.write_history(ALIAS, &work).await;
            f.scan().await;
            f.rate(&record_key("id"), 5).await;
            let trash_dir = f.insert_row("id", Kind::Work, &work, state).await;
            set_state(&f.state.db, "id", state, Some(target.clone())).await.unwrap();
            let urls = ActiveModel {
                id: Set("id".to_string()),
                urls: Set(format!("[\"{URL}\",\"{ALIAS}\"]")),
                ..Default::default()
            };
            TrashEntity::update(urls).exec(&f.state.db).await.unwrap();
            if place != "original" {
                move_to_trash(Path::new(&work), &trash_dir).unwrap();
            }
            if place == "target" {
                restore_from_trash(&trash_dir, Path::new(&target)).unwrap();
            }
            if taken {
                f.work("F/作品.cbz", "https://example.com/2", &["別"]);
            }

            settle_interrupted(&f.state).await.unwrap();

            let label = format!("{state:?} {place} {taken}");
            let expected = f.path(expected);
            assert_eq!(contents(&expected), ["移す"], "{label}");
            assert_eq!(f.rating(&expected).await, Some(5), "{label}");
            assert_eq!(Path::new(&work).exists(), place == "original", "{label}");
            assert!(f.listed().await.contains(&expected), "{label}");
            assert_eq!(f.listed().await.contains(&work), place == "original", "{label}");
            assert_eq!(saved_as(&f, ALIAS).await, Some(expected), "{label}");
            f.assert_trash_is_empty().await;
        }
    }

    fn library(f: &Fixture) -> PathBuf {
        f.state
            .library_roots
            .resolve(&f.dir.path().display().to_string())
            .unwrap()
    }

    async fn rename(f: &Fixture, name: &str, new_name: &str) -> OpResult<String> {
        rename_folder(&f.state, &library(f), name, new_name, vec!["example.com".to_string()]).await
    }

    fn folders(f: &Fixture) -> Vec<String> {
        let mut names = fetchtrove::user_folder::list_folders(f.dir.path()).unwrap();
        names.sort();
        names
    }

    #[tokio::test]
    async fn a_renamed_folder_keeps_everything() {
        let f = Fixture::new().await;
        // `_`は`LIKE`のワイルドカード。名前の似たフォルダは変えない。
        folder(&f, "a_b");
        folder(&f, "a_b2");
        folder(&f, "axb");
        let work = work_by(&f, "a_b/作者/作品.cbz", URL, Some("作者"));
        let other = work_by(&f, "a_b2/作品.cbz", "https://example.com/2", None);
        let similar = work_by(&f, "axb/作品.cbz", "https://example.com/3", None);
        let trashed = work_by(&f, "a_b/捨てた.cbz", "https://example.com/4", None);
        let file = f.path("a_b/作者/作品.files/a.zip");
        f.external_download(&work, "done", Some(file)).await;
        for path in [&work, &other, &similar] {
            f.rate(path, 4).await;
            f.read_to(path, 2).await;
        }
        f.write_history(ALIAS, &work).await;
        f.scan().await;
        assert_eq!(saved_as(&f, ALIAS).await.as_deref(), Some(work.as_str()));
        f.trash(&trashed).await;

        assert_eq!(rename(&f, "a_b", "新しい").await.unwrap(), "新しい");
        let moved = f.path("新しい/作者/作品.cbz");
        assert_eq!(folders(&f), ["a_b2", "axb", "新しい"]);
        assert_eq!(contents(&moved), ["p0", "p1"]);
        assert_eq!((f.rating(&moved).await, f.read_page(&moved).await), (Some(4), Some(2)));
        assert_eq!((f.rating(&work).await, f.read_page(&work).await), (None, None));
        for path in [&other, &similar] {
            assert_eq!((f.rating(path).await, f.read_page(path).await), (Some(4), Some(2)));
        }
        let record = external::Entity::find().one(&f.state.db).await.unwrap().unwrap();
        assert_eq!(record.work_path, moved);
        assert_eq!(record.file_path, Some(f.path("新しい/作者/作品.files/a.zip")));
        let mut listed = f.listed().await;
        listed.sort();
        let mut expected = vec![moved.clone(), other, similar];
        expected.sort();
        assert_eq!(listed, expected, "「更新」しなくても一覧に出る");
        for url in [URL, ALIAS] {
            assert_eq!(saved_as(&f, url).await.as_deref(), Some(moved.as_str()));
        }
        // 改名する前に捨てた作品は、改名した後のフォルダに戻る。
        let restored = restore(&f.state, &f.items().await[0].id).await.unwrap();
        assert_eq!(restored, f.path("新しい/捨てた.cbz"));
        assert!(!f.dir.path().join("a_b").exists());

        // 元の名前にも戻せる。
        rename(&f, "新しい", "a_b").await.unwrap();
        assert_eq!(f.rating(&work).await, Some(4));
        assert!(f.listed().await.contains(&work));
        assert_eq!(saved_as(&f, ALIAS).await, Some(work));
    }

    #[tokio::test]
    async fn only_the_case_of_a_folder_name_can_be_changed() {
        let f = Fixture::new().await;
        folder(&f, "abc");
        let work = work_by(&f, "abc/作品.cbz", URL, None);
        f.rate(&work, 4).await;
        f.read_to(&work, 2).await;
        f.scan().await;
        assert_eq!(rename(&f, "abc", "ABC").await.unwrap(), "ABC");
        let moved = f.path("ABC/作品.cbz");
        assert_eq!(folders(&f), ["ABC"]);
        assert_eq!((f.rating(&moved).await, f.read_page(&moved).await), (Some(4), Some(2)));
        assert_eq!(f.listed().await, [moved]);
        assert_eq!(rename(&f, "ABC", "ABC").await.unwrap(), "ABC");
    }

    #[tokio::test]
    async fn renaming_is_refused() {
        let f = Fixture::new().await;
        folder(&f, "F");
        folder(&f, "G");
        std::fs::create_dir(f.dir.path().join("空")).unwrap();
        let work = work_by(&f, "F/作品.cbz", URL, None);
        for (name, new_name) in [("F", ""), ("F", "a/b"), ("F", ".."), ("F", "example.com")] {
            let result = rename(&f, name, new_name).await;
            assert!(
                matches!(result, Err(TrashOpError::BadRequest(_))),
                "{new_name}: {result:?}"
            );
        }
        for name in ["無い", "空", "..", "F/作品.cbz"] {
            let result = rename(&f, name, "H").await;
            assert!(matches!(result, Err(TrashOpError::NotFound(_))), "{name}: {result:?}");
        }
        for new_name in ["G", "空"] {
            let result = rename(&f, "F", new_name).await;
            assert!(
                matches!(result, Err(TrashOpError::Conflict(_))),
                "{new_name}: {result:?}"
            );
        }

        f.external_download(&work, "running", None).await;
        let result = rename(&f, "F", "H").await;
        assert!(matches!(result, Err(TrashOpError::Conflict(_))), "{result:?}");
        external::Entity::delete_many().exec(&f.state.db).await.unwrap();

        let task = crate::tasks::tests::task_saving_to("t", &library(&f).join("F").join("下").display().to_string());
        crate::tasks::create(&f.state.db, &f.user, task).await.unwrap();
        let result = rename(&f, "F", "H").await;
        assert!(matches!(result, Err(TrashOpError::Conflict(_))), "{result:?}");
        assert_eq!(folders(&f), ["F", "G"]);
        assert!(Path::new(&work).is_file());
        rename(&f, "G", "H").await.unwrap();
    }

    /// 許可ルートを改名すると、設定と食い違って開けなくなる。
    #[tokio::test]
    async fn a_folder_with_a_library_root_is_not_renamed() {
        let mut f = Fixture::new().await;
        folder(&f, "F");
        let inner = f.dir.path().join("F").join("中");
        std::fs::create_dir(&inner).unwrap();
        f.state.library_roots = Arc::new(LibraryRoots::new(&[f.dir.path(), &inner]));
        let result = rename(&f, "F", "G").await;
        assert!(matches!(result, Err(TrashOpError::BadRequest(_))), "{result:?}");
        assert_eq!(folders(&f), ["F"]);
    }

    /// 出力先の外にある作品も、履歴を引き継ぐ。
    #[tokio::test]
    async fn a_rename_reaches_the_history_of_other_output_dirs() {
        let f = Fixture::new().await;
        folder(&f, "F");
        let work = work_by(&f, "F/作品.cbz", "", None);
        let output = library(&f).join("tasks");
        std::fs::create_dir(&output).unwrap();
        f.write_history_in(&output, ALIAS, &work).await;
        let task = crate::tasks::tests::task_saving_to("t", &output.display().to_string());
        crate::tasks::create(&f.state.db, &f.user, task).await.unwrap();
        rename(&f, "F", "G").await.unwrap();
        let saved =
            tokio::task::spawn_blocking(move || BatchDownloader::try_new(output).unwrap().already_downloaded(ALIAS));
        assert_eq!(saved.await.unwrap(), Some(PathBuf::from(f.path("G/作品.cbz"))));
    }

    #[tokio::test]
    async fn an_interrupted_rename_is_settled() {
        for is_renamed in [false, true] {
            for is_restarted in [false, true] {
                let f = Fixture::new().await;
                folder(&f, "F");
                let (old, new) = (work_by(&f, "F/作品.cbz", URL, None), f.path("G/作品.cbz"));
                f.write_history(ALIAS, &old).await;
                f.rate(&old, 5).await;
                f.scan().await;
                let (from, to) = (library(&f).join("F"), library(&f).join("G"));
                folder_rename::record(&f.state.db, &from, &to).await.unwrap();
                if is_renamed {
                    std::fs::rename(&from, &to).unwrap();
                }
                let expected = if is_renamed { new } else { old };
                if is_restarted {
                    settle_interrupted(&f.state).await.unwrap();
                } else {
                    // 再起動しなくても、次の操作の前に揃える。
                    f.trash(&expected).await;
                    restore(&f.state, &f.items().await[0].id).await.unwrap();
                }
                let label = format!("{is_renamed} {is_restarted}");
                assert_eq!(f.rating(&expected).await, Some(5), "{label}");
                assert_eq!(f.listed().await, [expected.as_str()], "{label}");
                assert_eq!(saved_as(&f, ALIAS).await, Some(expected), "{label}");
                assert!(folder_rename::pending(&f.state.db).await.unwrap().is_empty(), "{label}");
            }
        }
    }
}
