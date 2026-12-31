//! ドメイン別の通信設定(`domain_settings`テーブル、ドメインパターンが主キー)。
//! サーバー全体で共有する(ユーザーごとではない)。
//!
//! 実際の適用は`PluginManager::set_domain_rules`が担うため、DBは永続化と
//! 起動時の読み込み用。

use fetchtrove::concurrency::DomainRule;
use sea_orm::ActiveValue::Set;
use sea_orm::entity::prelude::*;
use sea_orm::{QueryOrder, TransactionTrait};

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "domain_settings")]
    pub struct Model {
        /// ドメインパターン(`example.com`・`*.example.com`・`*`)。
        #[sea_orm(primary_key, auto_increment = false)]
        pub pattern: String,
        /// リクエストの最小間隔(ミリ秒)。NULLなら全体の設定に従う。
        pub min_interval_ms: Option<i64>,
        /// 同時リクエスト数の上限。NULLなら指定しない。
        pub concurrency: Option<i64>,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as DomainSettingsEntity};

/// 保存されているルールを、パターン順で返す。
pub async fn all(db: &Db) -> Result<Vec<DomainRule>, DbErr> {
    let rows = DomainSettingsEntity::find()
        .order_by_asc(Column::Pattern)
        .all(db)
        .await?;
    Ok(rows
        .into_iter()
        .map(|m| DomainRule {
            pattern: m.pattern,
            min_interval_ms: m.min_interval_ms.and_then(|ms| u64::try_from(ms).ok()),
            concurrency: m.concurrency.and_then(|n| usize::try_from(n).ok()),
        })
        .collect())
}

/// ルールを丸ごと入れ替える。呼び出し側は、保存の前にルールを検証し、保存に
/// 成功したら`PluginManager::set_domain_rules`で実行中の設定にも反映すること。
pub async fn replace_all(db: &Db, rules: &[DomainRule]) -> Result<(), DbErr> {
    let txn = db.begin().await?;
    DomainSettingsEntity::delete_many().exec(&txn).await?;
    if !rules.is_empty() {
        let rows = rules.iter().map(|rule| ActiveModel {
            pattern: Set(rule.pattern.clone()),
            min_interval_ms: Set(rule.min_interval_ms.map(|ms| ms as i64)),
            concurrency: Set(rule.concurrency.map(|n| n as i64)),
        });
        DomainSettingsEntity::insert_many(rows).exec(&txn).await?;
    }
    txn.commit().await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rule(pattern: &str, min_interval_ms: Option<u64>, concurrency: Option<usize>) -> DomainRule {
        DomainRule {
            pattern: pattern.to_string(),
            min_interval_ms,
            concurrency,
        }
    }

    #[tokio::test]
    async fn rules_are_replaced_as_a_whole() {
        let db = crate::db::test_db().await;
        assert!(all(&db).await.unwrap().is_empty());

        let rules = [rule("example.com", Some(0), None), rule("*", Some(2000), Some(4))];
        replace_all(&db, &rules).await.unwrap();
        assert_eq!(all(&db).await.unwrap(), [rules[1].clone(), rules[0].clone()]);

        let rules = [rule("other.example", None, Some(1))];
        replace_all(&db, &rules).await.unwrap();
        assert_eq!(all(&db).await.unwrap(), rules);

        replace_all(&db, &[]).await.unwrap();
        assert!(all(&db).await.unwrap().is_empty());
    }
}
