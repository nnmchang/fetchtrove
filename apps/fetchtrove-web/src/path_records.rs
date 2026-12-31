//! 作品のパスに紐づく全ユーザーの記録(評価・閲覧設定と読書位置・外部リンクの
//! ダウンロード)を、作品の移動に合わせて付け替える。
//!
//! ゴミ箱にある間は、パスの代わりに項目ごとのキーに付け替えておく([`crate::trash`])。元の
//! パスのままだと、同じ名前で新しく保存された作品に引き継がれるため。

use std::path::{Path, PathBuf};

use sea_orm::entity::prelude::*;
use sea_orm::sea_query::Query;
use sea_orm::{ActiveValue::Set, IntoActiveModel, Statement, TransactionSession, TransactionTrait};

use crate::db::Db;
use crate::external_downloads::entity as external;
use crate::ratings::entity as ratings;
use crate::settings::{entity as settings, normalize_key};

/// `from`の記録をすべて`to`へ付け替える。`to`に既にある行は、同じユーザーのものなら置き換える。
/// `from`に記録が無ければ何も変えないので、途中で止まった後に繰り返してもよい。
pub async fn move_records<C: TransactionTrait>(db: &C, from: &str, to: &str) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    if from != to {
        let rated = Query::select()
            .column(ratings::Column::UserId)
            .from(ratings::Entity)
            .and_where(ratings::Column::Path.eq(from))
            .to_owned();
        ratings::Entity::delete_many()
            .filter(ratings::Column::Path.eq(to))
            .filter(ratings::Column::UserId.in_subquery(rated))
            .exec(&txn)
            .await?;
        ratings::Entity::update_many()
            .col_expr(ratings::Column::Path, Expr::value(to))
            .filter(ratings::Column::Path.eq(from))
            .exec(&txn)
            .await?;
        external::Entity::update_many()
            .col_expr(external::Column::WorkPath, Expr::value(to))
            .filter(external::Column::WorkPath.eq(from))
            .exec(&txn)
            .await?;
    }

    let (from, to) = (normalize_key(from), normalize_key(to));
    if from != to {
        let viewed = Query::select()
            .column(settings::Column::UserId)
            .from(settings::Entity)
            .and_where(settings::Column::Path.eq(from.as_str()))
            .to_owned();
        settings::Entity::delete_many()
            .filter(settings::Column::Path.eq(to.as_str()))
            .filter(settings::Column::UserId.in_subquery(viewed))
            .exec(&txn)
            .await?;
        settings::Entity::update_many()
            .col_expr(settings::Column::Path, Expr::value(to))
            .filter(settings::Column::Path.eq(from))
            .exec(&txn)
            .await?;
    }
    txn.commit().await
}

/// フォルダを`from`から`to`へ改名したことを、中の作品の記録と、ゴミ箱の項目の戻す場所に
/// 反映する。繰り返してもよい。
pub async fn move_folder_records(db: &Db, from: &Path, to: &Path) -> Result<(), DbErr> {
    // 中の作品のキー([`normalize_key`])の、フォルダまでの部分。改名した後なので、親から組み立てる。
    let key = |folder: &Path| -> PathBuf {
        let parent = folder.parent().unwrap_or(folder);
        Path::new(&normalize_key(&parent.to_string_lossy())).join(folder.file_name().unwrap_or_default())
    };
    let (from_key, to_key) = (key(from), key(to));
    let txn = db.begin().await?;
    for (table, column, from, to) in [
        ("ratings", "path", from, to),
        ("external_downloads", "work_path", from, to),
        ("external_downloads", "file_path", from, to),
        ("trash_items", "original_path", from, to),
        ("trash_items", "restore_path", from, to),
        ("viewer_settings", "path", &from_key, &to_key),
    ] {
        let (from, to) = (folder_prefix(from), folder_prefix(to));
        // SQLiteの`substr`は文字数で数える。`LIKE`は、名前の中の`_`などを特別扱いするので使わない。
        let length = from.chars().count() as i64;
        txn.execute_raw(Statement::from_sql_and_values(
            txn.get_database_backend(),
            format!(
                "UPDATE OR REPLACE {table} SET {column} = ? || substr({column}, ?) WHERE substr({column}, 1, ?) = ?"
            ),
            [to.into(), (length + 1).into(), length.into(), from.into()],
        ))
        .await?;
    }
    txn.commit().await
}

/// `folder`の中のパスに共通する、区切りまでの部分。
pub fn folder_prefix(folder: &Path) -> String {
    format!("{}{}", folder.display(), std::path::MAIN_SEPARATOR)
}

/// `path`の記録をすべて消す。
pub async fn delete_records<C: TransactionTrait>(db: &C, path: &str) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    ratings::Entity::delete_many()
        .filter(ratings::Column::Path.eq(path))
        .exec(&txn)
        .await?;
    settings::Entity::delete_many()
        .filter(settings::Column::Path.eq(normalize_key(path)))
        .exec(&txn)
        .await?;
    external::Entity::delete_many()
        .filter(external::Column::WorkPath.eq(path))
        .exec(&txn)
        .await?;
    txn.commit().await
}

/// 作品`work_path`の外部リンクから保存したファイルの記録を、フォルダ`from`の中から、同じ
/// 並びの`to`の中へ付け替える(付随するファイルのフォルダの名前が変わったとき用)。
pub async fn move_downloaded_files<C: ConnectionTrait>(
    db: &C,
    work_path: &str,
    from: &Path,
    to: &Path,
) -> Result<(), DbErr> {
    let rows = external::Entity::find()
        .filter(external::Column::WorkPath.eq(work_path))
        .all(db)
        .await?;
    for row in rows {
        let Some(file) = row.file_path.as_deref() else { continue };
        let Ok(relative) = Path::new(file).strip_prefix(from) else {
            continue;
        };
        let moved = to.join(relative).display().to_string();
        let mut row = row.into_active_model();
        row.file_path = Set(Some(moved));
        row.update(db).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::ViewerSettings;
    use crate::{ratings, settings};

    async fn read_to(db: &Db, user: &str, path: &str, page: i64) {
        let settings = ViewerSettings {
            last_read_page: Some(page),
            ..Default::default()
        };
        settings::set(db, user, path, settings).await.unwrap();
    }

    async fn page_of(db: &Db, user: &str, path: &str) -> Option<i64> {
        settings::get(db, user, path).await.unwrap()?.last_read_page
    }

    #[tokio::test]
    async fn records_move_for_every_user_and_replace_the_target() {
        let db = crate::db::test_db().await;
        let (from, to) = ("/library/a.cbz", "trash:1");
        let mut users = Vec::new();
        for (i, name) in ["alice", "bob"].into_iter().enumerate() {
            let user = crate::users::create(&db, name, "pw", false).await.unwrap().id;
            ratings::set(&db, &user, from, 4 + i as u8).await.unwrap();
            read_to(&db, &user, from, 10 + i as i64).await;
            ratings::set(&db, &user, to, 1).await.unwrap();
            read_to(&db, &user, to, 1).await;
            users.push(user);
        }

        // 2回目は移すものが無いだけで、移した記録は消えない。
        for _ in 0..2 {
            move_records(&db, from, to).await.unwrap();
            for (i, user) in users.iter().enumerate() {
                let rated = ratings::all(&db, user).await.unwrap();
                assert_eq!(rated.get(to), Some(&(4 + i as u8)));
                assert_eq!(rated.len(), 1, "元のパスには残らない");
                assert_eq!(page_of(&db, user, to).await, Some(10 + i as i64));
                assert_eq!(page_of(&db, user, from).await, None);
            }
        }

        move_records(&db, to, to).await.unwrap();
        assert_eq!(page_of(&db, &users[0], to).await, Some(10), "同じパスなら変えない");

        delete_records(&db, to).await.unwrap();
        for user in &users {
            assert!(ratings::all(&db, user).await.unwrap().is_empty());
            assert_eq!(page_of(&db, user, to).await, None);
        }
    }

    /// 閲覧設定は正規化したパスで保存される。作品を移した後(パスに実体が無い)でも、同じ
    /// 記録を見つけられる。
    #[cfg(unix)]
    #[tokio::test]
    async fn viewer_settings_are_found_after_the_file_is_gone() {
        let db = crate::db::test_db().await;
        let user = crate::users::create(&db, "alice", "pw", false).await.unwrap().id;
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("real")).unwrap();
        std::os::unix::fs::symlink(dir.path().join("real"), dir.path().join("link")).unwrap();
        let work = dir.path().join("link/a.cbz");
        std::fs::write(&work, b"x").unwrap();
        let path = work.display().to_string();
        read_to(&db, &user, &path, 7).await;

        std::fs::remove_file(&work).unwrap();
        move_records(&db, &path, "trash:1").await.unwrap();
        assert_eq!(page_of(&db, &user, "trash:1").await, Some(7));
    }
}
