//! `fetchtrove` の検索/閲覧/ダウンロードをブラウザから行うためのAPI
//! サーバー(axum)。フロントエンド(React/Vite, `fetchtrove-web-ui/`)からは
//! `/api/*` を叩く。`apps/fetchtrove-web-ui/dist` があればそれを静的配信し、単一の
//! バイナリだけでも動く(開発時はViteの dev server + プロキシを使う)。
//!
//! Windowsでもコンソールウィンドウを出す(`windows_subsystem = "windows"`は
//! 使わない)。起動直後にエラーで終了した場合でも、ウィンドウが無いと
//! 何が起きたか一切分からず終了コードすら確認しづらいため。
//! ログの出力先は`logging.rs`参照。

mod api_tokens;
mod app_settings;
mod auth;
mod blocked_urls;
mod command_queue;
mod creator_icons;
mod db;
mod domain_settings;
mod downloader_registry;
mod excluded_urls;
mod external_downloads;
mod favorites;
mod handlers;
mod invite_tokens;
mod library_rescan;
mod library_roots;
mod logging;
mod login_rate_limit;
mod mime;
mod opds;
mod openapi;
mod path_records;
mod permissions;
mod plugin_settings;
mod range;
mod ratings;
mod router;
mod secure_fs;
mod session;
mod settings;
mod sso;
mod state;
mod task_runner;
mod task_runtime;
mod tasks;
mod tools_runtime;
mod trash;
mod url_safety;
mod users;
mod webshare_sync;
mod worker;
mod zip_cache;

use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::{HeaderValue, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum_embed::{FallbackBehavior, ServeEmbed};
use tower::Layer;
use tower_http::compression::CompressionLayer;
use tower_http::compression::predicate::{DefaultPredicate, NotForContentType, Predicate};
use tower_http::set_header::SetResponseHeaderLayer;
use utoipa::OpenApi;
use utoipa_swagger_ui::SwaggerUi;

use auth::AdminUser;
use library_roots::LibraryRoots;
use login_rate_limit::LoginRateLimiter;
use state::AppState;
use task_runtime::TaskRuntime;

/// 実行ファイル自身の場所。DB/ログの既定保存先(`default_data_dir()`)の
/// 基準に使う(`FETCHTROVE_DATA_DIR`の影響を受けない)。
fn default_plugins_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(|p| p.to_path_buf()))
        .unwrap_or_else(|| PathBuf::from("."))
}

/// プラグイン(`.wasm`)を実際に探索するディレクトリ。配布物の直下に
/// 並べると雑多になるため`plugins/`サブフォルダにまとめる。
/// `FETCHTROVE_PLUGINS_DIR`環境変数で上書きできる(`cargo run`時は
/// `.cargo/config.toml`でプラグインのビルド成果物(`scripts/build-plugins.sh`
/// の出力先)を指すよう設定済み)。
fn default_plugins_scan_dir() -> PathBuf {
    std::env::var("FETCHTROVE_PLUGINS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_plugins_dir().join("plugins"))
}

/// DB・ログ・初回パスワードファイルなど、永続データの保存先。
/// `FETCHTROVE_DATA_DIR`環境変数で上書きできる(未設定なら
/// `default_plugins_dir()`と同じ「実行ファイルの隣」)。
///
/// 本番デプロイ(exeをコピーして単体で動かす)では未設定のままでよいが、
/// `cargo run`での開発時は実行ファイルが`target/debug`配下に置かれるため、
/// `cargo clean`でDBごと消えてしまう。開発時は`.cargo/config.toml`で
/// この環境変数を`target/`の外(`.dev-data/`)に向けておくことでこれを防ぐ。
fn default_data_dir() -> PathBuf {
    std::env::var("FETCHTROVE_DATA_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| default_plugins_dir())
}

/// ビルド済みフロントエンド(`npm run build` の出力、`fetchtrove-web-ui/dist`)。
/// `rust_embed`はデバッグビルドでは実行時にこのフォルダをディスクから
/// 直接読み(`debug-embed` featureは有効にしていない)、リリースビルドでは
/// バイナリに埋め込む。これにより本番配布は実行ファイル1つで完結しつつ、
/// `cargo run`での開発時は今まで通りディスク上のファイルを見に行くため、
/// フロントエンド開発時のVite dev serverのフローには影響しない。
#[derive(rust_embed::RustEmbed, Clone)]
#[folder = "../fetchtrove-web-ui/dist"]
struct FrontendAssets;

/// `users`テーブルが空(=まだ誰もアカウントを作っていない)なら、管理者
/// アカウントを作るための使い捨てURLを発行して案内する。自己登録は無いため、
/// これが無いと誰もログインできるアカウントを作れなくなる。
///
/// ユーザー名・パスワードをこちらで決めて表示するのではなく、URLを踏んだ
/// 側が自分でID/パスワードを設定する方式にしている(URLさえ発行できれば、
/// 管理者が他ユーザーを招待する場合とまったく同じ仕組みを使い回せるため。
/// `handlers/setup.rs`/`handlers/invites.rs`参照)。
///
/// サーバーを複数回再起動しても(まだ誰も使っていなければ)同じURLを
/// 使い回す。毎回新しいURLを発行してしまうと、前回表示したURLを控えていた
/// 操作者が混乱するため。
async fn bootstrap_setup_link_if_needed(
    db: &crate::db::Db,
    data_dir: &std::path::Path,
    port: u16,
) -> anyhow::Result<()> {
    if !users::list(db).await?.is_empty() {
        return Ok(());
    }

    // E2Eテスト用の抜け道: 毎回同じ固定パスワードで直接管理者アカウントを
    // 作ってしまう(URLを踏む手間を挟まず決定論的にログインするため)。
    // 通常運用では設定しない想定(`e2e/paths.ts`のBOOTSTRAP_ADMIN_PASSWORD参照)。
    if let Ok(password) = std::env::var("FETCHTROVE_BOOTSTRAP_ADMIN_PASSWORD") {
        users::create(db, "admin", &password, true)
            .await
            .map_err(|e| anyhow::anyhow!(e))?;
        return Ok(());
    }

    let existing = invite_tokens::list_valid(db).await?.into_iter().find(|t| t.is_admin);
    let token = match existing {
        Some(t) => t.token,
        None => invite_tokens::create(db, true).await?,
    };
    let url = format!("http://localhost:{port}/setup/{token}");
    let banner = format!(
        "\n=====================================================\n\
         初回起動: 管理者アカウントの作成が必要です\n\
         \n以下のURLを開き、管理者のユーザー名とパスワードを設定してください:\n\
         \n  {url}\n\
         \n(別の端末からアクセスする場合は「localhost」の部分をこのPCの\
         IPアドレスまたはホスト名に置き換えてください)\n\
         このURLは1回だけ使用でき、24時間で失効します。\n\
         =====================================================\n"
    );
    logging::log(&banner);
    // トークン付きのURLを含むため、所有者だけが読めるようにして書く。
    let _ = secure_fs::write_private(&data_dir.join("INITIAL_SETUP_URL.txt"), banner);
    Ok(())
}

/// このアプリが以前(SQLite化以前)使っていた、単一のグローバルJSON
/// ファイル群を、SQLiteのper-userテーブルへ一度だけ移行する。
/// `.migrated-to-sqlite`マーカーファイルで一度きりの実行を保証する。
///
/// 旧ファイルが見つかっても、ユーザーが複数(または0人)存在する場合は
/// 「どのユーザーのデータか」機械的に判断できないため、自動移行せず
/// 警告のみ出す(手動移行が必要)。
async fn migrate_legacy_json_if_needed(db: &crate::db::Db, data_dir: &std::path::Path) -> anyhow::Result<()> {
    let marker = data_dir.join(".migrated-to-sqlite");
    if marker.exists() {
        return Ok(());
    }

    let legacy_files = [
        data_dir.join("viewer-settings.json"),
        data_dir.join("scrape-tasks.json"),
        data_dir.join("library-favorites.json"),
        data_dir.join("library-ratings.json"),
    ];
    if legacy_files.iter().any(|p| p.exists()) {
        let all_users = users::list(db).await?;
        match all_users.as_slice() {
            [only_user] => {
                migrate_viewer_settings(db, &only_user.id, &legacy_files[0]).await;
                migrate_tasks(db, &only_user.id, &legacy_files[1]).await;
                migrate_favorites(db, &only_user.id, &legacy_files[2]).await;
                migrate_ratings(db, &only_user.id, &legacy_files[3]).await;
                logging::log(&format!(
                    "既存データを管理者アカウント「{}」へ移行しました。",
                    only_user.username
                ));
            }
            _ => {
                logging::log(&format!(
                    "警告: 旧バージョンのデータファイルが見つかりましたが、ユーザーが{}人存在するため\
                     どのユーザーのものか自動判定できず、移行をスキップしました。\
                     手動でSQLiteへ移す必要があります(対象ディレクトリ: {}).",
                    all_users.len(),
                    data_dir.display()
                ));
            }
        }
    }

    let _ = std::fs::write(&marker, b"1");
    Ok(())
}

async fn migrate_viewer_settings(db: &crate::db::Db, user_id: &str, path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(map) = serde_json::from_str::<std::collections::HashMap<String, settings::ViewerSettings>>(&content) else {
        logging::log(&format!(
            "警告: {} の解析に失敗したため、ビューア設定の移行をスキップしました。",
            path.display()
        ));
        return;
    };
    for (key, value) in map {
        if let Err(e) = settings::set(db, user_id, &key, value).await {
            logging::log(&format!("警告: ビューア設定の移行に失敗しました({key}): {e}"));
        }
    }
    let _ = std::fs::rename(path, path.with_extension("json.bak"));
}

async fn migrate_tasks(db: &crate::db::Db, user_id: &str, path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(list) = serde_json::from_str::<Vec<tasks::ScrapeTask>>(&content) else {
        logging::log(&format!(
            "警告: {} の解析に失敗したため、タスクの移行をスキップしました。",
            path.display()
        ));
        return;
    };
    for task in &list {
        if let Err(e) = tasks::restore(db, user_id, task).await {
            logging::log(&format!("警告: タスク「{}」の移行に失敗しました: {e}", task.name));
        }
    }
    let _ = std::fs::rename(path, path.with_extension("json.bak"));
}

async fn migrate_favorites(db: &crate::db::Db, user_id: &str, path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(list) = serde_json::from_str::<Vec<favorites::SearchFavorite>>(&content) else {
        logging::log(&format!(
            "警告: {} の解析に失敗したため、お気に入りの移行をスキップしました。",
            path.display()
        ));
        return;
    };
    for fav in &list {
        if let Err(e) = favorites::restore(db, user_id, fav).await {
            logging::log(&format!("警告: お気に入り「{}」の移行に失敗しました: {e}", fav.name));
        }
    }
    let _ = std::fs::rename(path, path.with_extension("json.bak"));
}

async fn migrate_ratings(db: &crate::db::Db, user_id: &str, path: &std::path::Path) {
    let Ok(content) = std::fs::read_to_string(path) else {
        return;
    };
    let Ok(map) = serde_json::from_str::<std::collections::HashMap<String, u8>>(&content) else {
        logging::log(&format!(
            "警告: {} の解析に失敗したため、評価の移行をスキップしました。",
            path.display()
        ));
        return;
    };
    for (path_key, rating) in map {
        if let Err(e) = ratings::set(db, user_id, &path_key, rating).await {
            logging::log(&format!("警告: 評価の移行に失敗しました({path_key}): {e}"));
        }
    }
    let _ = std::fs::rename(path, path.with_extension("json.bak"));
}

fn main() {
    // SAFETY: 非同期ランタイムを作る前なので、まだ他のスレッドは無い。
    unsafe { fetchtrove::legacy_env::adopt() };
    serve();
}

#[tokio::main]
async fn serve() {
    if let Err(err) = run().await {
        // ここに来る失敗(ポート競合等)はlogging::init()より前に起こる
        // こともあるため、`?`でmain()から素通りさせず、必ずlogging::log()
        // (コンソール+ファイル両方に書く)を経由させる。
        logging::log(&format!("致命的なエラーが発生したため終了します: {err:?}"));
        // ダブルクリックで起動した場合、このままではコンソールウィンドウが
        // 即座に閉じてしまい上のメッセージを読む間もない。何かキーが
        // 押されるまで待ってから終了する。
        eprintln!("\n何かキーを押すと終了します...");
        let mut discard = String::new();
        let _ = std::io::stdin().read_line(&mut discard);
        std::process::exit(1);
    }
}

async fn run() -> anyhow::Result<()> {
    let plugins_dir = default_plugins_scan_dir();
    let data_dir = default_data_dir();
    // データディレクトリを新規に作る場合は所有者専用(0700)にする(既存のディレクトリの権限は変えない)。
    secure_fs::create_private_dir_all(&data_dir)?;
    // worker::spawn以降、他のどのスレッド/タスクよりも先にログの初期化を
    // 済ませておく(でないと初期化前のログ行が単に失われる)。
    logging::init(&data_dir);
    // ライブラリの全文検索の索引は、索引DBから作り直せる派生物なので、ライブラリの
    // フォルダ(Windowsのドライブ上のこともある)ではなくデータフォルダに置く。
    fetchtrove::library::configure_search_index(data_dir.join("search-index"));
    let db = db::connect(&data_dir).await?;
    // 現在のリクエスト間隔設定を、プラグインの読み込み後すぐ反映できるよう
    // `worker::spawn`より前にDBから読む。
    let min_interval_ms = Arc::new(std::sync::atomic::AtomicU64::new(
        app_settings::get_min_interval_ms(&db).await?,
    ));
    // プラグインはここで全部読み込んで準備し(各プラグインから対応ドメインの一覧も
    // 読み出す)、全ワーカースレッドで1つを共有する。wasmのコンパイルは
    // 重いので、非同期ランタイムを塞がないようブロッキング用スレッドで行う。
    let plugin_manager = {
        let limits = fetchtrove::concurrency::DomainLimits::parse(
            &std::env::var("FETCHTROVE_DOMAIN_CONCURRENCY").unwrap_or_default(),
        )
        .map_err(|e| anyhow::anyhow!("FETCHTROVE_DOMAIN_CONCURRENCYの指定が不正です: {e}"))?;
        let dir = plugins_dir.clone();
        // プロキシは環境変数 FETCHTROVE_PROXY / FETCHTROVE_NO_PROXY で指定する
        // (無ければ標準の HTTP_PROXY 等)。URLが不正なら、起動時にここでエラーになる。
        // 画面(DB)で設定したプロキシ・WebShareから前回取得したプロキシがあればそれを、無ければ
        // 環境変数を使う。DBの値は保存時に検証済みだが、万一不正でも(画面から直せなくなるので)
        // 起動は止めず、無視して続ける。WebShareの一覧の取り直しは、起動後に裏で行う。
        let stored = app_settings::load_http_options(&db).await;
        // 検証はHTTPクライアントを作るため、ブロッキング用スレッドで行う(blockingクライアントは
        // 非同期コンテキストの中では作れない)。
        let http = tokio::task::spawn_blocking(move || match stored {
            Ok(options) if options.validate().is_ok() => options,
            _ => {
                logging::log("警告: 保存されているプロキシ設定が不正なため、無視します(設定画面で直してください)");
                fetchtrove::http::HttpOptions::from_env()
            }
        })
        .await?;
        // プラグインのフォルダが無くても、読めないプラグインがあっても起動する(ライブラリの
        // 閲覧・管理はプラグイン無しで使え、プラグインは管理画面から導入できる)。
        let installed_dir = data_dir.join(fetchtrove::plugin_manager::INSTALLED_DIR_NAME);
        let manager = tokio::task::spawn_blocking(move || {
            fetchtrove::plugin_manager::PluginManager::load(dir, installed_dir, limits, http)
        })
        .await??;
        Arc::new(manager)
    };
    plugin_manager.set_min_interval_ms(min_interval_ms.load(std::sync::atomic::Ordering::Relaxed));
    if plugin_manager.is_empty() {
        logging::log(
            "プラグインがありません。作品の収集にはプラグインが必要です(管理画面の「プラグイン」から導入できます)。保存済みの作品の閲覧・管理はこのまま使えます",
        );
    } else {
        logging::log(&format!("{}個のプラグインを読み込みました", plugin_manager.len()));
    }
    if let Some(proxy) = plugin_manager.proxy() {
        logging::log(&format!("プロキシ: {proxy}"));
    }
    webshare_sync::spawn_periodic(db.clone(), plugin_manager.clone());
    for plugin in plugin_manager.loaded() {
        logging::log(&format!(
            "  {} ({}): {}",
            plugin.name(),
            plugin.path().display(),
            plugin.domains().join(", ")
        ));
    }
    // `#![windows_subsystem = "windows"]`でコンソールを持たないため、`eprintln!`
    // ではここに辿り着けない(黙って一部サイトが使えなくなるだけになる)。
    // `logging::log`は常にログファイルへ書くので、管理画面のログ表示から実際に
    // 見えるようにする。
    for error in plugin_manager.load_errors() {
        logging::log(&format!(
            "警告: プラグインのロードに失敗しました ({}): {}",
            error.path.display(),
            error.message
        ));
    }
    let downloader_registry = Arc::new(downloader_registry::DownloaderRegistry::new());
    // 登録したときとはプラグインが変わっていることがあるので、正規化し直す。
    let blocked_urls = Arc::new(blocked_urls::BlockedUrls::load(&db).await?);
    {
        let (blocked_urls, plugin_manager) = (blocked_urls.clone(), plugin_manager.clone());
        tokio::task::spawn_blocking(move || blocked_urls.recanonicalize(&plugin_manager)).await?;
    }
    let cmd_tx = worker::spawn(
        plugin_manager.clone(),
        min_interval_ms.clone(),
        downloader_registry.clone(),
        &blocked_urls,
    );
    let port: u16 = std::env::var("PORT").ok().and_then(|p| p.parse().ok()).unwrap_or(8787);
    bootstrap_setup_link_if_needed(&db, &data_dir, port).await?;
    migrate_legacy_json_if_needed(&db, &data_dir).await?;
    let task_runtime = Arc::new(TaskRuntime::new());
    let library_rescan = Arc::new(library_rescan::LibraryRescanRuntime::new());
    let library_roots = Arc::new(LibraryRoots::from_env());
    let login_rate_limiter = Arc::new(LoginRateLimiter::new());
    // 前回の起動中に終わらなかった外部ファイルのダウンロードは、もう進まないので失敗にする。
    external_downloads::mark_interrupted(&db).await?;
    // 外部ツールはデータフォルダ(Dockerでは永続ボリュームの`/data`)に置き、
    // コンテナを作り直しても導入し直さずに済むようにする。
    let tools = Arc::new(tools_runtime::ToolsRuntime::new(data_dir.join("tools")));
    // プラグインが`Downloader::YtDlp`を指示した動画は、ここに導入したyt-dlpで取得する。
    plugin_manager.set_tools_dir(tools.dir().to_path_buf());
    plugin_manager.set_yt_dlp_max_height(app_settings::get_ytdlp_max_height(&db).await?);
    plugin_manager.set_listing_prefetch(app_settings::get_listing_prefetch(&db).await?);
    if let Some(limit) = app_settings::get_max_requests(&db).await? {
        plugin_manager.fetcher().set_max_requests(limit);
    }
    plugin_manager.set_default_folder_template(app_settings::get_default_folder_template(&db).await?);
    for (name, template) in plugin_settings::folder_templates(&db).await? {
        plugin_manager.set_folder_template(&name, Some(template));
    }
    // 保存時に検証済みだが、万一不正でも(画面から直せなくなるので)起動は止めない。
    if let Err(e) = plugin_manager.set_domain_rules(&domain_settings::all(&db).await?) {
        logging::log(&format!(
            "警告: 保存されているドメイン別の通信設定が不正なため、無視します: {e}"
        ));
    }
    let state = AppState {
        cmd_tx,
        downloader_registry,
        db,
        data_dir,
        task_runtime,
        library_rescan,
        library_roots,
        login_rate_limiter,
        min_interval_ms,
        plugin_manager,
        tools,
        external_downloads: Arc::new(external_downloads::ExternalDownloads::new()),
        blocked_urls,
        sso_pending: Arc::default(),
    };
    // 前回の起動中に途中で止まった削除・復元を、作品が動き始める前に片付ける。
    trash::settle_interrupted(&state).await?;

    spawn_downloader_warm_up(state.clone());
    spawn_auto_run_scheduler(state.clone());
    let state_for_swagger = state.clone();

    // `GET /api/library`は絞り込み/並び替え/ページングをサーバー側
    // (SQLへのpushdown、`handlers/library.rs`参照)で行うため、1リクエスト
    // あたりの応答は常にページ分(既定150件)に収まる。それでも他の
    // レスポンス(サムネイル以外の画像系エンドポイントを除く)も含め圧縮は
    // 有効にしておく。JSONはテキストの繰り返しが多く圧縮率が非常に高い
    // ため、gzip/brotliで転送量がさらに縮む。NDJSON進捗ストリーム
    // (`application/x-ndjson`)は圧縮器が
    // 内部でバッファリングする分だけ配信が遅延し、リアルタイム性を損なうため
    // 明示的に除外する(既定のPredicateはSSE/画像/gRPC/32byte未満を除外する
    // だけで、NDJSONは対象外のため追加する必要がある)。
    let compression = CompressionLayer::new()
        .compress_when(DefaultPredicate::new().and(NotForContentType::const_new("application/x-ndjson")));
    let api = router::build_api_router(state).layer(compression);

    // React Router (history API)のクライアントサイドルーティングのため、
    // `/library`・`/viewer` のような実ファイルが存在しないパスも
    // `index.html` を200 OKで返す(`FallbackBehavior::Ok`)。
    //
    // フロントエンドを再ビルドしても、開きっぱなしのタブ/次回アクセス時に
    // ブラウザがindex.html/バンドルを古いままキャッシュ表示し続けて
    // 「直したのに直っていないように見えない」事態を避けたいので、この
    // 静的配信(index.html・JS・CSS)だけには常に再検証させる(`ServeEmbed`
    // 自体がETagベースの304には対応しているので、無条件のno-cacheでも
    // 内容が変わっていなければ実際にはヘッダのやり取りだけで済む)。
    // ⚠️ この no-cache は静的配信にだけ適用し、`/api/*` には掛けない。
    // 特にサムネイル/ページ画像のレスポンスは同じ内容が繰り返し要求される
    // (仮想スクロールで表示のたびにDOMごと再取得されるため尚更)ので、
    // ここを no-cache にするとスクロールのたびに毎回フルで再取得/再デコード
    // することになり、動作がとても重くなる。
    let frontend_service = ServeEmbed::<FrontendAssets>::with_parameters(
        Some("index.html".to_string()),
        FallbackBehavior::Ok,
        Some("index.html".to_string()),
    );
    let static_service =
        SetResponseHeaderLayer::overriding(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"))
            .layer(frontend_service);

    // フロントエンドは常にこのサーバーと同一オリジン(devはViteのプロキシ
    // 経由、本番はこの1バイナリが静的配信)なので、CORSは元々不要だった。
    // セッションCookieを`SameSite=Lax`にした今、無意味なだけでなく
    // `permissive()`(=オリジン`*`許可)は誤解を招くため外す。
    //
    // Swagger UIはSPAのクライアントサイドルーティングと衝突しない
    // `/swagger-ui`配下に置く(`/api`とも被らない独立パス)。
    // API全体の形(エンドポイント一覧・リクエスト/レスポンスのスキーマ)が
    // そのまま見えてしまうため、未認証で誰でも閲覧できないよう管理者権限を
    // 要求する(`require_admin`ミドルウェア)。
    let swagger = Router::new()
        .merge(SwaggerUi::new("/swagger-ui").url("/api-docs/openapi.json", openapi::ApiDoc::openapi()))
        .layer(axum::middleware::from_fn_with_state(state_for_swagger, require_admin));
    let app = Router::new()
        .nest("/api", api)
        .merge(swagger)
        .fallback_service(static_service);

    // リモート(同一LAN上の他端末)からもアクセスできるよう全インターフェースで
    // 待ち受ける。ログイン機能はあるがパスワードは平文HTTPで送受信される
    // (Cookieにも`Secure`を付けていない)ため、信頼できないネットワークに
    // 直接晒さない(ファイアウォール/ルーターの外向きポート転送はしない)
    // よう運用側で注意する。
    let addr = SocketAddr::from(([0, 0, 0, 0], port));

    let listener = tokio::net::TcpListener::bind(addr).await?;
    logging::log(&format!(
        "fetchtrove-web: v{} ({})",
        env!("CARGO_PKG_VERSION"),
        env!("FETCHTROVE_GIT_HASH")
    ));
    logging::log(&format!("fetchtrove-web: listening on http://{addr}"));
    // ログイン試行のレート制限(`login_rate_limit.rs`)がIPを見る必要があるため、
    // 通常の`into_make_service()`ではなく`ConnectInfo<SocketAddr>`を
    // 各ハンドラで取れるこちらを使う。
    //
    // `with_graceful_shutdown`により、Ctrl-C等で停止要求を受けた際に新規
    // 接続の受け付けを止めつつ、処理中のHTTPレスポンス(NDJSONの進捗配信
    // ストリーム等)を完走させてから終了する。ただし実際のスクレイピング/
    // ダウンロード処理を行っているワーカースレッドプール(`worker.rs`)は
    // axumのHTTPサーバーとは別の独立したOSスレッドなので、ここでは待たない
    // (処理中のダウンロードが即座に打ち切られる点は変わらない)。
    axum::serve(listener, app.into_make_service_with_connect_info::<SocketAddr>())
        .with_graceful_shutdown(shutdown_signal())
        .await?;
    Ok(())
}

/// Ctrl-C(SIGINT相当)、Unix環境ではSIGTERMも待ち受ける。届いたら
/// ログを1行残してから返り、`axum::serve`の`with_graceful_shutdown`に
/// シャットダウン開始のトリガーを渡す。
async fn shutdown_signal() {
    let ctrl_c = async {
        tokio::signal::ctrl_c()
            .await
            .expect("Ctrl+Cハンドラの登録に失敗しました");
    };

    #[cfg(unix)]
    let terminate = async {
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERMハンドラの登録に失敗しました")
            .recv()
            .await;
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }

    logging::log("fetchtrove-web: 停止要求を受信しました。処理中のリクエストの完了を待っています...");
}

/// `/swagger-ui`・`/api-docs/openapi.json` に管理者権限を要求するための
/// ミドルウェア。API全体のエンドポイント一覧・リクエスト/レスポンスの
/// スキーマがそのまま見えてしまうため、未認証での閲覧を許さない。
/// `AdminUser`(auth.rs)のセッションCookie/Bearerトークン判定をそのまま
/// 流用する。
async fn require_admin(State(state): State<AppState>, request: Request, next: Next) -> Response {
    let (mut parts, body) = request.into_parts();
    match AdminUser::from_request_parts(&mut parts, &state).await {
        Ok(_) => next.run(Request::from_parts(parts, body)).await,
        Err(rejection) => rejection.into_response(),
    }
}

/// 全ユーザーのタスクの出力先フォルダについて、共有`BatchDownloader`を
/// バックグラウンドで先に作っておく。作成には出力先フォルダ全体の走査が
/// 伴うため、これをしないとサーバー起動後の最初のタスク実行がその分だけ
/// 待たされる(`downloader_registry`参照)。ウォームアップ中に同じフォルダへ
/// 向かうタスクが始まった場合は、ワーカー側で作成の完了を待つ。
fn spawn_downloader_warm_up(state: AppState) {
    tokio::spawn(async move {
        let all_users = match users::list(&state.db).await {
            Ok(u) => u,
            Err(e) => {
                logging::log(&format!("警告: ライブラリの事前読み込み対象の取得に失敗しました: {e}"));
                return;
            }
        };
        let mut dirs = std::collections::BTreeSet::new();
        for user in all_users {
            match tasks::list(&state.db, &user.id).await {
                Ok(user_tasks) => dirs.extend(
                    user_tasks
                        .iter()
                        .filter_map(|task| state.library_roots.resolve(&task.output_dir).ok()),
                ),
                Err(e) => logging::log(&format!(
                    "警告: ユーザー「{}」のタスク取得に失敗しました(ライブラリの事前読み込み): {e}",
                    user.username
                )),
            }
        }
        if dirs.is_empty() {
            return;
        }
        let registry = state.downloader_registry.clone();
        let _ = tokio::task::spawn_blocking(move || registry.warm_up(dirs)).await;
    });
}

/// 「自動実行」が有効なタスクを定期的に確認し、間隔が経過していれば
/// ワーカーへ投入するバックグラウンドループ。1分間隔のポーリングで
/// 十分(タスクの実行間隔は分単位の想定)なので、専用のcronは使わない。
/// タスクはユーザーごとに保存されているため、全ユーザーを走査する。
fn spawn_auto_run_scheduler(state: AppState) {
    tokio::spawn(async move {
        let mut interval = tokio::time::interval(Duration::from_secs(60));
        loop {
            interval.tick().await;
            let all_users = match users::list(&state.db).await {
                Ok(u) => u,
                Err(e) => {
                    logging::log(&format!("警告: 自動実行対象ユーザーの取得に失敗しました: {e}"));
                    continue;
                }
            };
            for user in all_users {
                let due = match tasks::due_for_auto_run(&state.db, &user.id, &state.task_runtime).await {
                    Ok(t) => t,
                    Err(e) => {
                        logging::log(&format!(
                            "警告: ユーザー「{}」の自動実行タスク取得に失敗しました: {e}",
                            user.username
                        ));
                        continue;
                    }
                };
                for task in due {
                    let Some(cancel) = state.task_runtime.try_start(&task.id) else {
                        continue;
                    };
                    let name = task.name.clone();
                    let task_id = task.id.clone();
                    let result = task_runner::spawn_run(
                        &state,
                        user.id.clone(),
                        task,
                        task_runner::RunKind::Full,
                        cancel,
                        |_event| {},
                    )
                    .await;
                    if let Err(e) = result {
                        logging::log(&format!("自動実行タスク「{name}」の起動に失敗しました: {e}"));
                        state.task_runtime.finish(&task_id);
                    }
                }
            }
        }
    });
}
