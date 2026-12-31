//! ユーザーが作ったフォルダの改名。
//!
//! 中の作品を1件ずつ移さずに、フォルダごと1回で改名し、作品のパスに紐づく記録(評価などの
//! 記録・ゴミ箱の項目の戻す場所・ダウンロード履歴・索引)をまとめて直す。改名する前に台帳
//! (`folder_renames`テーブル)へ書き、すべて直してから消す。途中で止まれば、次の起動時か次の
//! ゴミ箱の操作の前に[`settle_all`]が続きを行う。

use fetchtrove::download::rename_folder_in_history;
use fetchtrove::folder_use::Renaming;
use fetchtrove::user_folder::{plan_rename, rename_folder as rename_on_disk};

use super::*;

mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "folder_renames")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub from_path: String,
        pub to_path: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{Entity as RenameEntity, Model as Rename};

/// ライブラリ`dir`の直下のフォルダ`name`を`new_name`に改名し、ディスク上の名前を返す。
/// `site_hosts`は[`fetchtrove::user_folder::create_folder`]と同じ。
pub async fn rename_folder(
    state: &AppState,
    dir: &Path,
    name: &str,
    new_name: &str,
    site_hosts: Vec<String>,
) -> OpResult<String> {
    let (dir, name, new_name) = (dir.to_path_buf(), name.to_string(), new_name.to_string());
    run(state, async move |state| {
        let planned = {
            let name = name.clone();
            tokio::task::spawn_blocking(move || plan_rename(&dir, &name, &new_name, &site_hosts)).await?
        };
        let (from, to) = planned?;
        if from == to {
            return Ok(name);
        }
        ensure_renamable(&state, &from, &to).await?;
        let _renaming = begin(&from)?;
        // ダウンロードは今も始まりうるので、改名のなるべく直前に確かめる。
        if external_downloads::has_active_in(&state.db, &from).await? {
            return Err(TrashOpError::Conflict(
                "中の作品の外部リンクをダウンロード中です。終わってから名前を変えてください".to_string(),
            ));
        }

        let row = record(&state.db, &from, &to).await?;
        let renamed = {
            let (from, to) = (from.clone(), to.clone());
            tokio::task::spawn_blocking(move || rename_on_disk(&from, &to)).await?
        };
        if let Err(e) = renamed {
            forget(&state.db, &row).await?;
            return Err(e.into());
        }
        let to = on_disk(&to).await?.unwrap_or(to);
        finish(&state, &row, &to).await?;
        Ok(to.file_name().unwrap_or_default().to_string_lossy().into_owned())
    })
    .await
}

/// 改名すると困るフォルダを断る。
async fn ensure_renamable(state: &AppState, from: &Path, to: &Path) -> OpResult<()> {
    if state.library_roots.roots().iter().any(|root| root.starts_with(from)) {
        return Err(TrashOpError::BadRequest(
            "ライブラリとして登録されているフォルダの名前は変えられません".to_string(),
        ));
    }
    if output_dirs(state).await?.iter().any(|output| output.starts_with(from)) {
        return Err(TrashOpError::Conflict(
            "タスクの保存先になっているため、名前を変えられません。先にタスクの保存先を変えてください".to_string(),
        ));
    }
    let is_unsettled = |row: &Rename| {
        [&row.from_path, &row.to_path]
            .iter()
            .any(|path| [from, to].contains(&Path::new(path)))
    };
    if pending(&state.db).await?.iter().any(is_unsettled) {
        return Err(TrashOpError::Conflict(
            "前の名前の変更が途中で止まったままです。サーバーのログを確認してください".to_string(),
        ));
    }
    Ok(())
}

fn begin(folder: &Path) -> OpResult<Renaming> {
    Renaming::begin(folder)
        .ok_or_else(|| TrashOpError::Conflict("中へ作品を保存しています。終わってから名前を変えてください".to_string()))
}

/// これから改名することを台帳に書く。
pub(super) async fn record(db: &Db, from: &Path, to: &Path) -> Result<Rename, DbErr> {
    let row = Rename {
        id: crate::tasks::generate_id(),
        from_path: from.display().to_string(),
        to_path: to.display().to_string(),
    };
    RenameEntity::insert(row.clone().into_active_model().reset_all())
        .exec(db)
        .await?;
    Ok(row)
}

/// 終わっていない改名。
pub(super) async fn pending(db: &Db) -> Result<Vec<Rename>, DbErr> {
    RenameEntity::find().all(db).await
}

async fn forget(db: &Db, row: &Rename) -> Result<(), DbErr> {
    RenameEntity::delete_by_id(row.id.as_str()).exec(db).await.map(drop)
}

/// フォルダ`path`の、ディスク上の名前でのパス。無ければ`None`。
async fn on_disk(path: &Path) -> OpResult<Option<PathBuf>> {
    let path = path.to_path_buf();
    Ok(tokio::task::spawn_blocking(move || {
        let canonical = std::fs::canonicalize(&path).ok()?;
        Some(path.with_file_name(canonical.file_name()?))
    })
    .await?)
}

/// 途中で止まった改名を、完了か取り消しに揃える。片付けられないものは残して続ける。
pub(super) async fn settle_all(state: &AppState) -> OpResult<()> {
    for row in pending(&state.db).await? {
        if let Err(e) = settle_rename(state, &row).await {
            log(&format!(
                "警告: 途中で止まったフォルダの名前の変更を片付けられませんでした({} → {}): {e}",
                row.from_path, row.to_path
            ));
        }
    }
    Ok(())
}

async fn settle_rename(state: &AppState, row: &Rename) -> OpResult<()> {
    let from = Path::new(&row.from_path);
    let _renaming = begin(from)?;
    match on_disk(Path::new(&row.to_path)).await? {
        // 大文字と小文字などの違いだけなら、改名する前でも新しい名前で見つかる。
        Some(to) if to != from => finish(state, row, &to).await,
        Some(_) => Ok(forget(&state.db, row).await?),
        None if on_disk(from).await?.is_some() => Ok(forget(&state.db, row).await?),
        None => Err(TrashOpError::NotFound("フォルダが見つかりません".to_string())),
    }
}

/// フォルダを`to`へ改名し終えた後の処理。途中で止まれば、最初からやり直してよい。
async fn finish(state: &AppState, row: &Rename, to: &Path) -> OpResult<()> {
    let from = PathBuf::from(&row.from_path);
    path_records::move_folder_records(&state.db, &from, to).await?;

    let root = state.library_roots.root_of(&from).map(Path::to_path_buf);
    let outputs = output_dirs(state).await?;
    let (registry, to) = (state.downloader_registry.clone(), to.to_path_buf());
    let is_history_fixed = tokio::task::spawn_blocking(move || {
        let fixed = root.map_or(Ok(()), |root| rename_folder_in_history(&from, &to, &root, &outputs));
        for downloader in registry.loaded() {
            let mut downloader = downloader.lock().unwrap_or_else(PoisonError::into_inner);
            downloader.rename_known(&from, &to);
        }
        // 索引は次の「更新」でも直る。
        if let Err(e) = library::rename_indexed_folder(&from, &to) {
            log(&format!(
                "警告: 名前を変えたフォルダを索引に反映できませんでした({}): {e:#}",
                to.display()
            ));
        }
        if let Err(e) = &fixed {
            log(&format!(
                "警告: 名前を変えたフォルダのダウンロード履歴を直せませんでした。後でやり直します({}): {e:#}",
                to.display()
            ));
        }
        fixed.is_ok()
    })
    .await?;
    // 履歴が古いままだと作品を取り直してしまうため、直せるまで台帳に残す。
    if is_history_fixed {
        forget(&state.db, row).await?;
    }
    Ok(())
}
