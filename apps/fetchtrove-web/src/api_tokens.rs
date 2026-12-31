//! 外部から本APIを操作するためのアクセストークン(`api_tokens`テーブル)。
//! ユーザーが自分のアカウントに紐づくトークンを発行し、以後は
//! `Authorization: Bearer <token>` ヘッダーで`AuthUser`(auth.rs)として
//! 認証できる(そのユーザー自身と同じ権限になる。管理者が発行すれば
//! 管理者APIも叩ける)。
//!
//! `id`(非秘匿、一覧/削除の参照用)と`token`(秘匿、実際のBearer本体)を
//! 分けているのは、一覧画面が発行後にトークン本体を再表示せずに済む
//! ようにするため(発行直後の1回だけ見せ、以降は`id`だけで管理する)。
//!
//! DBには`token`列の生値ではなくSHA-256ハッシュを保存する
//! (`hash_token`)。セッショントークンと違い、APIトークンは長寿命かつ
//! ローテーションされない運用が想定されるため、DBファイルが漏れた際の
//! 影響を小さくする(生のトークン値がそのまま盗用されることはない)。
//! `find_user_id`側も同じハッシュで検索する。

use rand_core::{OsRng, RngCore};
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::{IntoActiveModel, QueryOrder};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::time::{SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "api_tokens")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        #[sea_orm(unique)]
        pub token: String,
        pub user_id: String,
        pub name: String,
        pub created_at: i64,
        pub last_used_at: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as ApiTokenEntity, Model as ApiTokenModel};

/// 一覧画面向けの表示用DTO。トークン本体(`token`)は含めない。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ApiToken {
    pub id: String,
    pub name: String,
    pub created_at: i64,
    pub last_used_at: Option<i64>,
}

impl From<ApiTokenModel> for ApiToken {
    fn from(m: ApiTokenModel) -> Self {
        Self {
            id: m.id,
            name: m.name,
            created_at: m.created_at,
            last_used_at: m.last_used_at,
        }
    }
}

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn generate_id() -> String {
    let mut rng = OsRng;
    format!("{:016x}{:016x}", rng.next_u64(), rng.next_u64())
}

fn generate_token() -> String {
    let mut rng = OsRng;
    format!(
        "{:016x}{:016x}{:016x}{:016x}",
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64(),
        rng.next_u64()
    )
}

fn hash_token(token: &str) -> String {
    let digest = Sha256::digest(token.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// 新しいトークンを発行する。戻り値のトークン本体はこの時しか取得できない
/// (DBにはハッシュしか残らないため)。
pub async fn create(db: &Db, user_id: &str, name: &str) -> Result<(ApiToken, String), DbErr> {
    let id = generate_id();
    let token = generate_token();
    let model = ApiTokenModel {
        id: id.clone(),
        token: hash_token(&token),
        user_id: user_id.to_string(),
        name: name.trim().to_string(),
        created_at: now_unix(),
        last_used_at: None,
    };
    model.clone().into_active_model().insert(db).await?;
    Ok((model.into(), token))
}

pub async fn list(db: &Db, user_id: &str) -> Result<Vec<ApiToken>, DbErr> {
    let rows = ApiTokenEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .order_by_desc(Column::CreatedAt)
        .all(db)
        .await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

/// 認証時に呼ぶ。有効なトークンなら所有者の`user_id`を返し、ついでに
/// `last_used_at`を更新する(失敗しても認証自体は成立させる)。
pub async fn find_user_id(db: &Db, token: &str) -> Result<Option<String>, DbErr> {
    let Some(row) = ApiTokenEntity::find()
        .filter(Column::Token.eq(hash_token(token)))
        .one(db)
        .await?
    else {
        return Ok(None);
    };
    let am = ActiveModel {
        id: Set(row.id.clone()),
        last_used_at: Set(Some(now_unix())),
        ..Default::default()
    };
    let _ = ApiTokenEntity::update(am).exec(db).await;
    Ok(Some(row.user_id))
}

/// `user_id`の所有物であることを確認してから削除する(他人のIDを
/// 推測されても削除できないようにするため)。
pub async fn delete(db: &Db, user_id: &str, id: &str) -> Result<bool, DbErr> {
    let result = ApiTokenEntity::delete_many()
        .filter(Column::Id.eq(id.to_string()))
        .filter(Column::UserId.eq(user_id.to_string()))
        .exec(db)
        .await?;
    Ok(result.rows_affected > 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn create_and_find_user_id_round_trip() {
        let db = memory_db().await;
        let user = users::create(&db, "alice", "pw", false).await.unwrap();
        let (created, token) = create(&db, &user.id, "自動化スクリプト").await.unwrap();

        assert_eq!(created.name, "自動化スクリプト");
        assert_eq!(find_user_id(&db, &token).await.unwrap(), Some(user.id));
        assert_eq!(find_user_id(&db, "no-such-token").await.unwrap(), None);
    }

    #[tokio::test]
    async fn find_user_id_updates_last_used_at() {
        let db = memory_db().await;
        let user = users::create(&db, "bob", "pw", false).await.unwrap();
        let (created, token) = create(&db, &user.id, "").await.unwrap();
        assert!(created.last_used_at.is_none());

        find_user_id(&db, &token).await.unwrap();

        let listed = list(&db, &user.id).await.unwrap();
        assert!(listed[0].last_used_at.is_some());
    }

    #[tokio::test]
    async fn list_is_scoped_per_user() {
        let db = memory_db().await;
        let alice = users::create(&db, "alice2", "pw", false).await.unwrap();
        let bob = users::create(&db, "bob2", "pw", false).await.unwrap();
        create(&db, &alice.id, "alice-token").await.unwrap();
        create(&db, &bob.id, "bob-token").await.unwrap();

        let alice_tokens = list(&db, &alice.id).await.unwrap();
        assert_eq!(alice_tokens.len(), 1);
        assert_eq!(alice_tokens[0].name, "alice-token");
    }

    #[tokio::test]
    async fn delete_only_removes_the_owners_token() {
        let db = memory_db().await;
        let alice = users::create(&db, "alice3", "pw", false).await.unwrap();
        let bob = users::create(&db, "bob3", "pw", false).await.unwrap();
        let (created, _token) = create(&db, &alice.id, "").await.unwrap();

        assert!(
            !delete(&db, &bob.id, &created.id).await.unwrap(),
            "他人のトークンは削除できない"
        );
        assert!(delete(&db, &alice.id, &created.id).await.unwrap());
        assert!(list(&db, &alice.id).await.unwrap().is_empty());
    }
}
