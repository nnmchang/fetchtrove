//! ゴミ箱へ移した作品を、タスクが再びダウンロードしないようにする(`blocked_urls`テーブル)。
//!
//! 除外URL([`crate::excluded_urls`])はユーザーごとだが、こちらは作品と同じく全ユーザー共通。
//! 復元すると解除し、完全に削除しても続ける。同じURLの作品を2回削除することがあるので、
//! ゴミ箱の項目ごとに行を持ち、どれか1つでもあればブロックする。
//!
//! 実行中のタスクが1件ごとに見られるよう、メモリ上に写しを持つ。

use std::collections::{HashMap, HashSet};
use std::sync::{PoisonError, RwLock, RwLockReadGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use fetchtrove::plugin_manager::PluginManager;
use sea_orm::ActiveValue::Set;
use sea_orm::QueryOrder;
use sea_orm::entity::prelude::*;
use sea_orm::sea_query::OnConflict;
use serde::Serialize;
use utoipa::ToSchema;

use crate::db::Db;

pub mod entity {
    use sea_orm::entity::prelude::*;

    #[derive(Clone, Debug, PartialEq, Eq, DeriveEntityModel)]
    #[sea_orm(table_name = "blocked_urls")]
    pub struct Model {
        /// 登録したときのプラグインで正規化したURL。
        #[sea_orm(primary_key, auto_increment = false)]
        pub url: String,
        /// ブロックの元になったゴミ箱の項目(完全に削除した後も残る)。
        #[sea_orm(primary_key, auto_increment = false)]
        pub trash_id: String,
        pub title: String,
        pub created_at: i64,
    }

    #[derive(Copy, Clone, Debug, EnumIter, DeriveRelation)]
    pub enum Relation {}

    impl ActiveModelBehavior for ActiveModel {}
}

use entity::{ActiveModel, Column, Entity as BlockedUrlEntity};

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct BlockedUrl {
    pub url: String,
    /// 削除した作品の題名。
    pub title: String,
    pub created_at: i64,
}

/// ブロックしているURLの、メモリ上の写し。
pub struct BlockedUrls {
    entries: RwLock<Entries>,
    /// テーブルとメモリの変更をまとめて1つずつ行うためのロック。別々に進むと、両者が
    /// 食い違ったままになる。
    changes: tokio::sync::Mutex<()>,
}

#[derive(Default)]
struct Entries {
    /// テーブルにあるURL → 正規化したもの。
    urls: HashMap<String, Canonical>,
    /// `urls`の値の集合。[`BlockedUrls::contains`]は作品ごと・一覧のURLごとに呼ばれる。
    canonical: HashSet<String>,
}

/// 正規化したURLと、そのときのプラグインの世代([`PluginManager::generation`])。
struct Canonical {
    url: String,
    /// 読み込んだだけで正規化していなければ`None`。
    generation: Option<u64>,
}

impl BlockedUrls {
    /// テーブルから読み込む。プラグインを読み込んだ後に[`Self::recanonicalize`]を呼ぶこと。
    pub async fn load(db: &Db) -> Result<Self, DbErr> {
        let rows = BlockedUrlEntity::find().all(db).await?;
        let blocked = Self {
            entries: RwLock::default(),
            changes: tokio::sync::Mutex::new(()),
        };
        blocked.update(|urls| {
            urls.extend(rows.into_iter().map(|row| {
                let canonical = Canonical {
                    url: row.url.clone(),
                    generation: None,
                };
                (row.url, canonical)
            }))
        });
        Ok(blocked)
    }

    /// `canonical_url`(`PluginManager::canonicalize`を通したURL)がブロックされているか。
    pub fn contains(&self, canonical_url: &str) -> bool {
        self.read().canonical.contains(canonical_url)
    }

    /// 登録済みのURLを、今のプラグインで正規化し直す。プラグインの追加・更新で正規化の
    /// 仕方が変わっても一致させるため。プラグインが変わっていないURLは飛ばす。プラグインを
    /// 呼ぶので、ブロッキング用のスレッドから呼ぶこと。
    pub fn recanonicalize(&self, manager: &PluginManager) {
        // 世代は正規化の前に読む。途中でプラグインが変わった分は、次の呼び出しでやり直す。
        self.recanonicalize_with(manager.generation(), |url| manager.canonicalize(url));
    }

    fn recanonicalize_with(&self, generation: u64, canonicalize: impl Fn(&str) -> String) {
        let urls: Vec<String> = self
            .read()
            .urls
            .iter()
            .filter(|(_, canonical)| canonical.generation != Some(generation))
            .map(|(url, _)| url.clone())
            .collect();
        if urls.is_empty() {
            return;
        }
        let canonical: Vec<_> = urls
            .into_iter()
            .map(|url| {
                let canonical = canonicalize(&url);
                (url, canonical)
            })
            .collect();
        // 正規化している間に解除されたURLを、戻さないようにする。
        self.update(|current| {
            for (url, canonical) in canonical {
                if let Some(entry) = current.get_mut(&url) {
                    *entry = Canonical {
                        url: canonical,
                        generation: Some(generation),
                    };
                }
            }
        });
    }

    /// ゴミ箱の項目`trash_id`(題名`title`)のURLをブロックする。プラグインを呼ぶので、
    /// ブロッキング用のスレッドで進めること。
    pub async fn add(
        &self,
        db: &Db,
        manager: &PluginManager,
        trash_id: &str,
        title: &str,
        urls: &[String],
    ) -> Result<(), DbErr> {
        let generation = manager.generation();
        self.add_with(db, generation, |url| manager.canonicalize(url), trash_id, title, urls)
            .await
    }

    async fn add_with(
        &self,
        db: &Db,
        generation: u64,
        canonicalize: impl Fn(&str) -> String,
        trash_id: &str,
        title: &str,
        urls: &[String],
    ) -> Result<(), DbErr> {
        let urls: HashSet<String> = urls.iter().map(|url| canonicalize(url)).collect();
        if urls.is_empty() {
            return Ok(());
        }
        let created_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs() as i64);
        let rows = urls.iter().map(|url| ActiveModel {
            url: Set(url.clone()),
            trash_id: Set(trash_id.to_string()),
            title: Set(title.to_string()),
            created_at: Set(created_at),
        });
        let _changes = self.changes.lock().await;
        BlockedUrlEntity::insert_many(rows)
            .on_conflict(
                OnConflict::columns([Column::Url, Column::TrashId])
                    .update_column(Column::Title)
                    .to_owned(),
            )
            .exec(db)
            .await?;
        self.update(|current| {
            current.extend(urls.into_iter().map(|url| {
                let canonical = Canonical {
                    url: url.clone(),
                    generation: Some(generation),
                };
                (url, canonical)
            }))
        });
        Ok(())
    }

    /// ゴミ箱の項目`trash_id`によるブロックを解除する。
    pub async fn remove_of(&self, db: &Db, trash_id: &str) -> Result<(), DbErr> {
        let _changes = self.changes.lock().await;
        BlockedUrlEntity::delete_many()
            .filter(Column::TrashId.eq(trash_id))
            .exec(db)
            .await?;
        let remaining: HashSet<String> = BlockedUrlEntity::find()
            .all(db)
            .await?
            .into_iter()
            .map(|row| row.url)
            .collect();
        self.update(|current| current.retain(|url, _| remaining.contains(url)));
        Ok(())
    }

    /// `url`のブロックを、どの項目によるものかを問わず解除する。正規化すると同じになる
    /// URLも一緒に解除する(残すとブロックされたままになる)。ブロックが無ければ`false`。
    pub async fn unblock(&self, db: &Db, url: &str) -> Result<bool, DbErr> {
        let _changes = self.changes.lock().await;
        let same: Vec<String> = {
            let entries = self.read();
            let Some(canonical) = entries.urls.get(url) else {
                return Ok(false);
            };
            let same = entries.urls.iter().filter(|(_, other)| other.url == canonical.url);
            same.map(|(url, _)| url.clone()).collect()
        };
        BlockedUrlEntity::delete_many()
            .filter(Column::Url.is_in(same.iter().cloned()))
            .exec(db)
            .await?;
        self.update(|current| current.retain(|url, _| !same.contains(url)));
        Ok(true)
    }

    fn read(&self) -> RwLockReadGuard<'_, Entries> {
        self.entries.read().unwrap_or_else(PoisonError::into_inner)
    }

    /// `change`でURLの対応を書き換え、照合に使う集合を作り直す。書き込みロックを持ったまま
    /// 呼ぶので、`change`の中でプラグインを呼ばないこと(他のワーカーの照合が待たされる)。
    fn update(&self, change: impl FnOnce(&mut HashMap<String, Canonical>)) {
        let mut entries = self.entries.write().unwrap_or_else(PoisonError::into_inner);
        change(&mut entries.urls);
        entries.canonical = entries.urls.values().map(|canonical| canonical.url.clone()).collect();
    }

    /// 全てのURLを、古いプラグインで正規化したままの状態にする。
    #[cfg(test)]
    pub(crate) fn make_stale(&self) {
        self.update(|urls| {
            for canonical in urls.values_mut() {
                *canonical = Canonical {
                    url: "stale".to_string(),
                    generation: None,
                };
            }
        });
    }
}

/// ブロックしているURLの一覧(新しい順)。同じURLが複数あれば、新しいものだけにする。
pub async fn list(db: &Db) -> Result<Vec<BlockedUrl>, DbErr> {
    let rows = BlockedUrlEntity::find()
        .order_by_desc(Column::CreatedAt)
        .order_by_asc(Column::Url)
        .all(db)
        .await?;
    let mut seen = HashSet::new();
    Ok(rows
        .into_iter()
        .filter(|row| seen.insert(row.url.clone()))
        .map(|row| BlockedUrl {
            url: row.url,
            title: row.title,
            created_at: row.created_at,
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manager() -> PluginManager {
        PluginManager::empty(
            fetchtrove::concurrency::DomainLimits::unlimited(),
            fetchtrove::http::HttpOptions::default(),
        )
        .unwrap()
    }

    #[tokio::test]
    async fn a_url_stays_blocked_until_every_item_releases_it() {
        let db = crate::db::test_db().await;
        let manager = tokio::task::spawn_blocking(manager).await.unwrap();
        let blocked = BlockedUrls::load(&db).await.unwrap();
        let (a, b) = ("https://example.com/a", "https://example.com/b");
        let urls = [a.to_string(), b.to_string()];
        blocked.add(&db, &manager, "1", "古い方", &urls).await.unwrap();
        blocked.add(&db, &manager, "2", "新しい方", &urls[..1]).await.unwrap();

        blocked.remove_of(&db, "1").await.unwrap();
        assert!(blocked.contains(a) && !blocked.contains(b));

        // 読み直しても、正規化し直しても同じ。
        let reloaded = BlockedUrls::load(&db).await.unwrap();
        reloaded.recanonicalize(&manager);
        assert!(reloaded.contains(a) && !reloaded.contains(b));

        assert!(blocked.unblock(&db, a).await.unwrap());
        assert!(!blocked.contains(a));
        assert!(!blocked.unblock(&db, a).await.unwrap(), "既に無いURLの解除はfalse");
        assert!(BlockedUrls::load(&db).await.unwrap().read().urls.is_empty());
        tokio::task::spawn_blocking(move || drop(manager)).await.unwrap();
    }

    /// クエリを落とすプラグインがあるときの正規化。
    fn without_query(url: &str) -> String {
        url.split('?').next().unwrap_or_default().to_string()
    }

    /// 正規化で形の変わるURL。プラグインを後から入れた場合も、入れる前の登録が効く。
    #[tokio::test]
    async fn urls_match_in_their_canonical_form() {
        let db = crate::db::test_db().await;
        let blocked = BlockedUrls::load(&db).await.unwrap();
        let (a, a_ref, b_ref) = (
            "https://example.com/a",
            "https://example.com/a?ref=1",
            "https://example.com/b?ref=1",
        );
        // プラグインが無い間に登録したので、そのままの形で入る。
        let raw = [a_ref, b_ref].map(String::from);
        blocked
            .add_with(&db, 1, str::to_string, "1", "作品", &raw)
            .await
            .unwrap();
        assert!(blocked.contains(a_ref) && !blocked.contains(a));

        blocked.recanonicalize_with(2, without_query);
        assert!(blocked.contains(a) && blocked.contains("https://example.com/b"));
        assert!(!blocked.contains(a_ref));

        // 入れた後の登録は、正規化した形で入る。
        blocked
            .add_with(&db, 2, without_query, "2", "作品", &[a_ref.to_string()])
            .await
            .unwrap();
        let listed = list(&db).await.unwrap();
        assert!(listed.iter().any(|row| row.url == a), "{listed:?}");

        // 一方を解除すると、正規化で同じになるもう一方も解除される。
        assert!(blocked.unblock(&db, a_ref).await.unwrap());
        assert!(!blocked.contains(a) && blocked.contains("https://example.com/b"));
        let listed: Vec<_> = list(&db).await.unwrap().into_iter().map(|row| row.url).collect();
        assert_eq!(listed, [b_ref]);
    }

    /// プラグインが変わっていなければ、正規化し直さない(プラグインを呼ぶのは重い)。
    #[tokio::test]
    async fn urls_are_recanonicalized_only_after_the_plugins_change() {
        let db = crate::db::test_db().await;
        let blocked = BlockedUrls::load(&db).await.unwrap();
        let calls = std::cell::RefCell::new(Vec::new());
        let record = |url: &str| {
            calls.borrow_mut().push(url.to_string());
            url.to_string()
        };
        let add = async |generation, url: &str| {
            let urls = [url.to_string()];
            blocked
                .add_with(&db, generation, str::to_string, "1", "作品", &urls)
                .await
                .unwrap();
        };
        add(1, "a").await;
        blocked.recanonicalize_with(1, record);
        assert!(calls.take().is_empty(), "登録したときのプラグインのまま");

        blocked.recanonicalize_with(2, record);
        blocked.recanonicalize_with(2, record);
        assert_eq!(calls.take(), ["a"]);

        // 正規化し直している間などに、古いプラグインで正規化して登録された分は、次で直る。
        add(1, "b").await;
        blocked.recanonicalize_with(2, record);
        assert_eq!(calls.take(), ["b"]);
    }

    #[tokio::test]
    async fn the_list_is_newest_first_without_duplicates() {
        let db = crate::db::test_db().await;
        for (url, trash_id, created_at) in [("a", "1", 10), ("b", "1", 20), ("a", "2", 30)] {
            let row = ActiveModel {
                url: Set(url.to_string()),
                trash_id: Set(trash_id.to_string()),
                title: Set(format!("作品{trash_id}")),
                created_at: Set(created_at),
            };
            BlockedUrlEntity::insert(row).exec(&db).await.unwrap();
        }
        let listed: Vec<_> = list(&db)
            .await
            .unwrap()
            .into_iter()
            .map(|b| (b.url, b.title, b.created_at))
            .collect();
        let expected = [("a", "作品2", 30), ("b", "作品1", 20)].map(|(u, t, at)| (u.to_string(), t.to_string(), at));
        assert_eq!(listed, expected);
    }
}
