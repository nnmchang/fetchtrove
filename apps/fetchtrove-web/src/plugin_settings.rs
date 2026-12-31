//! プラグインごとの設定(`plugin_settings`テーブル、プラグイン名が主キー)。
//! サーバー全体で共有する(ユーザーごとではない)。
//!
//! - 保存先フォルダのテンプレート(`fetchtrove::folder_template`。全体の既定値は
//!   `app_settings`)。実際の適用は`PluginManager::set_folder_template`が担うため、
//!   DBは永続化と起動時の読み込み用。
//! - 一覧で作品をフォルダにまとめる方法([`LibraryGroupingSetting`])。一覧を表示する
//!   たびにここから読む。

use fetchtrove::library::Grouping;
use sea_orm::ActiveValue::{NotSet, Set};
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "plugin_settings")]
    pub struct Model {
        #[sea_orm(primary_key, auto_increment = false)]
        pub plugin_name: String,
        /// 保存先フォルダのテンプレート。NULLなら既定値を使う。
        pub folder_template: Option<String>,
        /// 一覧で作品をフォルダにまとめる方法(`LibraryGroupingSetting`の値)。
        /// NULLならプラグインの宣言に従う。
        pub library_grouping: Option<String>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as PluginSettingsEntity};

/// 設定されているテンプレートを、プラグイン名→テンプレートで返す
/// (既定値を使うプラグインは含まない)。
pub async fn folder_templates(db: &Db) -> Result<HashMap<String, String>, DbErr> {
    let rows = PluginSettingsEntity::find().all(db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|m| Some((m.plugin_name, m.folder_template?)))
        .collect())
}

/// プラグイン`name`のテンプレートを保存する(`None`なら既定値を使う)。呼び出し側は、
/// 保存に成功したら`PluginManager::set_folder_template`で実行中の設定にも
/// 反映すること。
pub async fn set_folder_template(db: &Db, name: &str, template: Option<String>) -> Result<(), DbErr> {
    let am = ActiveModel {
        plugin_name: Set(name.to_string()),
        folder_template: Set(template),
        library_grouping: NotSet,
    };
    PluginSettingsEntity::insert(am)
        .on_conflict(
            OnConflict::column(Column::PluginName)
                .update_column(Column::FolderTemplate)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

/// 取得元を選んだときに、一覧で作品をフォルダにまとめる方法。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryGroupingSetting {
    /// まとめない(作品をそのまま並べる)。
    None,
    /// クリエイターのページごと(プラグインの`creator_page`。同じ名前でも配信元の
    /// サービスが違えば別のフォルダ)。
    Creator,
    /// 作者名ごと(配信元のサービスが違っても、同じ名前なら1つのフォルダ)。
    Author,
}

impl LibraryGroupingSetting {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Creator => "creator",
            Self::Author => "author",
        }
    }

    fn parse(value: &str) -> Option<Self> {
        [Self::None, Self::Creator, Self::Author]
            .into_iter()
            .find(|s| s.as_str() == value)
    }

    /// 設定`setting`(`None`ならプラグインの宣言に従う)と、プラグインのクリエイターの
    /// ページのパターン`creator_page`から、実際に使うまとめ方を決める。クリエイター別は
    /// パターンを宣言したプラグインでだけ使える。
    pub fn resolve(setting: Option<Self>, creator_page: Option<&str>) -> Option<Grouping> {
        match setting {
            None | Some(Self::Creator) => creator_page.map(|p| Grouping::CreatorPage(p.to_string())),
            Some(Self::Author) => Some(Grouping::Author),
            Some(Self::None) => None,
        }
    }
}

/// 設定されているまとめ方を、プラグイン名→設定で返す(プラグインの宣言に従う
/// プラグインは含まない)。
pub async fn library_groupings(db: &Db) -> Result<HashMap<String, LibraryGroupingSetting>, DbErr> {
    let rows = PluginSettingsEntity::find().all(db).await?;
    Ok(rows
        .into_iter()
        .filter_map(|m| {
            let setting = LibraryGroupingSetting::parse(m.library_grouping.as_deref()?)?;
            Some((m.plugin_name, setting))
        })
        .collect())
}

/// プラグイン`name`に設定されているまとめ方(`None`ならプラグインの宣言に従う)。
pub async fn library_grouping(db: &Db, name: &str) -> Result<Option<LibraryGroupingSetting>, DbErr> {
    Ok(PluginSettingsEntity::find_by_id(name.to_string())
        .one(db)
        .await?
        .and_then(|m| LibraryGroupingSetting::parse(m.library_grouping.as_deref()?)))
}

/// プラグイン`name`のまとめ方を保存する(`None`ならプラグインの宣言に従う)。
pub async fn set_library_grouping(db: &Db, name: &str, setting: Option<LibraryGroupingSetting>) -> Result<(), DbErr> {
    let am = ActiveModel {
        plugin_name: Set(name.to_string()),
        folder_template: NotSet,
        library_grouping: Set(setting.map(|s| s.as_str().to_string())),
    };
    PluginSettingsEntity::insert(am)
        .on_conflict(
            OnConflict::column(Column::PluginName)
                .update_column(Column::LibraryGrouping)
                .to_owned(),
        )
        .exec(db)
        .await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn folder_templates_are_stored_per_plugin_and_can_be_cleared() {
        let db = crate::db::test_db().await;
        assert!(folder_templates(&db).await.unwrap().is_empty());

        set_folder_template(&db, "board", Some("{author}".into()))
            .await
            .unwrap();
        set_folder_template(&db, "generic", Some("{kind}".into()))
            .await
            .unwrap();
        set_folder_template(&db, "board", Some("{kind}/{author}".into()))
            .await
            .unwrap();
        let templates = folder_templates(&db).await.unwrap();
        assert_eq!(templates.len(), 2);
        assert_eq!(templates["board"], "{kind}/{author}");

        set_folder_template(&db, "board", None).await.unwrap();
        let templates = folder_templates(&db).await.unwrap();
        assert_eq!(templates.keys().collect::<Vec<_>>(), ["generic"]);
    }

    #[tokio::test]
    async fn library_groupings_are_stored_apart_from_folder_templates() {
        let db = crate::db::test_db().await;
        assert_eq!(library_grouping(&db, "creators").await.unwrap(), None);

        set_folder_template(&db, "creators", Some("{author}".into()))
            .await
            .unwrap();
        set_library_grouping(&db, "creators", Some(LibraryGroupingSetting::Author))
            .await
            .unwrap();
        assert_eq!(
            library_grouping(&db, "creators").await.unwrap(),
            Some(LibraryGroupingSetting::Author)
        );
        assert_eq!(folder_templates(&db).await.unwrap()["creators"], "{author}");

        set_folder_template(&db, "creators", None).await.unwrap();
        assert_eq!(
            library_groupings(&db).await.unwrap()["creators"],
            LibraryGroupingSetting::Author,
            "テンプレートを変えてもまとめ方は残る"
        );
        set_library_grouping(&db, "creators", None).await.unwrap();
        assert!(library_groupings(&db).await.unwrap().is_empty());
    }

    #[test]
    fn creator_grouping_needs_a_creator_page_declared_by_the_plugin() {
        use LibraryGroupingSetting as S;
        let page = Some("/*/user/*");
        let creator = Some(Grouping::CreatorPage("/*/user/*".into()));
        assert_eq!(S::resolve(None, page), creator);
        assert_eq!(S::resolve(None, None), None);
        assert_eq!(S::resolve(Some(S::Creator), page), creator);
        assert_eq!(S::resolve(Some(S::Creator), None), None);
        assert_eq!(S::resolve(Some(S::Author), None), Some(Grouping::Author));
        assert_eq!(S::resolve(Some(S::None), page), None);
    }
}
