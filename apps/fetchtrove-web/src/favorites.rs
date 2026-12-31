//! 作品一覧画面の検索条件(フォルダ・タイトル/タグ絞り込み・並び替え)を
//! 「お気に入り」として名前付きで保存する(`favorites`テーブル、ユーザーごと)。

use sea_orm::QueryOrder;
use sea_orm::entity::prelude::*;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "favorites")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub user_id: String,
        pub name: String,
        pub dir: String,
        pub title_query: String,
        /// SQLiteに配列型は無いため、JSON文字列として保持する。
        pub tag_filters: String,
        pub sort_key: String,
        pub sort_order: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as FavoriteEntity, Model as FavoriteModel};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SearchFavorite {
    pub id: String,
    pub name: String,
    pub dir: String,
    pub title_query: String,
    pub tag_filters: Vec<String>,
    pub sort_key: String,
    pub sort_order: String,
    pub created_at: i64,
}

impl From<FavoriteModel> for SearchFavorite {
    fn from(m: FavoriteModel) -> Self {
        SearchFavorite {
            id: m.id,
            name: m.name,
            dir: m.dir,
            title_query: m.title_query,
            tag_filters: serde_json::from_str(&m.tag_filters).unwrap_or_default(),
            sort_key: m.sort_key,
            sort_order: m.sort_order,
            created_at: m.created_at,
        }
    }
}

static ID_COUNTER: AtomicU64 = AtomicU64::new(0);

fn generate_id() -> String {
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

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

pub async fn list(db: &Db, user_id: &str) -> Result<Vec<SearchFavorite>, DbErr> {
    let rows = FavoriteEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .order_by_asc(Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

#[allow(clippy::too_many_arguments)]
pub async fn create(
    db: &Db,
    user_id: &str,
    name: String,
    dir: String,
    title_query: String,
    tag_filters: Vec<String>,
    sort_key: String,
    sort_order: String,
) -> Result<SearchFavorite, DbErr> {
    let model = FavoriteModel {
        id: generate_id(),
        user_id: user_id.to_string(),
        name,
        dir,
        title_query,
        tag_filters: serde_json::to_string(&tag_filters).unwrap_or_else(|_| "[]".to_string()),
        sort_key,
        sort_order,
        created_at: now_unix(),
    };
    let am: ActiveModel = model.clone().into();
    am.insert(db).await?;
    let fav: SearchFavorite = model.into();
    Ok(SearchFavorite { tag_filters, ..fav })
}

/// 旧グローバルJSON(`library-favorites.json`)からの一括移行専用。
/// `create`と違いIDや`created_at`を生成し直さず、渡された値をそのまま使う。
pub async fn restore(db: &Db, user_id: &str, fav: &SearchFavorite) -> Result<(), DbErr> {
    let model = FavoriteModel {
        id: fav.id.clone(),
        user_id: user_id.to_string(),
        name: fav.name.clone(),
        dir: fav.dir.clone(),
        title_query: fav.title_query.clone(),
        tag_filters: serde_json::to_string(&fav.tag_filters).unwrap_or_else(|_| "[]".to_string()),
        sort_key: fav.sort_key.clone(),
        sort_order: fav.sort_order.clone(),
        created_at: fav.created_at,
    };
    let am: ActiveModel = model.into();
    am.insert(db).await?;
    Ok(())
}

/// 名前だけを付け直す。他人のもの・存在しないIDなら`None`。
pub async fn rename(db: &Db, user_id: &str, id: &str, name: String) -> Result<Option<SearchFavorite>, DbErr> {
    let Some(row) = FavoriteEntity::find_by_id(id.to_string())
        .filter(Column::UserId.eq(user_id.to_string()))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let mut am: ActiveModel = row.into();
    am.name = sea_orm::Set(name);
    Ok(Some(am.update(db).await?.into()))
}

pub async fn delete(db: &Db, user_id: &str, id: &str) -> Result<bool, DbErr> {
    let result = FavoriteEntity::delete_many()
        .filter(Column::UserId.eq(user_id.to_string()))
        .filter(Column::Id.eq(id.to_string()))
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
    async fn create_round_trips_tag_filters_and_scopes_per_user() {
        let db = memory_db().await;
        let alice = crate::users::create(&db, "alice", "pw", false).await.unwrap();
        let bob = crate::users::create(&db, "bob", "pw", false).await.unwrap();

        let fav = create(
            &db,
            &alice.id,
            "お気に入り1".to_string(),
            "output".to_string(),
            "".to_string(),
            vec!["FGO".to_string(), "ブルアカ".to_string()],
            "title".to_string(),
            "asc".to_string(),
        )
        .await
        .unwrap();

        let alice_favs = list(&db, &alice.id).await.unwrap();
        assert_eq!(alice_favs.len(), 1);
        assert_eq!(
            alice_favs[0].tag_filters,
            vec!["FGO".to_string(), "ブルアカ".to_string()]
        );
        assert!(
            list(&db, &bob.id).await.unwrap().is_empty(),
            "他人のお気に入りは見えない"
        );

        assert!(
            rename(&db, &bob.id, &fav.id, "横取り".to_string())
                .await
                .unwrap()
                .is_none(),
            "他人のお気に入りは名前を変えられない"
        );
        let renamed = rename(&db, &alice.id, &fav.id, "新しい名前".to_string())
            .await
            .unwrap()
            .unwrap();
        assert_eq!(renamed.name, "新しい名前");
        assert_eq!(renamed.tag_filters, fav.tag_filters);
        assert_eq!(list(&db, &alice.id).await.unwrap()[0].name, "新しい名前");

        assert!(delete(&db, &alice.id, &fav.id).await.unwrap());
        assert!(list(&db, &alice.id).await.unwrap().is_empty());
    }
}
