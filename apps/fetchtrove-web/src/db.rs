//! ユーザーに紐づくデータ(アカウント/セッション/お気に入り/評価/タスク定義/
//! ビューア設定)を保持するSQLiteデータベース(SeaORM経由)。ライブラリ本体
//! (cbzファイル)や`library_roots`の許可リストはこれとは別で、今まで通り
//! ファイルベースのままにする(全ユーザー共通のため)。
//!
//! タスクの実行時状態(running中フラグ・進捗スナップショット)はここには
//! 含めない。進捗イベントのたびに書き込みが発生し、SQLiteへの往復コストが
//! 無視できないため、[`crate::task_runtime`] でプロセス内メモリに保持する。
//!
//! SeaORMを導入した理由: 生SQLを直接書く従来方式だと、SQLite以外の
//! DB(Postgres/MySQL等)へ将来移行する際に方言の違い(upsert構文など)を
//! 自前で吸収する必要がある。SeaORMはこれをEntity APIの背後で吸収するため、
//! 将来の移行コストを下げつつ、今は変わらずSQLite1本で動かす。

use std::path::{Path, PathBuf};

use sea_orm::{ConnectOptions, ConnectionTrait, Database, DatabaseConnection, DbErr, Statement};

pub type Db = DatabaseConnection;

const DB_FILE: &str = "fetchtrove-web.db";
/// 旧名(comic-scraper)のころのDBファイル名。
const LEGACY_DB_FILE: &str = "comic-scraper-web.db";

/// 使うDBファイルの場所。改名前から使っている環境では、旧名のDBをそのまま使い続ける。
/// 新しい名前へ移さないのは、WALに未反映の書き込みが残っていたり旧版がまだ動いていたり
/// するとDBが壊れるためと、旧版に戻しても同じDBで動くようにするため。
fn db_path(data_dir: &Path) -> PathBuf {
    let path = data_dir.join(DB_FILE);
    let legacy = data_dir.join(LEGACY_DB_FILE);
    if !path.exists() && legacy.exists() {
        legacy
    } else {
        path
    }
}

/// `{data_dir}`のDB([`db_path`])を開き(無ければ作成)、必要な
/// テーブルを用意する。
pub async fn connect(data_dir: &Path) -> anyhow::Result<Db> {
    let db_path = db_path(data_dir);
    // DBにはセッショントークンやプロキシのパスワードなどが入るため、所有者だけが読める(0600)
    // ようにする。SQLiteはWAL/SHMにDBファイルの権限を引き継ぐので、先に空のDBファイルを
    // 0600で作っておく(既存のDB・WAL・SHMは権限を絞り直す)。
    if let Err(e) = crate::secure_fs::create_private(&db_path) {
        crate::logging::log(&format!(
            "警告: DBファイルの権限を所有者専用にできませんでした(他のユーザーが読める可能性があります): {e}"
        ));
    }
    crate::secure_fs::restrict_sqlite_files(&db_path);
    // SeaORM(sqlx-sqlite)のURL経由の接続では`?mode=rwc`でファイル作成を
    // 有効にする(sqlxの`create_if_missing(true)`相当)。
    let url = format!("sqlite://{}?mode=rwc", db_path.to_string_lossy());
    let mut options = ConnectOptions::new(url);
    // 仮想スクロール中はサムネイル/ページ取得と並行して認証(セッション
    // 検証)クエリも飛ぶため、接続数が少ないと(SQLiteはWALモードでも
    // 書き込みは直列化されるが、読み取りは複数接続で並行できる)待ち行列に
    // なりやすい。
    options.max_connections(16).sqlx_logging(false);
    let db = Database::connect(options).await?;

    // WALモード・busy_timeoutはPRAGMAで設定する(接続オプションに専用APIが
    // 無いため)。
    db.execute_unprepared("PRAGMA journal_mode = WAL;").await?;
    db.execute_unprepared("PRAGMA busy_timeout = 10000;").await?;

    init_schema(&db).await?;
    migrate_add_users_theme_column(&db).await?;
    migrate_add_tasks_result_columns(&db).await?;
    migrate_add_tasks_skip_known_listing_column(&db).await?;
    migrate_add_tasks_last_failed_items_column(&db).await?;
    migrate_add_tasks_use_page_cache_column(&db).await?;
    migrate_add_viewer_settings_progress_columns(&db).await?;
    migrate_add_app_settings_proxy_columns(&db).await?;
    migrate_add_app_settings_ytdlp_columns(&db).await?;
    migrate_add_app_settings_folder_template_column(&db).await?;
    migrate_add_external_download_columns(&db).await?;
    migrate_add_app_settings_proxy_pool_columns(&db).await?;
    migrate_add_tasks_unavailable_columns(&db).await?;
    migrate_add_tasks_enabled_column(&db).await?;
    add_column_if_missing(&db, "plugin_settings", "library_grouping", "TEXT").await?;
    migrate_backfill_user_permissions_for_existing_users(&db).await?;
    // WAL/SHMはSQLiteが必要になった時点で作るため、開いた後にも絞り直す。
    crate::secure_fs::restrict_sqlite_files(&db_path);
    Ok(db)
}

/// テストからインメモリDBにスキーマを用意するための入口。
/// 本体の`connect()`と同じ`init_schema`を使う。
#[cfg(test)]
pub async fn test_db() -> Db {
    let db = Database::connect("sqlite::memory:")
        .await
        .expect("in-memory sqlite should connect");
    init_schema(&db).await.expect("schema init should not fail in tests");
    migrate_add_users_theme_column(&db)
        .await
        .expect("theme column migration should not fail in tests");
    migrate_add_tasks_result_columns(&db)
        .await
        .expect("tasks result columns migration should not fail in tests");
    migrate_add_tasks_skip_known_listing_column(&db)
        .await
        .expect("tasks skip_known_listing column migration should not fail in tests");
    migrate_add_tasks_last_failed_items_column(&db)
        .await
        .expect("tasks last_failed_items column migration should not fail in tests");
    migrate_add_tasks_use_page_cache_column(&db)
        .await
        .expect("tasks use_page_cache column migration should not fail in tests");
    migrate_add_viewer_settings_progress_columns(&db)
        .await
        .expect("viewer_settings progress columns migration should not fail in tests");
    migrate_add_app_settings_proxy_columns(&db)
        .await
        .expect("app_settings proxy columns migration should not fail in tests");
    migrate_add_app_settings_ytdlp_columns(&db)
        .await
        .expect("app_settings yt-dlp columns migration should not fail in tests");
    migrate_add_app_settings_folder_template_column(&db)
        .await
        .expect("app_settings folder template column migration should not fail in tests");
    migrate_add_external_download_columns(&db)
        .await
        .expect("external download columns migration should not fail in tests");
    migrate_add_app_settings_proxy_pool_columns(&db)
        .await
        .expect("app_settings proxy pool columns migration should not fail in tests");
    migrate_add_tasks_enabled_column(&db)
        .await
        .expect("tasks enabled column migration should not fail in tests");
    migrate_add_tasks_unavailable_columns(&db)
        .await
        .expect("tasks unavailable columns migration should not fail in tests");
    migrate_backfill_user_permissions_for_existing_users(&db)
        .await
        .expect("user_permissions backfill migration should not fail in tests");
    db
}

async fn exec(db: &Db, sql: &str) -> Result<(), DbErr> {
    db.execute_unprepared(sql).await?;
    Ok(())
}

/// `users`テーブルへの`theme`列の追加(表示テーマをlocalStorageではなく
/// アカウントに紐づけて保存するため。端末やアクセス元URL(localhost/LAN IP/
/// Tailscaleホスト名等)が変わってもlocalStorageは共有されず設定が
/// リセットされて見えていた問題への対応)。
/// `CREATE TABLE IF NOT EXISTS`は既存テーブルへの列追加はしてくれない
/// ため、起動のたびに列の有無を確認し、無ければ`ALTER TABLE`で追加する。
async fn migrate_add_users_theme_column(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(users)",
        ))
        .await?;
    let has_theme = columns
        .iter()
        .any(|row| row.try_get::<String>("", "name").map(|n| n == "theme").unwrap_or(false));
    if !has_theme {
        exec(db, "ALTER TABLE users ADD COLUMN theme TEXT NOT NULL DEFAULT 'light'").await?;
    }
    Ok(())
}

/// `tasks`テーブルへの`last_succeeded`/`last_failed`/`last_skipped`列の追加。
/// これまで実行結果は`last_result`(自由記述文字列、例:「成功3件 / スキップ0件
/// / 失敗1件」)しか持たず、UI側がこの文字列を正規表現でパースして「失敗が
/// あるか」を判定していた(表示文言を変えるとロジックが黙って壊れる)。
/// 件数を構造化フィールドとして別途持たせ、UI側の判定はこちらを見るように
/// 改める(`last_result`自体は表示用の要約として引き続き使う)。
async fn migrate_add_tasks_result_columns(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(tasks)",
        ))
        .await?;
    let has_column = |name: &str| {
        columns
            .iter()
            .any(|row| row.try_get::<String>("", "name").map(|n| n == name).unwrap_or(false))
    };
    if !has_column("last_succeeded") {
        exec(db, "ALTER TABLE tasks ADD COLUMN last_succeeded INTEGER").await?;
    }
    if !has_column("last_failed") {
        exec(db, "ALTER TABLE tasks ADD COLUMN last_failed INTEGER").await?;
    }
    if !has_column("last_skipped") {
        exec(db, "ALTER TABLE tasks ADD COLUMN last_skipped INTEGER").await?;
    }
    Ok(())
}

/// `tasks`テーブルへの`skip_known_listing`列の追加(一覧巡回中に既知の
/// URLばかりのページへ到達した時点で打ち切るオプション)。
async fn migrate_add_tasks_skip_known_listing_column(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(tasks)",
        ))
        .await?;
    let has_column = columns.iter().any(|row| {
        row.try_get::<String>("", "name")
            .map(|n| n == "skip_known_listing")
            .unwrap_or(false)
    });
    if !has_column {
        exec(
            db,
            "ALTER TABLE tasks ADD COLUMN skip_known_listing INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
    }
    Ok(())
}

/// `tasks`テーブルへの`last_failed_items`列の追加(直近実行で失敗した
/// 項目の一覧をURL付きで構造化保持する。JSON文字列として保存し、
/// `tasks::FailedTaskItem`とシリアライズ/デシリアライズする。既存行は
/// 空配列扱いになる(過去の失敗の遡及はしない)。UI側が失敗項目ごとに
/// 「除外する」操作を出せるようにするため、`last_result`のような自由
/// 記述文字列ではなくURLを保持できる構造化データが必要になった)。
async fn migrate_add_tasks_last_failed_items_column(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(tasks)",
        ))
        .await?;
    let has_column = columns.iter().any(|row| {
        row.try_get::<String>("", "name")
            .map(|n| n == "last_failed_items")
            .unwrap_or(false)
    });
    if !has_column {
        exec(
            db,
            "ALTER TABLE tasks ADD COLUMN last_failed_items TEXT NOT NULL DEFAULT '[]'",
        )
        .await?;
    }
    Ok(())
}

/// `tasks`テーブルへの`use_page_cache`列の追加(一覧巡回中に実際に
/// ネットワークから取得したページをキャッシュし、次回以降は同じページ
/// 番号をキャッシュから読み込むオプション。`crates/fetchtrove`側の
/// `BatchDownloader`(出力先フォルダごとのSQLite)にページ内容自体は
/// 保存するため、ここではタスクごとのON/OFFフラグのみを持つ)。
async fn migrate_add_tasks_use_page_cache_column(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(tasks)",
        ))
        .await?;
    let has_column = columns.iter().any(|row| {
        row.try_get::<String>("", "name")
            .map(|n| n == "use_page_cache")
            .unwrap_or(false)
    });
    if !has_column {
        exec(
            db,
            "ALTER TABLE tasks ADD COLUMN use_page_cache INTEGER NOT NULL DEFAULT 0",
        )
        .await?;
    }
    Ok(())
}

/// `app_settings`テーブルへのプロキシ設定列の追加(管理者が設定画面から、すべての
/// 外部通信に使うプロキシを設定できるようにするため)。既存行はすべてNULL
/// (=画面からは未設定。環境変数`FETCHTROVE_PROXY`等があればそちらに従う)。
/// パスワードはプロキシへの接続に使うため、ハッシュ化せずそのまま保存する
/// (管理者専用のAPIからも返さない)。
async fn migrate_add_app_settings_proxy_columns(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(app_settings)",
        ))
        .await?;
    let existing: Vec<String> = columns
        .iter()
        .filter_map(|row| row.try_get::<String>("", "name").ok())
        .collect();
    for column in ["proxy_url", "proxy_username", "proxy_password", "no_proxy"] {
        if !existing.iter().any(|name| name == column) {
            exec(db, &format!("ALTER TABLE app_settings ADD COLUMN {column} TEXT")).await?;
        }
    }
    Ok(())
}

/// `app_settings`テーブルへの`ytdlp_max_height`列の追加(yt-dlpで取得する動画の
/// 画質の上限。NULLなら上限なし=最高画質)。
async fn migrate_add_app_settings_ytdlp_columns(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(app_settings)",
        ))
        .await?;
    let exists = columns
        .iter()
        .filter_map(|row| row.try_get::<String>("", "name").ok())
        .any(|name| name == "ytdlp_max_height");
    if !exists {
        exec(db, "ALTER TABLE app_settings ADD COLUMN ytdlp_max_height INTEGER").await?;
    }
    Ok(())
}

/// `app_settings`テーブルへの`default_folder_template`列の追加(保存先フォルダの
/// テンプレートの既定値。NULLなら組み込みの既定値)。
async fn migrate_add_app_settings_folder_template_column(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(app_settings)",
        ))
        .await?;
    let exists = columns
        .iter()
        .filter_map(|row| row.try_get::<String>("", "name").ok())
        .any(|name| name == "default_folder_template");
    if !exists {
        exec(db, "ALTER TABLE app_settings ADD COLUMN default_folder_template TEXT").await?;
    }
    Ok(())
}

/// `table`に`column`が無ければ`ALTER TABLE table ADD COLUMN column definition`で追加する。
async fn add_column_if_missing(db: &Db, table: &str, column: &str, definition: &str) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            format!("PRAGMA table_info({table})"),
        ))
        .await?;
    let exists = columns
        .iter()
        .filter_map(|row| row.try_get::<String>("", "name").ok())
        .any(|name| name == column);
    if !exists {
        exec(db, &format!("ALTER TABLE {table} ADD COLUMN {column} {definition}")).await?;
    }
    Ok(())
}

/// 外部リンク(Mega等)をデブリッドサービス経由でダウンロードする機能の列の追加:
/// タスクごとの「スクレイピング時にダウンロードする」設定と、サーバー全体の
/// デブリッドサービスの設定(サービス名・APIキー。APIキーはサービスへの認証に
/// 使うため、ハッシュ化せずそのまま保存する。APIからは返さない)。
async fn migrate_add_external_download_columns(db: &Db) -> Result<(), DbErr> {
    add_column_if_missing(db, "tasks", "download_external_links", "INTEGER NOT NULL DEFAULT 0").await?;
    add_column_if_missing(db, "app_settings", "debrid_service", "TEXT").await?;
    add_column_if_missing(db, "app_settings", "debrid_api_key", "TEXT").await?;
    Ok(())
}

/// タスクの有効/無効の列の追加。既存のタスクはこれまでどおり動くよう、有効にしておく。
async fn migrate_add_tasks_enabled_column(db: &Db) -> Result<(), DbErr> {
    add_column_if_missing(db, "tasks", "enabled", "INTEGER NOT NULL DEFAULT 1").await
}

/// 直近実行で「取得待ち」(取得元にまだ本体が無い。失敗とは区別する)だった件数と
/// 項目の一覧(`last_failed_items`と同じくJSON文字列)の列の追加。
async fn migrate_add_tasks_unavailable_columns(db: &Db) -> Result<(), DbErr> {
    add_column_if_missing(db, "tasks", "last_unavailable", "INTEGER").await?;
    add_column_if_missing(db, "tasks", "last_unavailable_items", "TEXT NOT NULL DEFAULT '[]'").await?;
    Ok(())
}

/// 複数のプロキシを使い分ける機能の列の追加: 同時実行数の上限をプロキシごとに数えるか
/// (`0`ならホスト全体の合計)と、WebShareのAPIキー・そこから取得したプロキシの一覧
/// (認証情報を含むURLを改行区切りで。起動時にAPIへ届かなくても前回の一覧で通信できる
/// よう保存しておく)・取得日時。APIキーとプロキシの認証情報は接続に使うため、ハッシュ化
/// せずそのまま保存する(APIからは返さない)。
async fn migrate_add_app_settings_proxy_pool_columns(db: &Db) -> Result<(), DbErr> {
    add_column_if_missing(
        db,
        "app_settings",
        "per_proxy_concurrency",
        "INTEGER NOT NULL DEFAULT 0",
    )
    .await?;
    add_column_if_missing(db, "app_settings", "webshare_api_key", "TEXT").await?;
    add_column_if_missing(db, "app_settings", "webshare_proxies", "TEXT").await?;
    add_column_if_missing(db, "app_settings", "webshare_fetched_at", "TEXT").await?;
    // 一覧のページを先読みする数の上限(NULLなら既定値)。
    add_column_if_missing(db, "app_settings", "listing_prefetch", "INTEGER").await?;
    // 全ホスト合計の同時リクエスト数の上限(NULLなら起動時の値)。
    add_column_if_missing(db, "app_settings", "max_requests", "INTEGER").await?;
    // 非公開のリポジトリからプラグインを導入するための、GitHubのアクセストークン。APIへの
    // 認証に使うため、ハッシュ化せずそのまま保存する(APIからは返さない)。
    add_column_if_missing(db, "app_settings", "github_token", "TEXT").await?;
    Ok(())
}

/// `viewer_settings`テーブルへの`last_read_page`/`completed_at`列の追加
/// (読書進捗の記録: 何ページまで読んだか・読了した日時)。既存行はどちらも
/// NULL(=未読)として扱われる。
async fn migrate_add_viewer_settings_progress_columns(db: &Db) -> Result<(), DbErr> {
    let columns = db
        .query_all_raw(Statement::from_string(
            db.get_database_backend(),
            "PRAGMA table_info(viewer_settings)",
        ))
        .await?;
    let has_column = |name: &str| {
        columns
            .iter()
            .any(|row| row.try_get::<String>("", "name").map(|n| n == name).unwrap_or(false))
    };
    if !has_column("last_read_page") {
        exec(db, "ALTER TABLE viewer_settings ADD COLUMN last_read_page INTEGER").await?;
    }
    if !has_column("completed_at") {
        exec(db, "ALTER TABLE viewer_settings ADD COLUMN completed_at INTEGER").await?;
    }
    Ok(())
}

/// 既存ユーザーへ、機能ごとの権限([`crate::permissions`])のうち今まで
/// 全ログインユーザーが使えていた3種(タスク/お気に入り等/APIトークン)を
/// 一度だけ一括付与する。一度実行済みなら以降は何もしない
/// (`user_permissions_backfill`テーブルの`done`フラグで判定)。これが
/// 無いと、管理者が意図的にチェックを外したユーザーの権限が次回起動時に
/// 復活してしまう(冪等な`ALTER TABLE`系マイグレーションと違い、これは
/// 「ユーザーが変更した可能性のあるデータ」を扱うため一度きりにする必要が
/// ある)。
async fn migrate_backfill_user_permissions_for_existing_users(db: &Db) -> Result<(), DbErr> {
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS user_permissions_backfill (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            done INTEGER NOT NULL DEFAULT 0
        )",
    )
    .await?;

    let already_done = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT done FROM user_permissions_backfill WHERE id = 1",
        ))
        .await?
        .map(|row| row.try_get::<i64>("", "done").unwrap_or(0) != 0)
        .unwrap_or(false);
    if already_done {
        return Ok(());
    }

    crate::permissions::backfill_defaults_for_all_existing_users(db).await?;
    exec(
        db,
        "INSERT INTO user_permissions_backfill (id, done) VALUES (1, 1)
         ON CONFLICT(id) DO UPDATE SET done = 1",
    )
    .await?;
    Ok(())
}

async fn init_schema(db: &Db) -> Result<(), DbErr> {
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS users (
            id TEXT PRIMARY KEY,
            username TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            is_admin INTEGER NOT NULL DEFAULT 0,
            must_change_password INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            theme TEXT NOT NULL DEFAULT 'light'
        )",
    )
    .await?;

    exec(
        db,
        "CREATE TABLE IF NOT EXISTS sessions (
            token TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            expires_at INTEGER NOT NULL
        )",
    )
    .await?;

    exec(
        db,
        "CREATE TABLE IF NOT EXISTS favorites (
            id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            dir TEXT NOT NULL,
            title_query TEXT NOT NULL DEFAULT '',
            tag_filters TEXT NOT NULL DEFAULT '[]',
            sort_key TEXT NOT NULL,
            sort_order TEXT NOT NULL,
            created_at INTEGER NOT NULL
        )",
    )
    .await?;
    // `favorites::list`が`user_id`で毎回絞り込むため(主キーは`id`で
    // `user_id`には索引が無かった)。
    exec(
        db,
        "CREATE INDEX IF NOT EXISTS idx_favorites_user_id ON favorites(user_id)",
    )
    .await?;

    exec(
        db,
        "CREATE TABLE IF NOT EXISTS ratings (
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            path TEXT NOT NULL,
            rating INTEGER NOT NULL,
            PRIMARY KEY (user_id, path)
        )",
    )
    .await?;

    exec(
        db,
        "CREATE TABLE IF NOT EXISTS tasks (
            id TEXT PRIMARY KEY,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            name TEXT NOT NULL,
            url TEXT NOT NULL,
            output_dir TEXT NOT NULL,
            force INTEGER NOT NULL DEFAULT 0,
            auto_run INTEGER NOT NULL DEFAULT 0,
            skip_known_listing INTEGER NOT NULL DEFAULT 0,
            use_page_cache INTEGER NOT NULL DEFAULT 0,
            interval_minutes INTEGER NOT NULL DEFAULT 60,
            last_run_at INTEGER,
            last_result TEXT,
            last_succeeded INTEGER,
            last_failed INTEGER,
            last_skipped INTEGER,
            last_failed_items TEXT NOT NULL DEFAULT '[]',
            created_at INTEGER NOT NULL
        )",
    )
    .await?;
    // `tasks::list`/`due_for_auto_run`が`user_id`で毎回絞り込むため
    // (主キーは`id`で`user_id`には索引が無かった)。
    exec(db, "CREATE INDEX IF NOT EXISTS idx_tasks_user_id ON tasks(user_id)").await?;

    // 404等で恒久的に失敗するURLをユーザーごとに除外登録する
    // (`excluded_urls.rs`参照)。タスクをまたいでURL単位でグローバルに
    // 効くため、`tasks`には紐付けない独立テーブルにしている。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS excluded_urls (
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            url TEXT NOT NULL,
            reason TEXT,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (user_id, url)
        )",
    )
    .await?;

    exec(
        db,
        "CREATE TABLE IF NOT EXISTS viewer_settings (
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            path TEXT NOT NULL,
            spread_mode TEXT NOT NULL,
            rail_pos TEXT NOT NULL,
            rtl INTEGER NOT NULL,
            cover_alone INTEGER NOT NULL,
            rail_collapsed INTEGER NOT NULL,
            last_read_page INTEGER,
            completed_at INTEGER,
            PRIMARY KEY (user_id, path)
        )",
    )
    .await?;

    // アカウント作成用の使い捨てURL(初回起動時の管理者作成 / 管理者が
    // 発行する招待URLの両方で使う)。作成者を紐づける列は持たない
    // (bootstrap時点ではまだ管理者アカウント自体が存在しないため)。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS invite_tokens (
            token TEXT PRIMARY KEY,
            is_admin INTEGER NOT NULL DEFAULT 0,
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        )",
    )
    .await?;

    // 外部からのAPI操作用のアクセストークン。`id`(非秘匿、一覧/削除の参照用)
    // と`token`(秘匿、実際のBearerトークン本体)を分けているのは、一覧
    // 画面がトークン本体を再表示せずに済むようにするため(発行時に1回だけ
    // 見せて、以降はDBに残っていても画面には出さない)。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS api_tokens (
            id TEXT PRIMARY KEY,
            token TEXT NOT NULL UNIQUE,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            name TEXT NOT NULL DEFAULT '',
            created_at INTEGER NOT NULL,
            last_used_at INTEGER
        )",
    )
    .await?;

    // 機能ごとのON/OFF権限(`crate::permissions`参照)。加算方式(許可リスト)
    // で、明示的に付与された行だけが有効になる。`is_admin=true`のユーザーは
    // このテーブルの中身に関わらず常に全権限を持つ扱いにする(アプリ層)。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS user_permissions (
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            permission TEXT NOT NULL,
            PRIMARY KEY (user_id, permission)
        )",
    )
    .await?;

    // ユーザーごとではなく、サーバー全体で1つだけ持つ設定。`id`は常に1固定
    // (`CHECK`で単一行に強制する)。今のところダウンロードのリクエスト間隔
    // だけだが、将来増える可能性があるため専用テーブルにしている。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS app_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            min_interval_ms INTEGER NOT NULL DEFAULT 1000
        )",
    )
    .await?;

    // プラグインごとの設定(`plugin_settings.rs`)。サーバー全体で共有する。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS plugin_settings (
            plugin_name TEXT PRIMARY KEY,
            folder_template TEXT,
            library_grouping TEXT
        )",
    )
    .await?;

    // 外部リンク(Mega等)のデブリッドサービス経由のダウンロード状況
    // (`external_downloads.rs`)。同じリンクは作品をまたいで1回だけ落とす。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS external_downloads (
            link_url TEXT PRIMARY KEY,
            work_path TEXT NOT NULL,
            status TEXT NOT NULL,
            file_path TEXT,
            file_name TEXT,
            file_size INTEGER,
            error TEXT,
            updated_at INTEGER NOT NULL
        )",
    )
    .await?;

    // ゴミ箱の台帳(`trash.rs`)。ファイルは許可ルート直下の`.fetchtrove-trash`にある。
    // `kind`は'work' | 'page'、`state`は'moving' | 'stored' | 'restoring' | 'purging'。
    // 作品・ゴミ箱と同じく全ユーザー共通で、削除した人が消えても残す。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS trash_items (
            id TEXT PRIMARY KEY,
            kind TEXT NOT NULL,
            original_path TEXT NOT NULL,
            title TEXT NOT NULL,
            trash_dir TEXT NOT NULL,
            stored_name TEXT,
            position INTEGER,
            parent_id TEXT,
            bytes INTEGER NOT NULL DEFAULT 0,
            deleted_by TEXT,
            deleted_at INTEGER NOT NULL,
            state TEXT NOT NULL,
            restore_path TEXT,
            urls TEXT NOT NULL DEFAULT '[]'
        )",
    )
    .await?;

    // 途中のフォルダの改名(`trash/folder_rename.rs`)。終われば消す。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS folder_renames (
            id TEXT PRIMARY KEY,
            from_path TEXT NOT NULL,
            to_path TEXT NOT NULL
        )",
    )
    .await?;

    // 削除した作品の、再収集しないURL(`blocked_urls.rs`)。完全に削除した後も残すため、
    // `trash_items`は参照しない。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS blocked_urls (
            url TEXT NOT NULL,
            trash_id TEXT NOT NULL,
            title TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (url, trash_id)
        )",
    )
    .await?;

    // ドメイン別の通信設定(`domain_settings.rs`)。サーバー全体で共有する。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS domain_settings (
            pattern TEXT PRIMARY KEY,
            min_interval_ms INTEGER,
            concurrency INTEGER
        )",
    )
    .await?;

    // SSO(OpenID Connect)の設定(1行だけ)と、外部のアカウントとの連携(`sso.rs`)。
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS sso_settings (
            id INTEGER PRIMARY KEY CHECK (id = 1),
            enabled INTEGER NOT NULL,
            display_name TEXT NOT NULL,
            issuer TEXT NOT NULL,
            client_id TEXT NOT NULL,
            client_secret TEXT NOT NULL,
            auto_create INTEGER NOT NULL
        )",
    )
    .await?;
    exec(
        db,
        "CREATE TABLE IF NOT EXISTS sso_identities (
            issuer TEXT NOT NULL,
            subject TEXT NOT NULL,
            user_id TEXT NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            label TEXT NOT NULL,
            created_at INTEGER NOT NULL,
            PRIMARY KEY (issuer, subject),
            UNIQUE (issuer, user_id)
        )",
    )
    .await?;

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 改名前から使っている環境のDBを、更新後も中身ごと使い続けること。
    #[tokio::test]
    async fn the_db_from_before_the_rename_keeps_being_used() {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("fetchtrove-legacy-db-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(db_path(&dir), dir.join(DB_FILE), "新しい環境では新しい名前で作ること");

        let db = connect(&dir).await.unwrap();
        crate::users::create(&db, "alice", "password123", false).await.unwrap();
        db.close().await.unwrap();
        std::fs::rename(dir.join(DB_FILE), dir.join(LEGACY_DB_FILE)).unwrap();

        let db = connect(&dir).await.unwrap();
        assert!(crate::users::find_by_username(&db, "alice").await.unwrap().is_some());
        db.close().await.unwrap();
        assert!(!dir.join(DB_FILE).exists(), "空のDBを新しく作らないこと");

        // 新しい名前のDBがあれば、旧名のDBは見ない。
        std::fs::write(dir.join(DB_FILE), b"").unwrap();
        assert_eq!(db_path(&dir), dir.join(DB_FILE));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// 一度backfillが完了した後は、管理者が意図的に空にした権限を
    /// 再実行(=次回起動)で復活させないこと。
    #[tokio::test]
    async fn the_permissions_backfill_does_not_undo_an_admin_clearing_permissions_after_it_ran_once() {
        let db = test_db().await;
        let user = crate::users::create(&db, "alice", "password123", false).await.unwrap();

        crate::permissions::replace_for_user(&db, &user.id, &[]).await.unwrap();
        migrate_backfill_user_permissions_for_existing_users(&db).await.unwrap();

        assert!(
            crate::permissions::list_for_user(&db, &user.id)
                .await
                .unwrap()
                .is_empty(),
            "backfillは一度実行済みなので、意図的に空にした権限を復活させないこと"
        );
    }

    /// プロキシ列が無い旧スキーマの`app_settings`(既存のDB)へ列が追加され、既存の値が
    /// 保たれること。2回実行しても壊れないこと。
    #[tokio::test]
    async fn the_proxy_columns_are_added_to_a_legacy_app_settings_table() {
        let db = Database::connect("sqlite::memory:").await.unwrap();
        exec(
            &db,
            "CREATE TABLE app_settings (id INTEGER PRIMARY KEY CHECK (id = 1), min_interval_ms INTEGER NOT NULL DEFAULT 1000)",
        )
        .await
        .unwrap();
        exec(&db, "INSERT INTO app_settings (id, min_interval_ms) VALUES (1, 2500)")
            .await
            .unwrap();

        migrate_add_app_settings_proxy_columns(&db).await.unwrap();
        migrate_add_app_settings_proxy_columns(&db).await.unwrap();

        exec(&db, "UPDATE app_settings SET proxy_url = 'http://p:1', no_proxy = 'x'")
            .await
            .unwrap();
        let row = db
            .query_one_raw(Statement::from_string(
                db.get_database_backend(),
                "SELECT min_interval_ms, proxy_url, proxy_username, proxy_password, no_proxy FROM app_settings",
            ))
            .await
            .unwrap()
            .unwrap();
        assert_eq!(row.try_get::<i64>("", "min_interval_ms").unwrap(), 2500);
        assert_eq!(row.try_get::<String>("", "proxy_url").unwrap(), "http://p:1");
        assert!(row.try_get::<Option<String>>("", "proxy_username").unwrap().is_none());
        assert_eq!(row.try_get::<String>("", "no_proxy").unwrap(), "x");
    }

    /// 実際に`connect`した結果、DBとWAL/SHMが所有者専用(0600)になること。以前の起動で
    /// 0644のまま作られてしまった既存のDBも、起動時に絞り直されること。
    #[cfg(unix)]
    #[tokio::test]
    async fn connect_makes_the_db_and_its_wal_and_shm_owner_only_even_for_an_existing_world_readable_db() {
        use std::os::unix::fs::PermissionsExt;

        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("fetchtrove-db-perms-{}-{nanos}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mode = |name: &str| std::fs::metadata(dir.join(name)).unwrap().permissions().mode() & 0o777;

        // 旧バージョンが作った、誰でも読めるDB(空のファイル)を用意する。
        let db_file = dir.join("fetchtrove-web.db");
        std::fs::write(&db_file, b"").unwrap();
        std::fs::set_permissions(&db_file, std::fs::Permissions::from_mode(0o644)).unwrap();

        let db = connect(&dir).await.unwrap();
        // 書き込みをしてWAL/SHMを確実に作らせる。
        exec(&db, "CREATE TABLE IF NOT EXISTS perms_probe (id INTEGER)")
            .await
            .unwrap();
        exec(&db, "INSERT INTO perms_probe VALUES (1)").await.unwrap();

        assert_eq!(mode("fetchtrove-web.db"), 0o600);
        assert!(
            dir.join("fetchtrove-web.db-wal").exists(),
            "WALモードなのでWALができているはず"
        );
        assert_eq!(mode("fetchtrove-web.db-wal"), 0o600);
        assert_eq!(mode("fetchtrove-web.db-shm"), 0o600);

        drop(db);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
