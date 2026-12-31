//! 機能ごとのON/OFF権限(`user_permissions`テーブル)。加算方式
//! (許可リスト)で、明示的に付与された行だけが有効になる。
//!
//! `is_admin=true`のユーザーは、このテーブルの中身に関わらず常に全権限を
//! 持つ特別扱いにする([`effective_for_user`]参照)。降格されたときに
//! 不意に無権限化しないよう、`is_admin`とは独立に`user_permissions`の行
//! そのものは保持し続ける。

use sea_orm::entity::prelude::*;
use sea_orm::{ActiveValue::Set, ConnectionTrait, Statement};

use crate::db::Db;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize, utoipa::ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum Permission {
    /// 収集タスクの作成・編集・削除・実行・取り消し・除外URL管理。
    Tasks,
    /// お気に入り・評価・ビューア設定。
    PersonalLibrary,
    /// APIトークン発行・OPDS利用。
    ApiAccess,
    /// ライブラリ再スキャン(一覧のDB更新)。
    AdminLibrary,
    /// ログ閲覧。
    AdminLogs,
    /// サーバー設定(プロキシ・ダウンロード間隔)。
    AdminSettings,
    /// ユーザー管理(作成・削除・パスワードリセット・招待URL)。
    AdminUsers,
}

impl Permission {
    pub const ALL: [Permission; 7] = [
        Permission::Tasks,
        Permission::PersonalLibrary,
        Permission::ApiAccess,
        Permission::AdminLibrary,
        Permission::AdminLogs,
        Permission::AdminSettings,
        Permission::AdminUsers,
    ];

    /// 新規ユーザー作成時にデフォルトで付与する権限。今まで全ログイン
    /// ユーザーが使えていた機能のみ(管理者専用だった機能は含めない)。
    pub const DEFAULT_FOR_NEW_USER: [Permission; 3] =
        [Permission::Tasks, Permission::PersonalLibrary, Permission::ApiAccess];

    pub fn as_str(self) -> &'static str {
        match self {
            Permission::Tasks => "tasks",
            Permission::PersonalLibrary => "personal_library",
            Permission::ApiAccess => "api_access",
            Permission::AdminLibrary => "admin_library",
            Permission::AdminLogs => "admin_logs",
            Permission::AdminSettings => "admin_settings",
            Permission::AdminUsers => "admin_users",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        Permission::ALL.into_iter().find(|p| p.as_str() == s)
    }
}

mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "user_permissions")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub permission: String,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as PermissionEntity};

/// `user_permissions`テーブルに実際に保存されている行(is_adminは考慮しない)。
pub async fn list_for_user(db: &Db, user_id: &str) -> Result<Vec<Permission>, DbErr> {
    let rows = PermissionEntity::find()
        .filter(Column::UserId.eq(user_id))
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| Permission::parse(&r.permission))
        .collect())
}

/// is_admin込みの実効権限。is_admin=trueなら常に`Permission::ALL`を返す。
pub async fn effective_for_user(db: &Db, user_id: &str, is_admin: bool) -> Result<Vec<Permission>, DbErr> {
    if is_admin {
        return Ok(Permission::ALL.to_vec());
    }
    list_for_user(db, user_id).await
}

/// 新規ユーザー作成時、`DEFAULT_FOR_NEW_USER`を付与する。
pub async fn grant_defaults_for_user(db: &Db, user_id: &str) -> Result<(), DbErr> {
    grant(db, user_id, &Permission::DEFAULT_FOR_NEW_USER).await
}

async fn grant(db: &Db, user_id: &str, permissions: &[Permission]) -> Result<(), DbErr> {
    for permission in permissions {
        let am = ActiveModel {
            user_id: Set(user_id.to_string()),
            permission: Set(permission.as_str().to_string()),
        };
        // 既に付与済みなら何もしない(2回実行しても壊れない)。
        let _ = PermissionEntity::insert(am)
            .on_conflict(
                sea_orm::sea_query::OnConflict::columns([Column::UserId, Column::Permission])
                    .do_nothing()
                    .to_owned(),
            )
            .exec(db)
            .await;
    }
    Ok(())
}

/// 管理者が指定ユーザーの権限一覧をまとめて置換する(既存分を全削除して
/// 入れ直す)。
pub async fn replace_for_user(db: &Db, user_id: &str, permissions: &[Permission]) -> Result<(), DbErr> {
    PermissionEntity::delete_many()
        .filter(Column::UserId.eq(user_id))
        .exec(db)
        .await?;
    grant(db, user_id, permissions).await
}

/// 既存ユーザーへ`DEFAULT_FOR_NEW_USER`を一度だけ一括付与する(起動時
/// マイグレーション用)。SQLite組み込みの`INSERT ... SELECT`で全ユーザー分を
/// まとめて処理する。
pub(crate) async fn backfill_defaults_for_all_existing_users(db: &Db) -> Result<(), DbErr> {
    for permission in Permission::DEFAULT_FOR_NEW_USER {
        db.execute_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "INSERT OR IGNORE INTO user_permissions (user_id, permission) SELECT id, ? FROM users",
            [permission.as_str().into()],
        ))
        .await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    async fn memory_db() -> Db {
        crate::db::test_db().await
    }

    #[test]
    fn as_str_and_parse_round_trip_for_every_variant() {
        for p in Permission::ALL {
            assert_eq!(Permission::parse(p.as_str()), Some(p));
        }
        assert_eq!(Permission::parse("not-a-real-permission"), None);
    }

    #[tokio::test]
    async fn effective_for_user_is_always_all_for_an_admin_even_with_no_rows() {
        let db = memory_db().await;
        let admin = crate::users::create(&db, "admin", "password123", true).await.unwrap();
        let effective = effective_for_user(&db, &admin.id, true).await.unwrap();
        assert_eq!(effective.len(), Permission::ALL.len());
    }

    #[tokio::test]
    async fn list_for_user_returns_only_explicitly_granted_rows() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "alice", "password123", false).await.unwrap();
        // `users::create`が既定権限を付与済みのはず。
        let granted = list_for_user(&db, &user.id).await.unwrap();
        assert_eq!(granted.len(), Permission::DEFAULT_FOR_NEW_USER.len());
        assert!(granted.contains(&Permission::Tasks));
        assert!(!granted.contains(&Permission::AdminUsers));
    }

    #[tokio::test]
    async fn grant_defaults_for_user_does_not_duplicate_rows_when_called_twice() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "bob", "password123", false).await.unwrap();
        grant_defaults_for_user(&db, &user.id).await.unwrap();
        grant_defaults_for_user(&db, &user.id).await.unwrap();
        let granted = list_for_user(&db, &user.id).await.unwrap();
        assert_eq!(granted.len(), Permission::DEFAULT_FOR_NEW_USER.len());
    }

    #[tokio::test]
    async fn replace_for_user_overwrites_the_previous_set_including_clearing_it() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "carol", "password123", false).await.unwrap();

        replace_for_user(&db, &user.id, &[Permission::AdminLogs, Permission::AdminUsers])
            .await
            .unwrap();
        let granted = list_for_user(&db, &user.id).await.unwrap();
        assert_eq!(granted.len(), 2);
        assert!(granted.contains(&Permission::AdminLogs));
        assert!(!granted.contains(&Permission::Tasks), "以前の権限は消えること");

        replace_for_user(&db, &user.id, &[]).await.unwrap();
        assert!(list_for_user(&db, &user.id).await.unwrap().is_empty());
    }

    #[tokio::test]
    async fn backfill_grants_defaults_to_existing_users_without_duplicating() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "dave", "password123", false).await.unwrap();
        // 管理者が意図的にチェックを外した状態を再現。
        replace_for_user(&db, &user.id, &[]).await.unwrap();

        backfill_defaults_for_all_existing_users(&db).await.unwrap();
        assert_eq!(
            list_for_user(&db, &user.id).await.unwrap().len(),
            Permission::DEFAULT_FOR_NEW_USER.len(),
            "backfillは(まだ実行されていなければ)空にされた権限も復元する"
        );
    }
}
