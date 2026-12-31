//! アカウント作成用の使い捨てURL(`invite_tokens`テーブル)。
//!
//! 自己登録が無いこのアプリで新しいアカウントを作る唯一の手段が
//! 「管理者がユーザー名/パスワードを直接入力して作る」だけだと、
//! 初回起動時(まだ管理者がいない)にアカウントを作りようがない。
//! そこで「トークンを知っていればID/パスワードを自分で設定して
//! アカウントを作成できるURL」を用意し、初回起動時の管理者作成と、
//! 管理者が他ユーザーを招待する場合の両方で使う。
//!
//! トークンの値自体がlookup用の乱数(256bit)である点は`session.rs`と同じ
//! (署名/暗号化は不要、改ざんされても該当行が見つからず404になるだけ)。
//! 使用後は行ごと削除することで単回使用を保証する。

use rand_core::{OsRng, RngCore};
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "invite_tokens")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub token: String,
        pub is_admin: bool,
        pub created_at: i64,
        pub expires_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as InviteTokenEntity, Model as InviteTokenModel};

/// 使い捨てURLの有効期限。切れても本人が困るだけ(管理者に再発行を頼む)
/// なので、bootstrap用/招待用で分けず1つの定数にしている。
const INVITE_TTL_SECS: i64 = 24 * 60 * 60;

fn now_unix() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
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

pub async fn create(db: &Db, is_admin: bool) -> Result<String, DbErr> {
    let token = generate_token();
    let now = now_unix();
    let am = ActiveModel {
        token: Set(token.clone()),
        is_admin: Set(is_admin),
        created_at: Set(now),
        expires_at: Set(now + INVITE_TTL_SECS),
    };
    am.insert(db).await?;
    Ok(token)
}

/// トークンが存在し、有効期限内なら`Model`を返す。期限切れの行は
/// ついでに削除する(`session::touch`と同じ後始末の方針)。
pub async fn find_valid(db: &Db, token: &str) -> Result<Option<InviteTokenModel>, DbErr> {
    let Some(row) = InviteTokenEntity::find_by_id(token.to_string()).one(db).await? else {
        return Ok(None);
    };
    if row.expires_at < now_unix() {
        InviteTokenEntity::delete_by_id(token.to_string()).exec(db).await?;
        return Ok(None);
    }
    Ok(Some(row))
}

/// 有効期限内のトークン一覧(管理者向けの「発行済み招待URL」表示、および
/// bootstrap時に既存の有効な管理者作成URLを使い回すための問い合わせに使う)。
pub async fn list_valid(db: &Db) -> Result<Vec<InviteTokenModel>, DbErr> {
    let rows = InviteTokenEntity::find()
        .filter(Column::ExpiresAt.gte(now_unix()))
        .all(db)
        .await?;
    Ok(rows)
}

pub async fn delete(db: &Db, token: &str) -> Result<(), DbErr> {
    InviteTokenEntity::delete_by_id(token.to_string()).exec(db).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn create_and_find_valid_round_trip() {
        let db = memory_db().await;
        let token = create(&db, true).await.unwrap();

        let found = find_valid(&db, &token).await.unwrap().unwrap();
        assert!(found.is_admin);

        assert!(find_valid(&db, "no-such-token").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn expired_token_is_rejected_and_cleaned_up() {
        let db = memory_db().await;
        let token = generate_token();
        let am = ActiveModel {
            token: Set(token.clone()),
            is_admin: Set(false),
            created_at: Set(now_unix() - 1000),
            expires_at: Set(now_unix() - 1), // 既に期限切れ
        };
        am.insert(&db).await.unwrap();

        assert!(find_valid(&db, &token).await.unwrap().is_none());
        let remaining = InviteTokenEntity::find_by_id(token).count(&db).await.unwrap();
        assert_eq!(remaining, 0, "期限切れトークンはfind_valid時に削除される");
    }

    #[tokio::test]
    async fn delete_makes_token_single_use() {
        let db = memory_db().await;
        let token = create(&db, false).await.unwrap();

        delete(&db, &token).await.unwrap();

        assert!(find_valid(&db, &token).await.unwrap().is_none());
    }

    #[tokio::test]
    async fn list_valid_excludes_expired() {
        let db = memory_db().await;
        let valid = create(&db, false).await.unwrap();
        let expired_token = generate_token();
        let am = ActiveModel {
            token: Set(expired_token.clone()),
            is_admin: Set(false),
            created_at: Set(now_unix() - 1000),
            expires_at: Set(now_unix() - 1),
        };
        am.insert(&db).await.unwrap();

        let listed = list_valid(&db).await.unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].token, valid);
    }
}
