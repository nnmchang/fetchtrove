//! 実際にビルドしたwasmプラグインを読み込み、ローカルのHTTPサーバーを相手に
//! ホスト↔プラグインのやり取り(ホスト関数によるHTTP取得・途中結果・キャッシュ・
//! 進捗・ドメイン別制限)を通しで確認する結合テスト。
//!
//! 使うプラグインは、汎用の`scraper-generic`と、テスト専用の`fixture-plugin`
//! (`wasm32-unknown-unknown`向けに、このテスト内でビルドする)。

use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};

use fetchtrove::concurrency::DomainLimits;
use fetchtrove::download::{BatchDownloader, SharedDownload, download_shared};
use fetchtrove::http::HttpOptions;
use fetchtrove::plugin_manager::{InstallError, InstallRecord, PluginManager};
use fetchtrove::reporter::{NoopProgress, ProgressReporter};

const PLUGINS: [&str; 2] = ["scraper_generic", "scraper_test_fixture"];

fn workspace_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

/// プラグインの`.wasm`を、テスト専用のディレクトリへ集めて返す。
/// テストは並列に走るため、準備はプロセス内で1回だけ行う。
fn plugins_dir() -> &'static Path {
    static DIR: OnceLock<PathBuf> = OnceLock::new();
    DIR.get_or_init(prepare_plugins_dir)
}

fn prepare_plugins_dir() -> PathBuf {
    let root = workspace_root();
    let built = root.join("target/wasm32-unknown-unknown/release");
    // 古い`.wasm`(別のプロトコル版)を使い回さないよう、常にビルドする
    // (差分ビルドなので、変更が無ければすぐ終わる)。
    {
        let status = Command::new(std::env::var("CARGO").unwrap_or_else(|_| "cargo".into()))
            .current_dir(&root)
            .args(["build", "--release", "--target", "wasm32-unknown-unknown"])
            .args(["-p", "scraper-generic", "-p", "scraper-test-fixture"])
            .status()
            .expect("cargoを起動できません");
        assert!(status.success(), "プラグイン(wasm)のビルドに失敗しました");
    }

    let dir = std::env::temp_dir().join(format!("fetchtrove-test-plugins-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for name in PLUGINS {
        std::fs::copy(built.join(format!("{name}.wasm")), dir.join(format!("{name}.wasm"))).unwrap();
    }
    dir
}

/// パスごとに固定のレスポンスを返す簡易HTTPサーバー。ポート番号を返す。
fn serve(routes: Vec<(&'static str, &'static str, Vec<u8>)>) -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            let mut buf = [0u8; 4096];
            let n = stream.read(&mut buf).unwrap_or(0);
            let request = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
            let (status, content_type, body) = routes
                .iter()
                .find(|(p, _, _)| *p == path)
                .map(|(_, ct, body)| ("200 OK", *ct, body.clone()))
                .unwrap_or(("404 Not Found", "text/plain", b"not found".to_vec()));
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                body.len()
            );
            let _ = stream.write_all(head.as_bytes());
            let _ = stream.write_all(&body);
        }
    });
    port
}

fn manager(limits: DomainLimits) -> PluginManager {
    let manager =
        PluginManager::load_dir(plugins_dir(), limits, HttpOptions::default()).expect("プラグインを読み込めるはず");
    assert!(manager.load_errors().is_empty(), "{:?}", manager.load_errors());
    manager.set_min_interval_ms(0);
    manager
}

#[derive(Default)]
struct Recorder {
    messages: Mutex<Vec<String>>,
    total: Mutex<Vec<u64>>,
    inc: Mutex<u64>,
    bytes: Mutex<u64>,
}

impl ProgressReporter for Recorder {
    fn set_message(&self, message: &str) {
        self.messages.lock().unwrap().push(message.to_string());
    }
    fn set_total(&self, total: u64) {
        self.total.lock().unwrap().push(total);
    }
    fn inc(&self, delta: u64) {
        *self.inc.lock().unwrap() += delta;
    }
    fn report_bytes(&self, bytes: u64) {
        *self.bytes.lock().unwrap() += bytes;
    }
}

#[test]
fn plugins_declare_their_domains_at_load_time_and_the_best_match_is_chosen() {
    let manager = manager(DomainLimits::unlimited());

    let loaded = manager.loaded();
    let domains_of = |name: &str| -> Vec<String> {
        loaded
            .iter()
            .find(|p| p.name() == name)
            .unwrap_or_else(|| panic!("{name} がロードされていません"))
            .domains()
            .to_vec()
    };
    assert_eq!(domains_of("test-fixture"), vec!["fixture.example"]);
    assert_eq!(domains_of("generic-image-scraper"), vec!["*"]);

    let name_for = |url: &str| manager.find_for_url(url).map(|p| p.name().to_string());
    assert_eq!(
        name_for("https://fixture.example/latest").as_deref(),
        Some("test-fixture")
    );
    assert_eq!(
        name_for("https://www.fixture.example/latest").as_deref(),
        Some("test-fixture"),
        "サブドメインも対応ドメインに含まれる"
    );
    assert_eq!(
        name_for("https://example.com/a").as_deref(),
        Some("generic-image-scraper"),
        "専用プラグインが無いホストはフォールバックが担当する"
    );
    assert_eq!(name_for("not a url"), None);
}

#[test]
fn generic_plugin_parses_html_while_the_host_does_all_the_fetching() {
    let png = vec![0x89, b'P', b'N', b'G', 1, 2, 3];
    let port = serve(vec![
        (
            "/work/1",
            "text/html",
            r#"<html><head><title>テスト作品</title></head><body><img src="/img/1.png"><img src="/img/2.png"></body></html>"#
                .as_bytes()
                .to_vec(),
        ),
        ("/img/1.png", "image/png", png.clone()),
        ("/img/2.png", "image/png", png.clone()),
    ]);
    let manager = manager(DomainLimits::parse("127.0.0.1=1").unwrap());
    let progress = Recorder::default();

    let work = manager
        .scrape(&format!("http://127.0.0.1:{port}/work/1"), &progress)
        .unwrap();

    assert_eq!(work.metadata.title, "テスト作品");
    assert_eq!(work.pages.len(), 2);
    assert_eq!(work.pages[0].file_name, "1.png");
    // 画像もメモリに載せず一時ファイルへ書き出される(大きな添付でも
    // 「本文全体を30秒以内に受信」を求められないように)。
    assert_eq!(work.pages[1].data.as_bytes(), None);
    let mut saved = Vec::new();
    std::io::Read::read_to_end(&mut work.pages[1].data.reader().unwrap(), &mut saved).unwrap();
    assert_eq!(saved, png);
    assert_eq!(*progress.total.lock().unwrap().last().unwrap(), 2);
    assert_eq!(*progress.inc.lock().unwrap(), 2);
    assert!(*progress.bytes.lock().unwrap() >= 14, "取得したバイト数が報告される");
}

#[test]
fn generic_plugin_list_returns_the_url_itself() {
    let manager = manager(DomainLimits::unlimited());
    let items = manager.list_items("http://127.0.0.1:1/x", &NoopProgress).unwrap();
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].url, "http://127.0.0.1:1/x");
}

#[test]
fn a_404_from_the_host_fetch_surfaces_as_not_found() {
    let port = serve(vec![]);
    let manager = manager(DomainLimits::unlimited());
    let err = manager
        .scrape(&format!("http://127.0.0.1:{port}/missing"), &NoopProgress)
        .unwrap_err();
    assert!(matches!(err, fetchtrove::model::ScraperError::NotFound(_)), "{err:?}");
}

#[test]
fn plugin_errors_keep_their_type_through_the_wasm_boundary() {
    let manager = manager(DomainLimits::unlimited());
    let err = manager
        .scrape("https://fixture.example/work", &NoopProgress)
        .unwrap_err();
    assert!(
        matches!(err, fetchtrove::model::ScraperError::UnrecognizedUrl { .. }),
        "{err:?}"
    );
}

#[test]
fn cancellation_stops_the_driver_before_any_request() {
    struct Cancelled;
    impl ProgressReporter for Cancelled {
        fn set_message(&self, _: &str) {}
        fn set_total(&self, _: u64) {}
        fn inc(&self, _: u64) {}
        fn should_cancel(&self) -> bool {
            true
        }
    }
    let manager = manager(DomainLimits::unlimited());
    let err = manager.scrape("http://127.0.0.1:1/x", &Cancelled).unwrap_err();
    assert!(matches!(err, fetchtrove::model::ScraperError::Cancelled));
}

#[test]
fn plugins_can_run_concurrently_on_separate_instances() {
    let png = vec![0x89, b'P', b'N', b'G'];
    let port = serve(vec![
        ("/c", "text/html", br#"<title>T</title><img src="/i.png">"#.to_vec()),
        ("/i.png", "image/png", png),
    ]);
    let manager = std::sync::Arc::new(manager(DomainLimits::unlimited()));
    let handles: Vec<_> = (0..4)
        .map(|_| {
            let manager = manager.clone();
            std::thread::spawn(move || manager.scrape(&format!("http://127.0.0.1:{port}/c"), &NoopProgress))
        })
        .collect();
    for handle in handles {
        let work = handle.join().unwrap().unwrap();
        assert_eq!(work.pages.len(), 1);
    }
}

#[test]
fn plugins_export_pure_paging_functions_that_the_host_can_call_through_wasm() {
    let manager = manager(DomainLimits::unlimited());
    let search = "https://fixture.example/search?q=a";
    let plugin = manager.find_for_url(search).expect("test-fixtureが担当する");
    assert_eq!(plugin.name(), "test-fixture");

    assert_eq!(plugin.page_url(search, 1).unwrap(), search);
    assert_eq!(plugin.page_url(search, 2).unwrap(), format!("{search}&page=2"));
    assert_eq!(
        plugin.page_url("https://fixture.example/latest", 3).unwrap(),
        "https://fixture.example/api/works?page=3"
    );

    let page = plugin
        .parse_page(
            "https://fixture.example/latest",
            1,
            br#"[{"id":"abc","title":"A","published_at":"2026-10-05T06:00:00+09:00"}]"#,
        )
        .unwrap();
    assert_eq!(page.items[0].url, "https://fixture.example/work?id=abc");
    assert_eq!(
        page.items[0].published_at.as_deref(),
        Some("2026-10-05T06:00:00+09:00"),
        "掲載日時もwasmの境界を越えて届く"
    );

    // プラグイン側のエラーもwasmの境界を越えて型のまま届く。
    let err = plugin
        .parse_page("https://fixture.example/latest", 1, b"<html>")
        .unwrap_err();
    assert!(matches!(err, fetchtrove::model::ScraperError::Parse(_)), "{err:?}");
}

/// 作品ページに日付が無い作品は、一覧で見て覚えておいた
/// 掲載日時で補って保存する。
#[test]
fn download_one_fills_in_the_published_date_remembered_from_a_listing() {
    let png = vec![0x89, b'P', b'N', b'G'];
    let port = serve(vec![
        (
            "/dated",
            "text/html",
            br#"<title>dated</title><img src="/d.png">"#.to_vec(),
        ),
        (
            "/undated",
            "text/html",
            br#"<title>undated</title><img src="/d.png">"#.to_vec(),
        ),
        ("/d.png", "image/png", png),
    ]);
    let manager = manager(DomainLimits::unlimited());
    let dated = format!("http://127.0.0.1:{port}/dated");
    let undated = format!("http://127.0.0.1:{port}/undated");

    let dir = std::env::temp_dir().join(format!(
        "fetchtrove-test-remembered-date-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();

    let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
    downloader.remember_published_at([(dated.as_str(), "2018-06-30T21:30:00+09:00")]);
    let dated_path = downloader.download_one(&manager, &dated, &NoopProgress).unwrap();
    let undated_path = downloader.download_one(&manager, &undated, &NoopProgress).unwrap();

    assert_eq!(
        fetchtrove::library::read_entry(&dated_path)
            .unwrap()
            .published_at
            .as_deref(),
        Some("2018-06-30T21:30:00+09:00")
    );
    assert_eq!(
        fetchtrove::library::read_entry(&undated_path).unwrap().published_at,
        None
    );

    drop(downloader);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `download_shared`(`apps/fetchtrove-web/src/worker.rs`の`handle_download`が
/// 同じタスクの作品・同じ出力先の別タスクから並行に呼ぶ)を、同じURLに対して
/// 並行に呼んでも、二重ダウンロード(=同名タイトルの別cbzが複数生成される)が
/// 起きないことを確認する回帰テスト。
///
/// 以前は既存チェックとダウンロードをそれぞれ別々に`.lock()`しており、
/// その間にロックが解放されていたため、複数のワーカースレッドがほぼ同時に
/// 同じ作品(親子の投稿等)を処理すると、両方とも
/// 「未ダウンロード」と判定してそれぞれ独立にスクレイプ・保存してしまい、
/// `タイトル.cbz`/`タイトル (2).cbz`のような重複ファイルが生成された。
#[test]
fn concurrent_shared_downloads_of_the_same_url_produce_a_single_file() {
    let png = vec![0x89, b'P', b'N', b'G'];
    let port = serve(vec![
        (
            "/dup",
            "text/html",
            br#"<title>concurrent-dedup-test</title><img src="/dup.png">"#.to_vec(),
        ),
        ("/dup.png", "image/png", png),
    ]);
    let manager = std::sync::Arc::new(manager(DomainLimits::unlimited()));
    let url = format!("http://127.0.0.1:{port}/dup");

    let dir = std::env::temp_dir().join(format!(
        "fetchtrove-test-concurrent-dedup-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let downloader = std::sync::Arc::new(Mutex::new(BatchDownloader::try_new(dir.clone()).unwrap()));

    let handles: Vec<_> = (0..8)
        .map(|_| {
            let manager = manager.clone();
            let downloader = downloader.clone();
            let url = url.clone();
            std::thread::spawn(move || {
                download_shared(&downloader, &manager, &url, false, false, &NoopProgress).map_err(|e| e.to_string())
            })
        })
        .collect();

    let results: Vec<SharedDownload> = handles
        .into_iter()
        .map(|handle| handle.join().unwrap().expect("ダウンロードは成功するはず"))
        .collect();
    assert_eq!(
        results
            .iter()
            .filter(|r| matches!(r, SharedDownload::Downloaded(_)))
            .count(),
        1,
        "ダウンロードするのは1回だけで、残りはダウンロード済みとして扱うはず: {results:?}"
    );

    // ダウンロード先は`dir/<ドメイン>/`直下(`BatchDownloader::download_one`
    // 参照)なので、1階層下まで数える。
    let cbz_count = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .flat_map(|domain_dir| std::fs::read_dir(domain_dir.path()).unwrap().filter_map(|e| e.ok()))
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "cbz"))
        .count();
    assert_eq!(cbz_count, 1, "同じURLへの並行アクセスは1つのcbzにまとまるべき");

    let _ = std::fs::remove_dir_all(&dir);
}

/// 「既存でも上書き」で取り直しても、画面で設定したシリーズが残る。
#[test]
fn a_forced_download_keeps_the_series_set_by_the_user() {
    use fetchtrove::library::title_and_series;
    use fetchtrove::series::{Series, set_series};

    let port = serve(vec![
        (
            "/series",
            "text/html",
            br#"<title>series-test</title><img src="/series.png">"#.to_vec(),
        ),
        ("/series.png", "image/png", vec![0x89, b'P', b'N', b'G']),
    ]);
    let manager = manager(DomainLimits::unlimited());
    let url = format!("http://127.0.0.1:{port}/series");
    let (dir, staging) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let downloader = Mutex::new(BatchDownloader::try_new(dir.path().to_path_buf()).unwrap());
    let download = || match download_shared(&downloader, &manager, &url, true, false, &NoopProgress) {
        Ok(SharedDownload::Downloaded(path)) => path,
        other => panic!("{other:?}"),
    };

    let first = download();
    let series = Series::new("連載", Some("2"));
    set_series(&first, series.as_ref(), staging.path()).unwrap();
    let second = download();
    assert_ne!(first, second);
    assert_eq!(title_and_series(&second).unwrap().1, series);
}

/// `download_shared`は保存先フォルダの用意をロックの外で行うが、別々のURLの
/// 同じ名前の作品を同じフォルダへ並行に保存しても、互いに上書きせず別の名前で
/// 保存されること。
#[test]
fn concurrent_shared_downloads_of_works_with_the_same_title_do_not_overwrite_each_other() {
    let png = vec![0x89, b'P', b'N', b'G'];
    let page = br#"<title>same-title</title><img src="/s.png">"#.to_vec();
    let port = serve(vec![
        ("/s/1", "text/html", page.clone()),
        ("/s/2", "text/html", page.clone()),
        ("/s/3", "text/html", page.clone()),
        ("/s/4", "text/html", page.clone()),
        ("/s/5", "text/html", page.clone()),
        ("/s/6", "text/html", page),
        ("/s.png", "image/png", png),
    ]);
    let manager = std::sync::Arc::new(manager(DomainLimits::unlimited()));

    let dir = std::env::temp_dir().join(format!("fetchtrove-test-same-title-{}-{}", std::process::id(), line!()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let downloader = std::sync::Arc::new(Mutex::new(BatchDownloader::try_new(dir.clone()).unwrap()));

    let handles: Vec<_> = (1..=6)
        .map(|i| {
            let manager = manager.clone();
            let downloader = downloader.clone();
            let url = format!("http://127.0.0.1:{port}/s/{i}");
            std::thread::spawn(move || {
                download_shared(&downloader, &manager, &url, false, false, &NoopProgress).map_err(|e| e.to_string())
            })
        })
        .collect();
    let mut paths: Vec<PathBuf> = handles
        .into_iter()
        .map(
            |handle| match handle.join().unwrap().expect("ダウンロードは成功するはず") {
                SharedDownload::Downloaded(path) => path,
                other => panic!("別々のURLなのでどれも新しく保存するはず: {other:?}"),
            },
        )
        .collect();
    paths.sort();
    paths.dedup();
    assert_eq!(paths.len(), 6, "同じ名前の作品は別の名前で保存される: {paths:?}");
    assert!(paths.iter().all(|p| p.is_file()), "どれも上書きされずに残る: {paths:?}");

    let _ = std::fs::remove_dir_all(&dir);
}

/// `download_shared`は、スクレイピング(通信)の間はダウンロード履歴のロックを外す
/// (同じ出力先へ向かう他の作品のダウンロードを待たせない)。
#[test]
fn shared_download_releases_the_lock_while_scraping() {
    struct LockProbe {
        downloader: std::sync::Arc<Mutex<BatchDownloader>>,
        free_while_scraping: std::sync::atomic::AtomicBool,
    }
    impl ProgressReporter for LockProbe {
        fn set_message(&self, _message: &str) {}
        fn set_total(&self, _total: u64) {}
        fn inc(&self, _delta: u64) {}
        fn should_cancel(&self) -> bool {
            if self.downloader.try_lock().is_ok() {
                self.free_while_scraping
                    .store(true, std::sync::atomic::Ordering::Relaxed);
            }
            false
        }
    }

    let port = serve(vec![
        (
            "/free",
            "text/html",
            br#"<title>lock-free-test</title><img src="/free.png">"#.to_vec(),
        ),
        ("/free.png", "image/png", vec![0x89, b'P', b'N', b'G']),
    ]);
    let manager = manager(DomainLimits::unlimited());
    let url = format!("http://127.0.0.1:{port}/free");
    let dir = std::env::temp_dir().join(format!(
        "fetchtrove-test-shared-lock-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let probe = LockProbe {
        downloader: std::sync::Arc::new(Mutex::new(BatchDownloader::try_new(dir.clone()).unwrap())),
        free_while_scraping: std::sync::atomic::AtomicBool::new(false),
    };

    let result = download_shared(&probe.downloader, &manager, &url, false, false, &probe).unwrap();
    assert!(matches!(result, SharedDownload::Downloaded(_)), "{result:?}");
    assert!(
        probe.free_while_scraping.load(std::sync::atomic::Ordering::Relaxed),
        "スクレイピング中はロックが外れているはず"
    );
    // 2回目はダウンロード済みとして扱う。
    let again = download_shared(&probe.downloader, &manager, &url, false, false, &NoopProgress).unwrap();
    assert!(matches!(again, SharedDownload::AlreadyDownloaded(_)), "{again:?}");

    drop(probe);
    let _ = std::fs::remove_dir_all(&dir);
}

/// 作品は、保存先フォルダのテンプレート(既定値、プラグインに設定があれば
/// そちら)で決まるフォルダへ保存される。変数の値が無い階層(genericプラグインは
/// 作者を返さない)は省かれる。
#[test]
fn the_folder_template_decides_where_works_are_saved_under_the_output_dir() {
    let port = serve(vec![
        (
            "/sub",
            "text/html",
            br#"<title>folder-template-test</title><img src="/sub.png">"#.to_vec(),
        ),
        ("/sub.png", "image/png", vec![0x89, b'P', b'N', b'G']),
    ]);
    let manager = manager(DomainLimits::unlimited());
    let url = format!("http://127.0.0.1:{port}/sub");
    let plugin = manager.find_for_url(&url).unwrap().name().to_string();

    let dir = std::env::temp_dir().join(format!(
        "fetchtrove-test-folder-template-{}-{}",
        std::process::id(),
        line!()
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let domain_dir = dir.join("127.0.0.1");

    let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
    manager.set_folder_template(&plugin, Some("{author}/種別 {kind}/<domain>".to_string()));
    let path = downloader.download_one(&manager, &url, &NoopProgress).unwrap();
    assert_eq!(
        path,
        dir.join("種別 Manga")
            .join("127.0.0.1")
            .join("folder-template-test.cbz")
    );
    assert!(path.is_file());

    // 別のインスタンス(次回の実行)でも、サブフォルダ内の作品を既存として扱う。
    drop(downloader);
    let mut downloader = BatchDownloader::try_new(dir.clone()).unwrap();
    assert_eq!(downloader.already_downloaded(&url), Some(path));

    // プラグインの設定を外せば既定値(`<domain>/{author}`)に従う。
    manager.set_folder_template(&plugin, None);
    let path = downloader.download_one(&manager, &url, &NoopProgress).unwrap();
    assert_eq!(path.parent(), Some(domain_dir.as_path()));

    // 既定値も変えられる(空文字は出力先の直下)。
    manager.set_default_folder_template(Some("まとめ".to_string()));
    let path = downloader.download_one(&manager, &url, &NoopProgress).unwrap();
    assert_eq!(path.parent(), Some(dir.join("まとめ").as_path()));
    manager.set_default_folder_template(Some(String::new()));
    let path = downloader.download_one(&manager, &url, &NoopProgress).unwrap();
    assert_eq!(path.parent(), Some(dir.as_path()));

    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn paging_functions_reject_urls_that_are_not_paged_listings() {
    let manager = manager(DomainLimits::unlimited());
    let plugin = manager.find_for_url("http://127.0.0.1:1/x").unwrap();
    assert_eq!(plugin.name(), "generic-image-scraper");
    // genericの一覧は巡回しない(URL自身を1件返すだけ)ので、ページ関数は使えない。
    let err = plugin.page_url("http://127.0.0.1:1/x", 1).unwrap_err();
    assert!(
        matches!(err, fetchtrove::model::ScraperError::NotSupported(_)),
        "{err:?}"
    );
    assert!(err.to_string().contains("複数ページの一覧ではない"), "{err}");
}

/// 名前ごとに空のフォルダ(`bundled`・`installed`。まだ作らない)を用意する。
fn install_dirs(name: &str) -> (PathBuf, PathBuf) {
    let root = std::env::temp_dir().join(format!("fetchtrove-test-install-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    (root.join("bundled"), root.join("installed"))
}

fn load(bundled: &Path, installed: &Path) -> PluginManager {
    PluginManager::load(
        bundled.to_path_buf(),
        installed.to_path_buf(),
        DomainLimits::unlimited(),
        HttpOptions::default(),
    )
    .expect("プラグインが無くても読み込みは成功する")
}

fn fixture_wasm() -> Vec<u8> {
    std::fs::read(plugins_dir().join("scraper_test_fixture.wasm")).unwrap()
}

fn from_repo(repo: &str, version: &str) -> InstallRecord {
    InstallRecord {
        repo: Some(repo.into()),
        version: Some(version.into()),
        asset: Some("scraper_test_fixture.wasm".into()),
    }
}

const FIXTURE_URL: &str = "https://fixture.example/latest";

#[test]
fn a_plugin_can_be_installed_used_kept_across_restarts_and_removed_without_any_plugins_folder() {
    let (bundled, installed) = install_dirs("lifecycle");
    let manager = load(&bundled, &installed);
    assert!(manager.is_empty() && manager.load_errors().is_empty());

    let before = manager.generation();
    let plugin = manager
        .install(&fixture_wasm(), from_repo("alice/fixture", "v1"), false)
        .unwrap();
    assert!(manager.generation() > before, "差し替わったことが分かる");
    assert_eq!(plugin.name(), "test-fixture");
    assert!(manager.find_for_url(FIXTURE_URL).is_some(), "再起動無しで使える");
    assert_eq!(manager.site_label("fixture.example"), "Test Fixture");
    assert_eq!(manager.site_label("other.example"), "other.example");

    let restarted = load(&bundled, &installed);
    let plugin = restarted.find_for_url(FIXTURE_URL).expect("再起動しても残る");
    assert_eq!(plugin.installed(), Some(&from_repo("alice/fixture", "v1")));

    assert!(restarted.uninstall("test-fixture").unwrap());
    assert!(restarted.is_empty());
    assert!(plugin.page_url(FIXTURE_URL, 1).is_ok(), "使用中のものは最後まで使える");
    assert_eq!(
        std::fs::read_dir(&installed).unwrap().count(),
        0,
        "記録や一時ファイルも残さない"
    );
    assert!(!restarted.uninstall("test-fixture").unwrap());
    assert!(!restarted.uninstall("../bundled/x").unwrap());
}

#[test]
fn a_same_named_plugin_from_another_source_is_not_replaced_without_confirmation() {
    let (bundled, installed) = install_dirs("conflict");
    std::fs::create_dir_all(&bundled).unwrap();
    std::fs::write(bundled.join("scraper_test_fixture.wasm"), fixture_wasm()).unwrap();
    let manager = load(&bundled, &installed);
    let install = |record: InstallRecord, replace| manager.install(&fixture_wasm(), record, replace);
    let current = || {
        manager
            .find_by_name("test-fixture")
            .and_then(|p| p.installed().cloned())
    };

    let error = install(from_repo("alice/fixture", "v1"), false).err();
    assert!(
        matches!(error, Some(InstallError::Conflict(_))),
        "同梱のもの: {error:?}"
    );
    assert_eq!(current(), None);
    install(from_repo("alice/fixture", "v1"), true).unwrap();
    assert_eq!(manager.len(), 1, "同梱のものと二重に読み込まない");
    install(from_repo("Alice/fixture", "v2"), false).expect("同じリポジトリからは更新できる");
    assert_eq!(current().unwrap().version.as_deref(), Some("v2"));

    for record in [from_repo("mallory/fixture", "v9"), InstallRecord::default()] {
        let error = install(record, false).err();
        assert!(matches!(error, Some(InstallError::Conflict(_))), "{error:?}");
    }
    assert_eq!(current().unwrap().version.as_deref(), Some("v2"));

    assert!(manager.uninstall("test-fixture").unwrap());
    assert_eq!(current(), None);
    assert!(manager.find_for_url(FIXTURE_URL).is_some(), "同梱のものに戻る");
    assert!(!manager.uninstall("test-fixture").unwrap(), "同梱のものは削除しない");
}

#[test]
fn a_broken_file_is_rejected_and_a_broken_installed_plugin_falls_back_and_can_be_removed() {
    let (bundled, installed) = install_dirs("broken");
    std::fs::create_dir_all(&bundled).unwrap();
    std::fs::write(bundled.join("scraper_test_fixture.wasm"), fixture_wasm()).unwrap();
    let manager = load(&bundled, &installed);
    let error = manager.install(b"not wasm", InstallRecord::default(), false).err();
    assert!(matches!(error, Some(InstallError::Invalid(_))), "{error:?}");
    assert_eq!(std::fs::read_dir(&installed).unwrap().count(), 0);

    manager
        .install(&fixture_wasm(), from_repo("alice/fixture", "v1"), true)
        .unwrap();
    std::fs::write(installed.join("plugin-test-fixture.wasm"), b"broken").unwrap();
    let manager = load(&bundled, &installed);
    let plugin = manager.find_by_name("test-fixture").expect("同梱のものを使う");
    assert!(plugin.installed().is_none());
    let errors = manager.load_errors();
    assert_eq!(errors.len(), 1);
    assert_eq!(
        errors[0].installed,
        Some(("test-fixture".to_string(), from_repo("alice/fixture", "v1")))
    );
    assert!(manager.uninstall("test-fixture").unwrap());
    assert!(manager.load_errors().is_empty());
}

/// 削除した作品を表すURLの判定を差し替えられる[`ProgressReporter`]。
struct Blocking<F: Fn(&str) -> bool + Send + Sync>(F);

impl<F: Fn(&str) -> bool + Send + Sync> ProgressReporter for Blocking<F> {
    fn set_message(&self, _message: &str) {}
    fn set_total(&self, _total: u64) {}
    fn inc(&self, _delta: u64) {}
    fn is_blocked(&self, canonical_url: &str) -> bool {
        (self.0)(canonical_url)
    }
}

/// 保存先に残っている作品と添付ファイル(`.`始まりの履歴DB・作業フォルダは除く)。
fn saved_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.file_name().unwrap().to_string_lossy().starts_with('.') {
            continue;
        }
        if path.is_dir() && path.extension().is_none_or(|ext| ext != "files") {
            found.extend(saved_files(&path));
        } else {
            found.push(path);
        }
    }
    found
}

/// 書き切った一時ファイルができているか(=作品を置く直前か)。
fn is_placing(staging_dir: &Path) -> bool {
    std::fs::read_dir(staging_dir).unwrap().any(|entry| {
        let name = entry.unwrap().file_name();
        name.to_string_lossy().starts_with("write-")
    })
}

/// `url`を、`blocked`が削除済みと答える状態でダウンロードし、何も残らないことを確かめる。
fn assert_blocked(url: &str, force: bool, blocked: impl Fn(&Path, &str) -> bool + Send + Sync) {
    let manager = manager(DomainLimits::unlimited());
    let dir = tempfile::tempdir().unwrap();
    let downloader = Mutex::new(BatchDownloader::try_new(dir.path().to_path_buf()).unwrap());
    let staging_dir = downloader.lock().unwrap().staging_path().to_path_buf();
    let reporter = Blocking(|url: &str| blocked(&staging_dir, url));

    let result = download_shared(&downloader, &manager, url, force, false, &reporter).unwrap();

    assert_eq!(result, SharedDownload::Blocked);
    assert_eq!(saved_files(dir.path()), Vec::<PathBuf>::new());
    let staged: Vec<_> = std::fs::read_dir(&staging_dir)
        .unwrap()
        .map(|e| e.unwrap().file_name())
        // 作業フォルダの使用中を示すファイル。
        .filter(|name| name != ".lock")
        .collect();
    assert_eq!(staged, Vec::<std::ffi::OsString>::new(), "書きかけも残さない");
    let downloader = downloader.into_inner().unwrap();
    assert!(!downloader.is_known(url), "取得済みにしない");
    assert!(!downloader.is_pending(url), "取得待ちにしない");
    assert!(downloader.failed_urls().is_empty(), "失敗にしない");
}

/// 取得して初めて分かる別のURL(`also_covers`)が削除した作品のものなら、保存しない。
#[test]
fn a_work_covering_a_blocked_url_is_not_saved() {
    let alias = "https://fixture.example/work?id=b";
    assert_blocked("https://fixture.example/work?id=a&covers=b", true, |_, url| {
        url == alias
    });
    assert_blocked("https://fixture.example/pending?id=a&covers=b", false, |_, url| {
        url == alias
    });
}

/// 書き出している間に削除された作品は、置かずに捨てる(本文だけの仮の作品も同じ)。
#[test]
fn a_work_blocked_while_being_written_is_not_placed() {
    assert_blocked("https://fixture.example/work?id=a", true, |staging, _| {
        is_placing(staging)
    });
    assert_blocked("https://fixture.example/pending?id=a", false, |staging, _| {
        is_placing(staging)
    });
}
