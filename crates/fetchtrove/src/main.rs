//! Webをクロールして画像・動画・メタデータを収集し、作品として保存する実行プロジェクト。
//!
//! HTMLの解析は `scraper-generic` 等のwasmプラグインを実行時にロードして行い、
//! HTTPリクエストはこのプログラム(ホスト)が行う。詳細は
//! [`fetchtrove::plugin_manager`] を参照。

use std::path::PathBuf;

use clap::Parser;

use fetchtrove::concurrency::DomainLimits;
use fetchtrove::download::{BatchDownloader, DownloadItemError};
use fetchtrove::http::HttpOptions;
use fetchtrove::plugin_manager::PluginManager;
use fetchtrove::progress::IndicatifProgress;

#[derive(Parser, Debug)]
#[command(
    name = "fetchtrove",
    version,
    about = "Webから漫画・画像・動画を収集して保存するツール"
)]
struct Args {
    /// 収集対象のURL(--retry-failed 指定時は省略可能)
    url: Option<String>,

    /// 出力先のパス。漫画はこのパスのcbz、イラスト・動画は拡張子を除いた名前の
    /// フォルダに保存する
    #[arg(short, long, default_value = "output.cbz")]
    output: PathBuf,

    /// プラグイン(scraper-generic等の`.wasm`)を探すディレクトリ。
    /// 省略時は実行ファイルと同じディレクトリを使用する。
    #[arg(long)]
    plugins_dir: Option<PathBuf>,

    /// 既に収集済みの作品であっても再ダウンロードする。
    #[arg(short, long)]
    force: bool,

    /// URLの指定を無視し、前回までに失敗した作品だけを再試行する。
    /// `-o`/`--output` で対象の出力ディレクトリを指定する。
    #[arg(long)]
    retry_failed: bool,

    /// ドメイン単位の同時リクエスト数の上限。`ドメイン=同時実行数`をカンマ区切りで
    /// 指定する(例: `*.board.example=2,comics.example=1,*=8`)。`example.com`は
    /// サブドメインを含み、`*.example.com`はサブドメインのみ、`*`は全ホスト。
    /// 複数マッチした場合は最も具体的なものが適用され、マッチしないホストは無制限。
    /// 制限は各ホストごとに数える。環境変数 FETCHTROVE_DOMAIN_CONCURRENCY でも指定できる。
    #[arg(long, env = "FETCHTROVE_DOMAIN_CONCURRENCY", default_value = "")]
    domain_concurrency: String,

    /// 出力ディレクトリの下の、作品の保存先フォルダのテンプレート。`/`区切りで
    /// 階層を書き、変数`<domain>`(取得元のドメイン名)・`{author}`(作者)・
    /// `{kind}`(作品の種別)を使える。値が取得できなかった変数を含む階層は省く。
    /// 環境変数 FETCHTROVE_FOLDER_TEMPLATE でも指定できる。
    #[arg(long, env = "FETCHTROVE_FOLDER_TEMPLATE", default_value = fetchtrove::folder_template::DEFAULT)]
    folder_template: String,

    /// すべてのリクエストに使うプロキシのURL(例: `http://proxy.example:8080`、
    /// 認証は `http://user:pass@proxy.example:8080`)。カンマ区切りで複数指定すると、
    /// リクエストごとに使い分ける(`host:port:user:pass` の形も使える)。指定が無ければ標準の環境変数
    /// (HTTP_PROXY/HTTPS_PROXY/ALL_PROXY/NO_PROXY)に従う。環境変数 FETCHTROVE_PROXY でも指定できる。
    #[arg(long, env = "FETCHTROVE_PROXY")]
    proxy: Option<String>,

    /// `--proxy` を使わないホストの一覧(NO_PROXYと同じ書式。例: `localhost,.internal.example`)。
    /// 環境変数 FETCHTROVE_NO_PROXY でも指定できる。
    #[arg(long, env = "FETCHTROVE_NO_PROXY")]
    no_proxy: Option<String>,

    /// WebShareのAPIキー。指定すると、契約しているプロキシの一覧を起動時に取得して
    /// `--proxy` に加える。環境変数 FETCHTROVE_WEBSHARE_API_KEY でも指定できる。
    #[arg(long, env = "FETCHTROVE_WEBSHARE_API_KEY", hide_env_values = true)]
    webshare_api_key: Option<String>,

    /// 同時実行数の上限(--domain-concurrency)を、ホスト全体ではなくプロキシごとに適用する。
    /// 環境変数 FETCHTROVE_PER_PROXY_CONCURRENCY でも指定できる。
    #[arg(long, env = "FETCHTROVE_PER_PROXY_CONCURRENCY")]
    per_proxy_concurrency: bool,
}

fn main() -> anyhow::Result<()> {
    // SAFETY: まだ他のスレッドは無い。
    unsafe { fetchtrove::legacy_env::adopt() };
    let args = Args::parse();

    let plugins_dir = match args.plugins_dir.clone() {
        Some(dir) => dir,
        None => std::env::current_exe()?
            .parent()
            .map(|p| p.to_path_buf())
            .ok_or_else(|| anyhow::anyhow!("実行ファイルのディレクトリを特定できませんでした"))?,
    };

    let limits = DomainLimits::parse(&args.domain_concurrency)
        .map_err(|e| anyhow::anyhow!("--domain-concurrency の指定が不正です: {e}"))?;
    let mut proxies = args
        .proxy
        .as_deref()
        .map(fetchtrove::http::parse_proxy_list)
        .unwrap_or_default();
    if let Some(key) = args.webshare_api_key.as_deref().filter(|k| !k.trim().is_empty()) {
        let fetched = fetchtrove::webshare::fetch_proxies(fetchtrove::webshare::API_BASE, key)?;
        eprintln!("WebShareから{}件のプロキシを取得しました", fetched.len());
        proxies.extend(fetched);
    }
    let http = HttpOptions {
        proxies,
        no_proxy: args.no_proxy.clone().filter(|p| !p.trim().is_empty()),
        per_proxy_concurrency: args.per_proxy_concurrency,
    };
    fetchtrove::folder_template::validate(&args.folder_template)
        .map_err(|e| anyhow::anyhow!("--folder-template の指定が不正です: {e}"))?;
    let manager = PluginManager::load_dir(&plugins_dir, limits, http)?;
    manager.set_default_folder_template(Some(args.folder_template.clone()));
    if let Some(proxy) = manager.proxy() {
        eprintln!("プロキシ: {proxy}");
    }
    for error in manager.load_errors() {
        eprintln!(
            "警告: プラグインのロードに失敗しました ({}): {}",
            error.path.display(),
            error.message
        );
    }

    if args.retry_failed {
        return retry_failed(&manager, &args);
    }

    let url = args
        .url
        .clone()
        .ok_or_else(|| anyhow::anyhow!("URLを指定してください(または --retry-failed を指定してください)"))?;

    let plugin = manager
        .find_for_url(&url)
        .ok_or_else(|| anyhow::anyhow!("URLを処理できるプラグインが見つかりませんでした: {url}"))?;

    println!("プラグイン '{}' で収集を開始します: {}", plugin.name(), url);
    let progress = IndicatifProgress::new();

    // 検索結果/一覧ページ等、1つのURLが複数作品を指す場合はここで個別の
    // 作品URLに展開される。展開の必要がないURLでは、単に自分自身を1件だけ
    // 含む一覧が返る。
    // `(正規化済みの作品URL, 一覧で見た掲載日時)`。作品ページに日付が無いサイトでは、
    // 一覧の日付で補う。
    let listed: Vec<(String, Option<String>)> = manager
        .list_items(&url, &progress)
        .map_err(|e| anyhow::anyhow!("URL一覧の取得に失敗しました: {e}"))?
        .into_iter()
        .map(|item| (manager.canonicalize(&item.url), item.published_at))
        .collect();
    let urls: Vec<String> = listed.iter().map(|(url, _)| url.clone()).collect();

    match &urls[..] {
        [single_url] => {
            let folder_output = output_dir_for_multiple(&args.output);
            if !args.force && (args.output.exists() || folder_output.join("ComicInfo.xml").exists()) {
                println!("既にダウンロード済みのためスキップします: {}", args.output.display());
                return Ok(());
            }

            // 一時ファイルは書き出し先と同じフォルダの下の作業フォルダにまとめる
            // (同じファイルシステムなので移動で済む)。
            let output_parent = args
                .output
                .parent()
                .filter(|p| !p.as_os_str().is_empty())
                .unwrap_or(std::path::Path::new("."));
            std::fs::create_dir_all(output_parent)?;
            let staging = fetchtrove::staging::StagingDir::create_in(output_parent)?;
            let mut work = manager
                .scrape_into(single_url, Some(staging.path()), &progress)
                .map_err(|e| match e {
                    // 失敗ではなく、取得元にまだ本体が無いだけ(後で改めて実行すれば取れる)。
                    e @ fetchtrove::model::ScraperError::NotYetAvailable { .. } => anyhow::anyhow!("取得待ち: {e}"),
                    e @ fetchtrove::model::ScraperError::NothingToDownload { .. } => {
                        anyhow::anyhow!("スキップ: {e}")
                    }
                    e => anyhow::anyhow!("スクレイピングに失敗しました: {e}"),
                })?;
            progress.finish_and_clear();
            if work.metadata.published_at.is_none() {
                work.metadata.published_at = listed[0].1.clone();
            }

            // イラスト・動画の作品はcbzではなく作品フォルダになるため、`-o`の拡張子を
            // 外したパスに書き出す(`output.cbz` → `output/`)。
            let output = if work.saves_as_folder() {
                folder_output
            } else {
                args.output.clone()
            };
            println!(
                "{}ページ収集しました。書き出します: {}",
                work.pages.len(),
                output.display()
            );
            fetchtrove::cbz::overwrite_work_in(&output, work, Some(staging.path()))?;

            println!("完了しました: {}", output.display());
        }
        _ => {
            let output_dir = output_dir_for_multiple(&args.output);
            std::fs::create_dir_all(&output_dir)?;
            println!(
                "{}件の作品が見つかりました。'{}' に保存します",
                urls.len(),
                output_dir.display()
            );

            let mut downloader = BatchDownloader::try_new(output_dir.clone())?;
            downloader.remember_published_at(
                listed
                    .iter()
                    .filter_map(|(url, published_at)| Some((url.as_str(), published_at.as_deref()?))),
            );

            let mut succeeded = 0usize;
            let mut skipped = 0usize;
            let mut unavailable = 0usize;
            let mut failed = 0usize;
            for (i, item_url) in urls.iter().enumerate() {
                progress.println(format!("[{}/{}] {item_url}", i + 1, urls.len()));

                if !args.force
                    && let Some(existing) = downloader.already_downloaded(item_url)
                {
                    progress.println(format!(
                        "  既にダウンロード済みのためスキップします: {}",
                        existing.display()
                    ));
                    skipped += 1;
                    continue;
                }

                match downloader.download_one(&manager, item_url, &progress) {
                    Ok(path) => {
                        progress.println(format!("  -> {}", path.display()));
                        succeeded += 1;
                    }
                    Err(e @ DownloadItemError::NotYetAvailable { .. }) => {
                        progress.println(format!("  取得待ち: {e}"));
                        unavailable += 1;
                    }
                    Err(e @ DownloadItemError::NothingToDownload { .. }) => {
                        progress.println(format!("  スキップ: {e}"));
                    }
                    Err(e) => {
                        progress.println(format!("  警告: {e}"));
                        failed += 1;
                    }
                }
            }
            progress.finish_and_clear();

            println!(
                "完了しました: 成功 {succeeded}件 / スキップ {skipped}件 / 取得待ち {unavailable}件 / 失敗 {failed}件 ({})",
                output_dir.display()
            );
            if succeeded == 0 && skipped == 0 && unavailable == 0 {
                anyhow::bail!("すべての作品の収集に失敗しました");
            }
        }
    }

    Ok(())
}

/// `--retry-failed` 指定時の処理。指定された出力ディレクトリのマニフェスト
/// (`.comic-scraper-downloaded.sqlite3`)に記録されている失敗履歴だけを
/// 読み込み、そのURLだけを再試行する。URLごとに対応するプラグインを
/// 探すため、複数サイトが混在した出力ディレクトリでも動作する。
fn retry_failed(manager: &PluginManager, args: &Args) -> anyhow::Result<()> {
    let output_dir = output_dir_for_multiple(&args.output);
    if !output_dir.exists() {
        anyhow::bail!("出力先ディレクトリが見つかりません: {}", output_dir.display());
    }

    let mut downloader = BatchDownloader::try_new(output_dir.clone())?;
    let failed_urls = downloader.failed_urls();
    if failed_urls.is_empty() {
        println!("再試行が必要な失敗はありません: {}", output_dir.display());
        return Ok(());
    }

    println!(
        "{}件の失敗した作品を再試行します: {}",
        failed_urls.len(),
        output_dir.display()
    );

    let progress = IndicatifProgress::new();

    let mut succeeded = 0usize;
    let mut unavailable = 0usize;
    let mut failed = 0usize;
    for (i, item_url) in failed_urls.iter().enumerate() {
        progress.println(format!("[{}/{}] {item_url}", i + 1, failed_urls.len()));

        if manager.find_for_url(item_url).is_none() {
            progress.println("  警告: URLを処理できるプラグインが見つかりませんでした");
            failed += 1;
            continue;
        }

        match downloader.download_one(manager, item_url, &progress) {
            Ok(path) => {
                progress.println(format!("  -> {}", path.display()));
                succeeded += 1;
            }
            // 失敗履歴からは外れる(取得元に本体が揃ったら、一覧の巡回で改めて取得する)。
            Err(e @ DownloadItemError::NotYetAvailable { .. }) => {
                progress.println(format!("  取得待ち: {e}"));
                unavailable += 1;
            }
            Err(e @ DownloadItemError::NothingToDownload { .. }) => {
                progress.println(format!("  スキップ: {e}"));
            }
            Err(e) => {
                progress.println(format!("  警告: {e}"));
                failed += 1;
            }
        }
    }
    progress.finish_and_clear();

    println!(
        "完了しました: 成功 {succeeded}件 / 取得待ち {unavailable}件 / 失敗 {failed}件 ({})",
        output_dir.display()
    );

    Ok(())
}

/// 複数作品を書き出す際の出力先ディレクトリを決める。`-o`/`--output` は
/// 単一作品向けに「cbzファイルのパス」を指定する引数だが、複数作品が
/// 見つかった場合はその拡張子を除いた部分をディレクトリとして扱う
/// (既定値 `output.cbz` なら `output/` ディレクトリに保存する)。
fn output_dir_for_multiple(output: &std::path::Path) -> PathBuf {
    if output.extension().is_some() {
        output.with_extension("")
    } else {
        output.to_path_buf()
    }
}
