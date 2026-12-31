//! アカウント管理(`users`テーブル)。パスワードはargon2でハッシュ化して
//! 保存し、平文は一切保持しない。
//!
//! DBとの読み書きにはSeaORMの`Entity`(下記`user` submodule)を使う。
//! API向けの`User`はSeaORMの`Model`と別に持ち、`password_hash`を
//! `#[serde(skip)]`で除外している(SeaORMの`Model`自体は素直に
//! 全カラムを持たせ、JSONへ直接晒さないようにするため)。

use argon2::Argon2;
use argon2::password_hash::{PasswordHash, PasswordHasher, PasswordVerifier, SaltString};
use rand_core::{OsRng, RngCore};
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::{Expr, ExprTrait, Func};
use sea_orm::{ActiveValue::Set, IntoActiveModel, QueryOrder};
use serde::Serialize;
use std::time::{SystemTime, UNIX_EPOCH};
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "users")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub id: String,
        pub username: String,
        pub password_hash: String,
        pub is_admin: bool,
        pub must_change_password: bool,
        pub created_at: i64,
        /// 表示テーマ("light"/"dark")。localStorageではなくアカウントに
        /// 紐づけて保存する(アクセス元URL(localhost/LAN IP/Tailscaleの
        /// ホスト名等)ごとにlocalStorageが別扱いになり、端末やURLを
        /// 変えると設定がリセットされて見えていたため)。
        pub theme: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as UserEntity, Model as UserModel};

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: String,
    pub username: String,
    #[serde(skip)]
    #[schema(ignore)]
    pub password_hash: String,
    pub is_admin: bool,
    pub must_change_password: bool,
    pub created_at: i64,
    pub theme: String,
    /// 実効権限(is_admin込み)。DBの`users`テーブルからは分からないため、
    /// `From<UserModel>`では空のままにし、呼び出し側(各ハンドラ)が
    /// `permissions::effective_for_user`で明示的に埋める。
    #[serde(default)]
    pub permissions: Vec<String>,
}

impl From<UserModel> for User {
    fn from(m: UserModel) -> Self {
        User {
            id: m.id,
            username: m.username,
            password_hash: m.password_hash,
            is_admin: m.is_admin,
            must_change_password: m.must_change_password,
            created_at: m.created_at,
            theme: m.theme,
            permissions: Vec::new(),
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

fn hash_password(password: &str) -> String {
    let salt = SaltString::generate(&mut OsRng);
    Argon2::default()
        .hash_password(password.as_bytes(), &salt)
        .expect("password hashing should not fail")
        .to_string()
}

fn verify_password_hash(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default().verify_password(password.as_bytes(), &parsed).is_ok()
}

/// ユーザー名が実在しない場合でも同じだけハッシュ検証コストを払うための
/// ダミーハッシュ(ユーザー列挙のタイミング攻撃対策)。起動のたびに生成すれば
/// 十分(固定文字列にすると多少の最適化余地が生まれるだけで、脅威モデル上は
/// どちらでも実質差はない)。
fn dummy_hash() -> String {
    hash_password("dummy-password-for-timing-safety")
}

pub async fn list(db: &Db) -> Result<Vec<User>, DbErr> {
    let rows = UserEntity::find().order_by_asc(Column::CreatedAt).all(db).await?;
    Ok(rows.into_iter().map(Into::into).collect())
}

pub async fn find_by_id(db: &Db, id: &str) -> Result<Option<User>, DbErr> {
    let row = UserEntity::find_by_id(id.to_string()).one(db).await?;
    Ok(row.map(Into::into))
}

/// SQLite版の`COLLATE NOCASE`相当。Postgres/MySQLへ移行しても`LOWER()`は
/// 共通で使えるため、こちらの書き方に寄せてある。
pub async fn find_by_username(db: &Db, username: &str) -> Result<Option<User>, DbErr> {
    let row = UserEntity::find()
        .filter(Expr::expr(Func::lower(Expr::col(Column::Username))).eq(username.to_lowercase()))
        .one(db)
        .await?;
    Ok(row.map(Into::into))
}

pub async fn admin_count(db: &Db) -> Result<i64, DbErr> {
    UserEntity::find()
        .filter(Column::IsAdmin.eq(true))
        .count(db)
        .await
        .map(|n| n as i64)
}

/// 管理者作成用。ユーザー名の重複/空チェックをしてから作成する。
/// (存在チェック→作成の間に競合するとユーザー名が重複しうるが、
/// 管理者しか呼ばない低頻度な操作なので許容する。)
pub async fn create(db: &Db, username: &str, password: &str, is_admin: bool) -> Result<User, String> {
    let username = username.trim();
    if username.is_empty() {
        return Err("ユーザー名を入力してください".to_string());
    }
    if password.is_empty() {
        return Err("パスワードを入力してください".to_string());
    }
    if find_by_username(db, username)
        .await
        .map_err(|e| e.to_string())?
        .is_some()
    {
        return Err(format!("ユーザー名 '{username}' は既に使われています"));
    }

    let password = password.to_string();
    let password_hash = tokio::task::spawn_blocking(move || hash_password(&password))
        .await
        .map_err(|e| e.to_string())?;

    let model = UserModel {
        id: generate_id(),
        username: username.to_string(),
        password_hash,
        is_admin,
        must_change_password: false,
        created_at: now_unix(),
        theme: "light".to_string(),
    };
    model
        .clone()
        .into_active_model()
        .insert(db)
        .await
        .map_err(|e| e.to_string())?;
    // ここが新規ユーザー作成の唯一の合流点(管理者による作成/招待URL経由の
    // 自己登録/bootstrap管理者作成のすべてがここを通る)なので、デフォルト
    // 権限の付与もここで一括して行う。
    crate::permissions::grant_defaults_for_user(db, &model.id)
        .await
        .map_err(|e| e.to_string())?;
    Ok(model.into())
}

/// ユーザー名/パスワードを検証する。ユーザーが存在しない場合もダミー
/// ハッシュに対して検証処理を実行し、応答時間からユーザーの存在有無が
/// 推測できないようにする。
pub async fn verify_password(db: &Db, username: &str, password: &str) -> Result<Option<User>, DbErr> {
    let user = find_by_username(db, username).await?;
    let password = password.to_string();
    let hash = user
        .as_ref()
        .map(|u| u.password_hash.clone())
        .unwrap_or_else(dummy_hash);

    let ok = tokio::task::spawn_blocking(move || verify_password_hash(&password, &hash))
        .await
        .unwrap_or(false);

    Ok(if ok { user } else { None })
}

pub async fn set_password(
    db: &Db,
    user_id: &str,
    new_password: &str,
    must_change_password: bool,
) -> Result<(), String> {
    if new_password.is_empty() {
        return Err("パスワードを入力してください".to_string());
    }
    let new_password = new_password.to_string();
    let hash = tokio::task::spawn_blocking(move || hash_password(&new_password))
        .await
        .map_err(|e| e.to_string())?;
    let mut am = ActiveModel {
        id: Set(user_id.to_string()),
        ..Default::default()
    };
    am.password_hash = Set(hash);
    am.must_change_password = Set(must_change_password);
    UserEntity::update(am).exec(db).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// 表示テーマを保存する。端末非依存(アカウントに紐づく)にすることで、
/// localStorageだけに頼った場合に起きる「アクセス元URLが変わると
/// リセットされて見える」問題を避ける。
pub async fn set_theme(db: &Db, user_id: &str, theme: &str) -> Result<(), String> {
    if theme != "light" && theme != "dark" {
        return Err("テーマは light か dark を指定してください".to_string());
    }
    let mut am = ActiveModel {
        id: Set(user_id.to_string()),
        ..Default::default()
    };
    am.theme = Set(theme.to_string());
    UserEntity::update(am).exec(db).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// 最後の管理者を降格させようとした場合は`Err`を返す。
pub async fn set_admin(db: &Db, user_id: &str, is_admin: bool) -> Result<(), String> {
    if !is_admin {
        let user = find_by_id(db, user_id).await.map_err(|e| e.to_string())?;
        if user.is_some_and(|u| u.is_admin) && admin_count(db).await.map_err(|e| e.to_string())? <= 1 {
            return Err("最後の管理者の権限は外せません".to_string());
        }
    }
    let mut am = ActiveModel {
        id: Set(user_id.to_string()),
        ..Default::default()
    };
    am.is_admin = Set(is_admin);
    UserEntity::update(am).exec(db).await.map_err(|e| e.to_string())?;
    Ok(())
}

/// 最後の管理者を削除しようとした場合は`Err`を返す。関連する
/// セッション/お気に入り/評価/タスク/ビューア設定は`ON DELETE CASCADE`で
/// 一緒に削除される。
pub async fn delete(db: &Db, user_id: &str) -> Result<(), String> {
    let user = find_by_id(db, user_id).await.map_err(|e| e.to_string())?;
    if user.is_some_and(|u| u.is_admin) && admin_count(db).await.map_err(|e| e.to_string())? <= 1 {
        return Err("最後の管理者は削除できません".to_string());
    }
    UserEntity::delete_by_id(user_id.to_string())
        .exec(db)
        .await
        .map_err(|e| e.to_string())?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[tokio::test]
    async fn create_hashes_password_and_rejects_duplicate_username_case_insensitively() {
        let db = memory_db().await;
        let user = create(&db, "Alice", "hunter2", false).await.unwrap();
        assert_ne!(user.password_hash, "hunter2");
        assert!(user.password_hash.starts_with("$argon2"));

        let err = create(&db, "alice", "other", false).await.unwrap_err();
        assert!(err.contains("既に使われています"));
    }

    #[tokio::test]
    async fn verify_password_accepts_correct_and_rejects_wrong_or_missing_user() {
        let db = memory_db().await;
        create(&db, "bob", "correct-horse", false).await.unwrap();

        assert!(verify_password(&db, "bob", "correct-horse").await.unwrap().is_some());
        assert!(verify_password(&db, "bob", "wrong").await.unwrap().is_none());
        assert!(verify_password(&db, "nobody", "whatever").await.unwrap().is_none());
    }

    #[tokio::test]
    async fn cannot_delete_or_demote_the_last_admin() {
        let db = memory_db().await;
        let admin = create(&db, "admin", "adminpass", true).await.unwrap();

        assert!(set_admin(&db, &admin.id, false).await.is_err());
        assert!(delete(&db, &admin.id).await.is_err());

        // 2人目の管理者がいれば、片方を降格/削除できる。
        let admin2 = create(&db, "admin2", "adminpass2", true).await.unwrap();
        assert!(set_admin(&db, &admin.id, false).await.is_ok());
        assert!(delete(&db, &admin2.id).await.is_err()); // adminは降格済みなのでadmin2が最後の管理者
    }
}
