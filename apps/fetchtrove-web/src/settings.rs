//! ビューアの表示設定(見開き/自動判定・サムネイル位置・読み順など)を
//! 作品(cbzパス)ごとにユーザーごとに保持する(`viewer_settings`テーブル)。
//! `ratings.rs`と同様、`set`のupsertはSeaORMの`OnConflict`で表現する。

use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "viewer_settings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub user_id: String,
        #[sea_orm(primary_key, auto_increment = false)]
        pub path: String,
        pub spread_mode: String,
        pub rail_pos: String,
        pub rtl: bool,
        pub cover_alone: bool,
        pub rail_collapsed: bool,
        /// 最後に開いていたページ(1始まり)。未読なら`None`。
        pub last_read_page: Option<i64>,
        /// 最終ページまで読み終えた日時(unix秒)。`None`なら未読了。
        pub completed_at: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as SettingsEntity, Model as SettingsModel};

#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ViewerSettings {
    pub spread_mode: String,
    pub rail_pos: String,
    pub rtl: bool,
    pub cover_alone: bool,
    pub rail_collapsed: bool,
    /// 最後に開いていたページ(1始まり)。未読なら`None`。
    pub last_read_page: Option<i64>,
    /// 最終ページまで読み終えた日時(unix秒)。`None`なら未読了。
    pub completed_at: Option<i64>,
}

impl Default for ViewerSettings {
    fn default() -> Self {
        Self {
            spread_mode: "auto".to_string(),
            rail_pos: "side".to_string(),
            rtl: true,
            cover_alone: false,
            rail_collapsed: false,
            last_read_page: None,
            completed_at: None,
        }
    }
}

impl From<SettingsModel> for ViewerSettings {
    fn from(m: SettingsModel) -> Self {
        ViewerSettings {
            spread_mode: m.spread_mode,
            rail_pos: m.rail_pos,
            rtl: m.rtl,
            cover_alone: m.cover_alone,
            rail_collapsed: m.rail_collapsed,
            last_read_page: m.last_read_page,
            completed_at: m.completed_at,
        }
    }
}

/// 一覧画面のカード表示用に、作品ごとの読書進捗だけを取り出したもの。
#[derive(Debug, Clone, Copy)]
pub struct ReadProgress {
    pub last_read_page: i64,
    pub completed_at: Option<i64>,
}

/// 相対パス指定の揺れ(実行時のカレントディレクトリ違いなど)を吸収する
/// ため、キーには可能な限り正規化した絶対パスを使う。正規化に失敗した
/// 場合は、フォルダだけを正規化する(作品がゴミ箱へ移された後も、同じキーで
/// 見つけられるように)。フォルダも無ければ入力をそのまま使う。
pub(crate) fn normalize_key(path: &str) -> String {
    let path_ref = Path::new(path);
    std::fs::canonicalize(path_ref)
        .or_else(|e| match (path_ref.parent(), path_ref.file_name()) {
            (Some(dir), Some(name)) => std::fs::canonicalize(dir).map(|dir| dir.join(name)),
            _ => Err(e),
        })
        .map(|p| p.display().to_string())
        .unwrap_or_else(|_| path.to_string())
}

pub async fn get(db: &Db, user_id: &str, path: &str) -> Result<Option<ViewerSettings>, DbErr> {
    let key = normalize_key(path);
    let row = SettingsEntity::find_by_id((user_id.to_string(), key)).one(db).await?;
    Ok(row.map(Into::into))
}

pub async fn set(db: &Db, user_id: &str, path: &str, settings: ViewerSettings) -> Result<(), DbErr> {
    let key = normalize_key(path);
    let am = ActiveModel {
        user_id: Set(user_id.to_string()),
        path: Set(key),
        spread_mode: Set(settings.spread_mode),
        rail_pos: Set(settings.rail_pos),
        rtl: Set(settings.rtl),
        cover_alone: Set(settings.cover_alone),
        rail_collapsed: Set(settings.rail_collapsed),
        last_read_page: Set(settings.last_read_page),
        completed_at: Set(settings.completed_at),
    };
    SettingsEntity::insert(am)
        .on_conflict(
            OnConflict::columns([Column::UserId, Column::Path])
                .update_columns([
                    Column::SpreadMode,
                    Column::RailPos,
                    Column::Rtl,
                    Column::CoverAlone,
                    Column::RailCollapsed,
                    Column::LastReadPage,
                    Column::CompletedAt,
                ])
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// ライブラリ一覧のカードに進捗バー/「続きから読む」を出すための一括取得。
/// `path`はこのテーブルの保存キー(`normalize_key`で正規化済み)のまま返す。
/// 呼び出し側(`handlers/library.rs`)がライブラリ走査結果のパスと突き合わせる。
pub async fn progress_all(db: &Db, user_id: &str) -> Result<HashMap<String, ReadProgress>, DbErr> {
    let rows = SettingsEntity::find()
        .filter(Column::UserId.eq(user_id.to_string()))
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|m| {
            m.last_read_page.map(|last_read_page| {
                (
                    m.path,
                    ReadProgress {
                        last_read_page,
                        completed_at: m.completed_at,
                    },
                )
            })
        })
        .collect())
}

/// 編集で並びが変わった作品の、1始まりの`page`の移動先。`before`・`after`は、編集の前後の
/// ページを見分ける名前の並び。ページが消えていれば次のページ、それも無ければ最後のページ。
pub fn remapped_page(before: &[String], after: &[String], page: u32) -> u32 {
    let index = (page as usize).saturating_sub(1);
    let positions: HashMap<&String, usize> = after.iter().zip(1..).collect();
    before
        .iter()
        .skip(index)
        .find_map(|name| positions.get(name).copied())
        .unwrap_or(after.len().max(1)) as u32
}

/// 作品`path`を編集した後に、全ユーザーの読書位置を同じページに付いていくように直す
/// (引数は[`remapped_page`]を参照)。読了の記録は変えない。
pub async fn remap_read_pages(db: &Db, path: &str, before: &[String], after: &[String]) -> Result<(), DbErr> {
    let key = normalize_key(path);
    let rows = SettingsEntity::find()
        .filter(Column::Path.eq(key.as_str()))
        .filter(Column::LastReadPage.is_not_null())
        .all(db)
        .await?;
    for row in rows {
        let Some(page) = row.last_read_page else { continue };
        let moved = remapped_page(before, after, u32::try_from(page).unwrap_or(1)) as i64;
        if moved == page {
            continue;
        }
        SettingsEntity::update_many()
            .col_expr(Column::LastReadPage, Expr::value(moved))
            .filter(Column::UserId.eq(row.user_id))
            .filter(Column::Path.eq(key.as_str()))
            // 読んだ後に保存された、新しい読書位置は上書きしない。
            .filter(Column::LastReadPage.eq(page))
            .exec(db)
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

    #[tokio::test]
    async fn get_returns_none_until_set_then_round_trips() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "alice", "pw", false).await.unwrap();

        assert!(get(&db, &user.id, "/some/work.cbz").await.unwrap().is_none());

        let settings = ViewerSettings {
            spread_mode: "spread".to_string(),
            rail_pos: "bottom".to_string(),
            rtl: false,
            cover_alone: true,
            rail_collapsed: true,
            last_read_page: Some(12),
            completed_at: None,
        };
        set(&db, &user.id, "/some/work.cbz", settings.clone()).await.unwrap();

        let fetched = get(&db, &user.id, "/some/work.cbz").await.unwrap().unwrap();
        assert_eq!(fetched.spread_mode, settings.spread_mode);
        assert_eq!(fetched.rtl, settings.rtl);
        assert_eq!(fetched.last_read_page, settings.last_read_page);
    }

    #[tokio::test]
    async fn set_overwrites_via_upsert() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "eve", "pw", false).await.unwrap();
        set(&db, &user.id, "/z.cbz", ViewerSettings::default()).await.unwrap();
        let updated = ViewerSettings {
            spread_mode: "spread".to_string(),
            ..Default::default()
        };
        set(&db, &user.id, "/z.cbz", updated).await.unwrap();
        assert_eq!(
            get(&db, &user.id, "/z.cbz").await.unwrap().unwrap().spread_mode,
            "spread"
        );
    }

    #[tokio::test]
    async fn settings_are_scoped_per_user() {
        let db = memory_db().await;
        let alice = crate::users::create(&db, "alice2", "pw", false).await.unwrap();
        let bob = crate::users::create(&db, "bob2", "pw", false).await.unwrap();

        let settings = ViewerSettings {
            rtl: false,
            ..Default::default()
        };
        set(&db, &alice.id, "/shared.cbz", settings).await.unwrap();

        assert!(
            get(&db, &bob.id, "/shared.cbz").await.unwrap().is_none(),
            "他人の設定は見えない"
        );
        assert!(get(&db, &alice.id, "/shared.cbz").await.unwrap().is_some());
    }

    #[tokio::test]
    async fn progress_all_returns_only_entries_with_a_last_read_page() {
        let db = memory_db().await;
        let user = crate::users::create(&db, "carol", "pw", false).await.unwrap();

        // 読書進捗が無い(スプレッド設定だけ保存済みの)作品は結果に含まれない。
        set(&db, &user.id, "/untouched.cbz", ViewerSettings::default())
            .await
            .unwrap();

        let in_progress = ViewerSettings {
            last_read_page: Some(5),
            ..Default::default()
        };
        set(&db, &user.id, "/reading.cbz", in_progress).await.unwrap();

        let done = ViewerSettings {
            last_read_page: Some(20),
            completed_at: Some(1_700_000_000),
            ..Default::default()
        };
        set(&db, &user.id, "/done.cbz", done).await.unwrap();

        let progress = progress_all(&db, &user.id).await.unwrap();
        assert_eq!(progress.len(), 2);
        assert_eq!(progress[&normalize_key("/reading.cbz")].last_read_page, 5);
        assert_eq!(progress[&normalize_key("/reading.cbz")].completed_at, None);
        assert_eq!(progress[&normalize_key("/done.cbz")].completed_at, Some(1_700_000_000));
    }

    fn names(names: &[&str]) -> Vec<String> {
        names.iter().copied().map(String::from).collect()
    }

    #[test]
    fn remapped_page_follows_the_same_page() {
        let before = names(&["a", "b", "c", "d"]);
        let after = names(&["d", "a", "c"]);
        let remapped = |page| remapped_page(&before, &after, page);
        assert_eq!(remapped(1), 2);
        assert_eq!(remapped(4), 1);
        assert_eq!(remapped(2), 3, "消えたページは、次のページになる");
        assert_eq!(remapped(99), 3, "範囲外は最後のページ");
        assert_eq!(remapped_page(&names(&["a", "b"]), &names(&["a"]), 2), 1);
    }

    #[tokio::test]
    async fn read_pages_follow_an_edit_for_every_user() {
        let db = memory_db().await;
        let mut users = Vec::new();
        for (name, page) in [("alice", Some(1)), ("bob", Some(2)), ("carol", None)] {
            let user = crate::users::create(&db, name, "pw", false).await.unwrap().id;
            let settings = ViewerSettings {
                last_read_page: page,
                completed_at: Some(5),
                ..Default::default()
            };
            set(&db, &user, "/a.cbz", settings.clone()).await.unwrap();
            set(&db, &user, "/other.cbz", settings).await.unwrap();
            users.push(user);
        }
        remap_read_pages(&db, "/a.cbz", &names(&["a", "b", "c"]), &names(&["c", "a", "b"]))
            .await
            .unwrap();
        for (user, (expected, other)) in users.iter().zip([(Some(2), Some(1)), (Some(3), Some(2)), (None, None)]) {
            let settings = get(&db, user, "/a.cbz").await.unwrap().unwrap();
            assert_eq!(settings.last_read_page, expected);
            assert_eq!(settings.completed_at, Some(5), "読了の記録は変えない");
            let untouched = get(&db, user, "/other.cbz").await.unwrap().unwrap();
            assert_eq!(untouched.last_read_page, other);
        }
    }
}
