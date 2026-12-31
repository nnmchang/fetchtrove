//! 404等で恒久的に失敗するURLを、ユーザーごとに「除外」登録する
//! (`excluded_urls`テーブル)。除外はタスクをまたいでURL単位でグローバルに
//! 効く(どのタスクから実行されても同じURLはスキップされる)ため、
//! `favorites`のような名前付きレコードではなく、`ratings`と同様の
//! 複合主キー`(user_id, url)`にしている。主用途はタスク実行前に
//! `HashSet<String>`へまとめて読み込み、ワーカー(`worker.rs`)へ渡す
//! 集合演算のため。

use sea_orm::ActiveValue::Set;
use sea_orm::QueryOrder;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "excluded_urls")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub url: String,
        pub reason: Option<String>,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as ExcludedUrlEntity, Model as ExcludedUrlModel};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ExcludedUrl {
    pub url: String,
    pub reason: Option<String>,
    pub created_at: i64,
}

impl From<ExcludedUrlModel> for ExcludedUrl {
    fn from(m: ExcludedUrlModel) -> Self {
        ExcludedUrl {
            url: m.url,
            reason: m.reason,
            created_at: m.created_at,
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// 除外URLの一覧(UI: TasksPageの「除外したURL」パネル用)。作成日時の新しい順。
pub async fn list(db: &Db, user_id: &str) -> Result<Vec<ExcludedUrl>, DbErr> {
    let rows = ExcludedUrlEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .order_by_desc(Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// タスク実行前に読み込む、除外URLの集合(`worker.rs`の`Command::RunTask`へ
/// 渡す用)。ワーカースレッドはTokio外の同期スレッドのため、事前にここで
/// 取得しておく必要がある。
pub async fn all_urls(db: &Db, user_id: &str) -> Result<HashSet<String>, DbErr> {
    let rows = ExcludedUrlEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .all(db)
        .await?;
    Ok(rows.into_iter().map(|m| m.url).collect())
}

/// URLを除外登録する。既に除外済みなら`reason`だけ更新する(冪等)。
pub async fn exclude(db: &Db, user_id: &str, url: &str, reason: Option<String>) -> Result<ExcludedUrl, DbErr> {
    let created_at = now_unix();
    let am = ActiveModel {
        user_id: Set(user_id.to_string()),
        url: Set(url.to_string()),
        reason: Set(reason.clone()),
        created_at: Set(created_at),
    };
    ExcludedUrlEntity::insert(am)
        .on_conflict(
            OnConflict::columns([Column::UserId, Column::Url])
                .update_column(Column::Reason)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(ExcludedUrl {
        url: url.to_string(),
        reason,
        created_at,
    })
}

/// 除外を解除する。解除できた(=登録されていた)なら`true`。
pub async fn unexclude(db: &Db, user_id: &str, url: &str) -> Result<bool, DbErr> {
    let result = ExcludedUrlEntity::delete_many()
        .filter(Column::UserId.eq(user_id.to_string()))
        .filter(Column::Url.eq(url.to_string()))
        .exec(db)
        .await?;
    Ok(result.rows_affected > 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn exclude_upserts_and_all_urls_round_trips() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "alice", "pw", false).await.unwrap();

        exclude(&db, &user.id, "https://example.com/a", Some("404".to_string()))
            .await
            .unwrap();
        exclude(&db, &user.id, "https://example.com/a", Some("重複".to_string()))
            .await
            .unwrap();

        let urls = all_urls(&db, &user.id).await.unwrap();
        assert_eq!(urls.len(), 1, "同じURLへのexcludeは重複行にならない");
        assert!(urls.contains("https://example.com/a"));

        let listed = list(&db, &user.id).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].reason.as_deref(), Some("重複"), "reasonは上書きされる");
    }

    #[tokio::test]
    async fn unexclude_removes_the_entry() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "bob", "pw", false).await.unwrap();

        exclude(&db, &user.id, "https://example.com/b", None).await.unwrap();
        assert!(unexclude(&db, &user.id, "https://example.com/b").await.unwrap());
        assert!(all_urls(&db, &user.id).await.unwrap().is_empty());
        assert!(
            !unexclude(&db, &user.id, "https://example.com/b").await.unwrap(),
            "既に無いURLの解除はfalse"
        );
    }

    #[tokio::test]
    async fn excluded_urls_are_scoped_per_user() {
        let db = memory_db().await;
        let alice = crate::users::create(&db, "alice2", "pw", false).await.unwrap();
        let bob = crate::users::create(&db, "bob2", "pw", false).await.unwrap();

        exclude(&db, &alice.id, "https://example.com/shared", None)
            .await
            .unwrap();

        assert!(
            all_urls(&db, &bob.id).await.unwrap().is_empty(),
            "他人の除外URLは見えない"
        );
        assert_eq!(all_urls(&db, &alice.id).await.unwrap().len(), 1);
    }
}
