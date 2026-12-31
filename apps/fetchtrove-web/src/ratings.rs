//! 作品(cbzパス)ごとのレーティング(★1〜5、0は未評価)をユーザーごとに
//! 保持する(`ratings`テーブル)。一覧APIが数千件ぶんまとめて引くたびに
//! ファイルI/Oが発生すると遅いという事情は変わらないため、パスの正規化
//! (`fs::canonicalize`)はせず、フロントから渡されたパス文字列(=一覧APIが
//! 返したものと同一)をそのままキーに使う。
//!
//! `set`のupsertはSeaORMの`OnConflict`で表現する。これはPostgres/SQLiteでは
//! `ON CONFLICT ... DO UPDATE`、MySQLでは`ON DUPLICATE KEY UPDATE`に、
//! 接続先に応じて自動的に変換される(方言差を自前で書き分けなくて済む
//! のがSeaORM導入の主な狙い)。

use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "ratings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub path: String,
        pub rating: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as RatingEntity};

pub async fn all(db: &Db, user_id: &str) -> Result<HashMap<String, u8>, DbErr> {
    let rows = RatingEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|r| (r.path, r.rating as u8)).collect())
}

/// `rating` が0なら未評価として削除、それ以外は1〜5にクランプして保存する。
pub async fn set(db: &Db, user_id: &str, path: &str, rating: u8) -> Result<(), DbErr> {
    if rating == 0 {
        RatingEntity::delete_many()
            .filter(Column::UserId.eq(user_id.to_string()))
            .filter(Column::Path.eq(path.to_string()))
            .exec(db)
            .await?;
    } else {
        let clamped = rating.min(5) as i64;
        let am = ActiveModel {
            user_id: Set(user_id.to_string()),
            path: Set(path.to_string()),
            rating: Set(clamped),
        };
        RatingEntity::insert(am)
            .on_conflict(
                OnConflict::columns([Column::UserId, Column::Path])
                    .update_column(Column::Rating)
                    .to_owned(),
            )
            .exec(db)
            .await?;
    }
    Ok(())
}

/// `dir` 配下のパスのうち、`valid_paths`(直近のスキャン結果)に含まれない
/// ものを削除する。呼び出し側が把握しているのは`dir`配下のスキャン結果
/// だけなので、他のライブラリフォルダ配下の評価には触れない
/// (`starts_with`で対象外と判定したエントリはそのまま残す)。走査の後に
/// 保存された・ゴミ箱から復元された作品もあるため、実在すれば残す。
pub async fn prune_missing(db: &Db, user_id: &str, dir: &Path, valid_paths: &HashSet<String>) -> Result<(), DbErr> {
    let existing = all(db, user_id).await?;
    for path in existing.keys() {
        if Path::new(path).starts_with(dir) && !valid_paths.contains(path) && !Path::new(path).exists() {
            RatingEntity::delete_many()
                .filter(Column::UserId.eq(user_id.to_string()))
                .filter(Column::Path.eq(path.clone()))
                .exec(db)
                .await?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn prune_missing_removes_only_entries_under_the_scanned_dir() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "alice", "pw", false).await.unwrap();
        let dir_a = PathBuf::from("/library/a");

        set(&db, &user.id, "/library/a/gone.cbz", 5).await.unwrap();
        set(&db, &user.id, "/library/a/kept.cbz", 3).await.unwrap();
        set(&db, &user.id, "/library/b/untouched.cbz", 4).await.unwrap();

        let valid: HashSet<String> = ["/library/a/kept.cbz".to_string()].into_iter().collect();
        prune_missing(&db, &user.id, &dir_a, &valid).await.unwrap();

        let all_ratings = all(&db, &user.id).await.unwrap();
        assert_eq!(
            all_ratings.get("/library/a/gone.cbz"),
            None,
            "スキャン対象dir配下の消えたファイルは削除される"
        );
        assert_eq!(
            all_ratings.get("/library/a/kept.cbz"),
            Some(&3),
            "スキャン対象dir配下の現存ファイルは残る"
        );
        assert_eq!(
            all_ratings.get("/library/b/untouched.cbz"),
            Some(&4),
            "別のライブラリフォルダ配下の評価はスキャン対象外なので触れない"
        );
    }

    /// 走査の後に保存・復元された作品は、走査結果に無くても評価を残す。
    #[tokio::test]
    async fn prune_missing_keeps_the_rating_of_a_work_that_appeared_after_the_scan() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "carol", "pw", false).await.unwrap();
        let dir = tempfile::tempdir().unwrap();
        let work = dir.path().join("a.cbz");
        std::fs::write(&work, b"x").unwrap();
        let path = work.display().to_string();
        set(&db, &user.id, &path, 5).await.unwrap();
        prune_missing(&db, &user.id, dir.path(), &HashSet::new()).await.unwrap();
        assert_eq!(all(&db, &user.id).await.unwrap().get(&path), Some(&5));
    }

    #[tokio::test]
    async fn set_zero_removes_the_rating() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "bob", "pw", false).await.unwrap();
        set(&db, &user.id, "/x.cbz", 4).await.unwrap();
        set(&db, &user.id, "/x.cbz", 0).await.unwrap();
        assert_eq!(all(&db, &user.id).await.unwrap().get("/x.cbz"), None);
    }

    #[tokio::test]
    async fn set_overwrites_existing_rating_via_upsert() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "dave", "pw", false).await.unwrap();
        set(&db, &user.id, "/y.cbz", 2).await.unwrap();
        set(&db, &user.id, "/y.cbz", 5).await.unwrap();
        assert_eq!(
            all(&db, &user.id).await.unwrap().get("/y.cbz"),
            Some(&5),
            "同じキーへのsetは上書きされる(重複行にならない)"
        );
    }

    #[tokio::test]
    async fn ratings_are_scoped_per_user() {
        let db = memory_db().await;
        let alice = crate::users::create(&db, "alice2", "pw", false).await.unwrap();
        let bob = crate::users::create(&db, "bob2", "pw", false).await.unwrap();

        set(&db, &alice.id, "/shared.cbz", 5).await.unwrap();

        assert_eq!(
            all(&db, &bob.id).await.unwrap().get("/shared.cbz"),
            None,
            "他人の評価は見えない"
        );
        assert_eq!(all(&db, &alice.id).await.unwrap().get("/shared.cbz"), Some(&5));
    }
}
