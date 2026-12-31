//! ログインセッション(`sessions`テーブル)。トークンの値自体がサーバー側
//! lookup用の乱数(256bit)なので、署名/暗号化はしていない
//! (改ざんされても該当セッションが見つからず401になるだけ)。
//! DBに永続化しているため、サーバーを再起動してもログイン状態は保持される。

use rand_core::{OsRng, RngCore};
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use std::time::{SystemTime, UNIX_EPOCH};

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "sessions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub token: String,
        pub user_id: String,
        pub expires_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as SessionEntity};

const SESSION_TTL_SECS: i64 = 30 * 24 * 60 * 60; // 30日、アクセスのたびに延長(スライディング)
/// 残りTTLがこの値を下回った場合だけ、実際に`expires_at`のUPDATEを発行する。
/// `AuthUser`は認証が要るほぼ全リクエストで`touch`を呼ぶため(仮想スクロール
/// 中は1画面で数十〜数百リクエスト)、毎回書き込むとSQLiteへの書き込みが
/// スクロールのたびに殺到する。スライディング延長の意図(長期間アクセスが
/// 無ければ期限切れにする)を保ったまま、実際の書き込み頻度をこの間隔まで
/// 落とす(最悪でも本来の期限よりこの分だけ早く切れるだけで、安全側に倒れる)。
const TOUCH_WRITE_INTERVAL_SECS: i64 = 24 * 60 * 60;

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

async fn create_with_ttl(db: &Db, user_id: &str, ttl_secs: i64) -> Result<String, DbErr> {
    let token = generate_token();
    let am = ActiveModel {
        token: Set(token.clone()),
        user_id: Set(user_id.to_string()),
        expires_at: Set(now_unix() + ttl_secs),
    };
    am.insert(db).await?;
    Ok(token)
}

pub async fn create(db: &Db, user_id: &str) -> Result<String, DbErr> {
    create_with_ttl(db, user_id, SESSION_TTL_SECS).await
}

async fn touch_with_ttl(db: &Db, token: &str, ttl_secs: i64) -> Result<Option<String>, DbErr> {
    touch_with_ttl_and_write_interval(db, token, ttl_secs, TOUCH_WRITE_INTERVAL_SECS).await
}

async fn touch_with_ttl_and_write_interval(
    db: &Db,
    token: &str,
    ttl_secs: i64,
    write_interval_secs: i64,
) -> Result<Option<String>, DbErr> {
    let Some(row) = SessionEntity::find_by_id(token.to_string()).one(db).await? else {
        return Ok(None);
    };
    let now = now_unix();
    if row.expires_at < now {
        SessionEntity::delete_by_id(token.to_string()).exec(db).await?;
        return Ok(None);
    }

    // 直近`write_interval_secs`以内に既に延長済み(=残りTTLがまだ十分ある)
    // なら、UPDATEは発行せず読み取りだけで返す。
    let already_extended_recently = row.expires_at - now > ttl_secs - write_interval_secs;
    if !already_extended_recently {
        let mut am = ActiveModel {
            token: Set(token.to_string()),
            ..Default::default()
        };
        am.expires_at = Set(now + ttl_secs);
        SessionEntity::update(am).exec(db).await?;
    }
    Ok(Some(row.user_id))
}

/// トークンを検証し、有効なら有効期限をスライディングで延長して`user_id`を
/// 返す。期限切れ/未知のトークンは`None`(期限切れの行はついでに削除する)。
pub async fn touch(db: &Db, token: &str) -> Result<Option<String>, DbErr> {
    touch_with_ttl(db, token, SESSION_TTL_SECS).await
}

pub async fn invalidate(db: &Db, token: &str) -> Result<(), DbErr> {
    SessionEntity::delete_by_id(token.to_string()).exec(db).await?;
    Ok(())
}

pub async fn invalidate_all_for_user(db: &Db, user_id: &str) -> Result<(), DbErr> {
    SessionEntity::delete_many()
        .filter(Column::UserId.eq(user_id.to_string()))
        .exec(db)
        .await?;
    Ok(())
}

pub async fn invalidate_all_for_user_except(db: &Db, user_id: &str, keep_token: &str) -> Result<(), DbErr> {
    SessionEntity::delete_many()
        .filter(Column::UserId.eq(user_id.to_string()))
        .filter(Column::Token.ne(keep_token.to_string()))
        .exec(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::users;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn create_and_touch_round_trip() {
        let db = memory_db().await;
        let user = users::create(&db, "alice", "pw", false).await.unwrap();
        let token = create(&db, &user.id).await.unwrap();
        assert_eq!(touch(&db, &token).await.unwrap(), Some(user.id));
        assert_eq!(touch(&db, "no-such-token").await.unwrap(), None);
    }

    #[tokio::test]
    async fn touch_skips_the_write_when_recently_extended() {
        let db = memory_db().await;
        let user = users::create(&db, "dana", "pw", false).await.unwrap();
        let token = create_with_ttl(&db, &user.id, 1000).await.unwrap();
        let before = SessionEntity::find_by_id(token.clone())
            .one(&db)
            .await
            .unwrap()
            .unwrap();

        // 残りTTL(1000)が閾値(1000-100=900)を上回っているため、UPDATEを
        // 発行しないはず。書き込みが本当に起きていなければ、DB上の
        // `expires_at`はビット単位で不変(タイマー精度による誤差すら
        // 生じない)。
        let user_id = touch_with_ttl_and_write_interval(&db, &token, 1000, 100).await.unwrap();
        assert_eq!(user_id, Some(user.id));
        let after = SessionEntity::find_by_id(token).one(&db).await.unwrap().unwrap();
        assert_eq!(
            before.expires_at, after.expires_at,
            "残りTTLが十分ある間はUPDATEを発行しない"
        );
    }

    #[tokio::test]
    async fn touch_extends_when_remaining_ttl_drops_below_the_write_interval() {
        let db = memory_db().await;
        let user = users::create(&db, "erin", "pw", false).await.unwrap();
        // 短いTTL(10)で作成 = 残りTTLが少ない状態を再現する。
        let token = create_with_ttl(&db, &user.id, 10).await.unwrap();
        let before = SessionEntity::find_by_id(token.clone())
            .one(&db)
            .await
            .unwrap()
            .unwrap();

        // 残りTTL(10)が閾値(1000-500=500)を下回るため、UPDATEが発行され
        // `expires_at`が新しいTTL(1000)基準まで伸びるはず。
        let user_id = touch_with_ttl_and_write_interval(&db, &token, 1000, 500).await.unwrap();
        assert_eq!(user_id, Some(user.id));
        let after = SessionEntity::find_by_id(token).one(&db).await.unwrap().unwrap();
        assert!(
            after.expires_at > before.expires_at,
            "残りTTLが乏しければ実際に延長される"
        );
        assert!(
            after.expires_at - now_unix() > 500,
            "延長後の残りTTLは新しいTTL(1000)基準に近いはず"
        );
    }

    #[tokio::test]
    async fn expired_session_is_rejected_and_cleaned_up() {
        let db = memory_db().await;
        let user = users::create(&db, "bob", "pw", false).await.unwrap();
        let token = create_with_ttl(&db, &user.id, -1).await.unwrap(); // 既に期限切れ
        assert_eq!(touch_with_ttl(&db, &token, 100).await.unwrap(), None);
        let remaining = SessionEntity::find_by_id(token).count(&db).await.unwrap();
        assert_eq!(remaining, 0, "期限切れセッションはtouch時に削除される");
    }

    #[tokio::test]
    async fn invalidate_all_for_user_except_keeps_only_the_given_token() {
        let db = memory_db().await;
        let user = users::create(&db, "carol", "pw", false).await.unwrap();
        let keep = create(&db, &user.id).await.unwrap();
        let other = create(&db, &user.id).await.unwrap();

        invalidate_all_for_user_except(&db, &user.id, &keep).await.unwrap();

        assert_eq!(touch(&db, &keep).await.unwrap(), Some(user.id.clone()));
        assert_eq!(touch(&db, &other).await.unwrap(), None);
    }
}
