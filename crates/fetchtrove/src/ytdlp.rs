//! 外部ツールのyt-dlpで動画を取得する。
//!
//! - [`download`]: 動画1本(プラグインが[`scraper_plugin_protocol::Downloader::YtDlp`]を
//!   指示した[`ImageRef`]向け。メタデータはプラグインが用意する)
//! - [`list`]・[`download_work`]: 一覧の展開と、メタデータ・サムネイル込みの作品1件
//!   (プラグインが処理を丸ごと任せた[`scraper_plugin_protocol::Outcome::YtDlp`]向け)
//!
//! 動画配信サイトの多くは、動画ファイルのURLを得るのに署名付きのリクエストや
//! 画質の選択が必要で、その方法はサイトの変更に合わせて変わり続ける。これを
//! プラグインごとに実装・追従するのではなく、それを専門に追従している
//! yt-dlpに任せる。
//!
//! # 出力
//!
//! ブラウザの`<video>`でそのまま再生できるよう、mp4(H.264/AAC)を優先して
//! 選び、それ以外の形式で取得した場合はmp4へ詰め替える(webmはそのまま)。
//! 詰め替え・映像と音声の結合にはffmpegが必要([`crate::tools`]で導入する)。
//!
//! [`ImageRef`]: scraper_plugin_protocol::ImageRef

use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::Duration;

use crate::model::ScraperError;

/// 既定の画質の選び方(yt-dlpの`-f`)。ブラウザで再生しやすいmp4(映像)+
/// m4a(音声)を優先し、無ければ最良のものを選ぶ。
pub const DEFAULT_FORMAT: &str = "bv*[ext=mp4]+ba[ext=m4a]/b[ext=mp4]/bv*+ba/b";

/// 画質の上限(縦のピクセル数)に合わせた`-f`。上限以下の中から[`DEFAULT_FORMAT`]と
/// 同じ優先順で選び、上限以下のものが1つも無ければ(上限を下回る画質が配信されて
/// いない等)、取得できないよりはよいので上限を無視して選ぶ。
pub fn format_for_max_height(max_height: Option<u32>) -> String {
    match max_height {
        None => DEFAULT_FORMAT.to_string(),
        Some(h) => format!(
            "bv*[ext=mp4][height<={h}]+ba[ext=m4a]/b[ext=mp4][height<={h}]/bv*[height<={h}]+ba/b[height<={h}]/{DEFAULT_FORMAT}"
        ),
    }
}

/// 進捗行の目印(`--progress-template`で出力させる)。
const PROGRESS_PREFIX: &str = "[fetchtrove-progress]";

/// 中断要求・プロセスの終了を確認する間隔。
const POLL: Duration = Duration::from_millis(200);

/// エラーメッセージに含める、標準エラー出力の末尾の行数。
const STDERR_TAIL_LINES: usize = 8;

/// yt-dlpの実行方法。
#[derive(Debug, Clone)]
pub struct YtDlpOptions {
    /// yt-dlpの実行ファイル。
    pub program: PathBuf,
    /// ffmpeg(と`ffprobe`)のある場所。`None`ならyt-dlpの既定(PATH)に任せる。
    pub ffmpeg: Option<PathBuf>,
    /// 画質の選び方(`-f`)。
    pub format: String,
    /// 使わせるプロキシ(認証情報を含むURL)と、プロキシを通さないホストの一覧。
    /// `None`なら、起動時の環境変数(`HTTP_PROXY`等)をそのまま引き継ぐ。
    pub proxy: Option<(String, Option<String>)>,
    /// ログインが必要な動画のために渡すcookies.txt(Netscape形式)。
    pub cookies: Option<PathBuf>,
}

/// 取得した動画。
#[derive(Debug)]
pub struct Downloaded {
    /// 動画ファイル(破棄されると削除される)。
    pub file: tempfile::TempPath,
    /// 実際の形式の拡張子(`mp4`/`webm`)。
    pub ext: String,
}

/// `url`(動画のページ)の動画をyt-dlpで取得し、`temp_dir`内の一時ファイルとして
/// 返す。`on_bytes`には、今回受信したバイト数と全体の長さ(分かれば)を渡す。
/// 中断要求があればyt-dlpを終了させ、[`ScraperError::Cancelled`]を返す。
pub fn download(
    options: &YtDlpOptions,
    url: &str,
    temp_dir: &Path,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
) -> Result<Downloaded, ScraperError> {
    let work_dir = work_dir_in(temp_dir)?;
    let output = run(options, download_args(options, work_dir.path()), url, cancel, on_bytes)?;
    take_video(work_dir.path(), temp_dir, url, &output.stderr)
}

/// [`download_work`]で取得した作品1件分。
#[derive(Debug)]
pub struct DownloadedWork {
    pub video: Downloaded,
    /// サムネイル画像のバイト列と拡張子(サイトが提供していれば)。
    pub thumbnail: Option<(Vec<u8>, String)>,
    /// yt-dlpが出力したメタデータ(`--write-info-json`。[`work_metadata`]で読む)。
    pub info: serde_json::Value,
}

/// [`download`]に加えて、メタデータ(タイトル・投稿者・タグ等)とサムネイルも
/// 取得する(プラグインが作品の処理を丸ごとyt-dlpに任せた場合。
/// [`scraper_plugin_protocol::Outcome::YtDlp`])。1回の起動でまとめて取得する。
pub fn download_work(
    options: &YtDlpOptions,
    url: &str,
    temp_dir: &Path,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
) -> Result<DownloadedWork, ScraperError> {
    let work_dir = work_dir_in(temp_dir)?;
    let mut args = download_args(options, work_dir.path());
    args.extend(["--write-info-json".to_string(), "--write-thumbnail".to_string()]);
    let output = run(options, args, url, cancel, on_bytes)?;

    let info_path = work_dir.path().join("video.info.json");
    let info = std::fs::read(&info_path)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .ok_or_else(|| ScraperError::Parse(format!("yt-dlpのメタデータ(info.json)を読めません: {url}")))?;
    let thumbnail = find_thumbnail(work_dir.path());
    let video = take_video(work_dir.path(), temp_dir, url, &output.stderr)?;
    Ok(DownloadedWork { video, thumbnail, info })
}

/// yt-dlpが展開した一覧の1件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListedItem {
    pub url: String,
    pub title: String,
    pub thumbnail_url: Option<String>,
    pub author: Option<String>,
    /// 掲載日時([`published_at`])。平坦な一覧(`--flat-playlist`)では
    /// 入っていないことが多い。
    pub published_at: Option<String>,
}

/// 既知の作品がこの件数だけ続いたら、一覧の残りは取得済みとみなして打ち切る
/// ([`list`]の`is_known`)。新着順の一覧の1ページ分程度。
pub const KNOWN_STREAK_TO_STOP: usize = 30;

/// `url`(動画のページ、投稿者のページ、再生リスト等)を、yt-dlpで動画の一覧に
/// 展開する(`--flat-playlist`。個々の動画のページは取得しない)。動画のページ
/// なら、その1件だけの一覧になる。
///
/// 一覧はyt-dlpが取得した順に1件ずつ受け取る(`--lazy-playlist -j`)。
/// `is_known`が`true`を返す作品が[`KNOWN_STREAK_TO_STOP`]件続いたら、残りは
/// 取得済みとみなしてyt-dlpを止める(新着順の一覧を毎回最後まで読まないため。
/// タスクの「差分のみ」オプションが無効なら`is_known`は常に`false`になり、
/// 最後まで読む)。
pub fn list(
    options: &YtDlpOptions,
    url: &str,
    cancel: &dyn Fn() -> bool,
    is_known: &dyn Fn(&str) -> bool,
) -> Result<Vec<ListedItem>, ScraperError> {
    let mut args = common_args(options);
    args.extend([
        "--flat-playlist".to_string(),
        "--lazy-playlist".to_string(),
        "--dump-json".to_string(),
    ]);
    let mut items = Vec::new();
    let mut known_streak = 0;
    let mut parse_error = None;
    run_with_lines(options, args, url, cancel, &|_, _| {}, &mut |line| {
        let json: serde_json::Value = match serde_json::from_str(line) {
            Ok(json) => json,
            Err(e) => {
                parse_error.get_or_insert_with(|| e.to_string());
                return true;
            }
        };
        let Some(item) = listed_item(&json, url) else {
            return true;
        };
        known_streak = if is_known(&item.url) { known_streak + 1 } else { 0 };
        items.push(item);
        known_streak < KNOWN_STREAK_TO_STOP
    })?;
    if items.is_empty()
        && let Some(e) = parse_error
    {
        return Err(ScraperError::Parse(format!(
            "yt-dlpの一覧の出力を解釈できません: {url}: {e}"
        )));
    }
    Ok(items)
}

/// `--dump-json`の1行(一覧の1件、または単体の動画)を読む。一覧の項目は
/// `url`(無ければ`webpage_url`)、単体の動画(`_type: video`)は指定された
/// `url`のまま使う。
fn listed_item(json: &serde_json::Value, url: &str) -> Option<ListedItem> {
    let is_entry = json.get("_type").and_then(|t| t.as_str()) == Some("url");
    let text = |key: &str| json.get(key).and_then(|s| s.as_str()).map(str::to_string);
    let item_url = if is_entry {
        text("url").or_else(|| text("webpage_url"))?
    } else {
        url.to_string()
    };
    Some(item_from(json, item_url))
}

/// yt-dlpの出力する1件分のJSONから、一覧の1件を作る(URLは呼び出し側が決める)。
fn item_from(v: &serde_json::Value, url: String) -> ListedItem {
    let text = |key: &str| v.get(key).and_then(|s| s.as_str()).map(str::to_string);
    let thumbnail = text("thumbnail").or_else(|| {
        v.get("thumbnails")
            .and_then(|t| t.as_array())
            .and_then(|t| t.last())
            .and_then(|t| t.get("url"))
            .and_then(|u| u.as_str())
            .map(str::to_string)
    });
    ListedItem {
        title: text("title").or_else(|| text("id")).unwrap_or_else(|| url.clone()),
        url,
        thumbnail_url: thumbnail,
        author: text("uploader")
            .or_else(|| text("channel"))
            .or_else(|| text("uploader_id")),
        published_at: published_at(v),
    }
}

/// yt-dlpのメタデータの掲載日時。`timestamp`(UNIX時刻)があれば時刻まで、
/// 無ければ`upload_date`(`YYYYMMDD`。UTCでの日付)の日付だけを使う。
fn published_at(v: &serde_json::Value) -> Option<String> {
    use scraper_plugin_protocol::date::PublishedAt;
    if let Some(secs) = v.get("timestamp").and_then(|t| t.as_f64()) {
        return Some(PublishedAt::from_unix_seconds(secs.floor() as i64).to_string());
    }
    let date = v.get("upload_date")?.as_str()?;
    if date.len() != 8 || !date.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    PublishedAt::from_date(
        date[0..4].parse().ok()?,
        date[4..6].parse().ok()?,
        date[6..8].parse().ok()?,
    )
    .map(|d| d.to_string())
}

/// yt-dlpのメタデータ(`info.json`)から作品のメタデータを作る。`source_url`は
/// 取得を指示されたURL(ダウンロード履歴の照合に使う正規化済みのもの)をそのまま使う。
pub fn work_metadata(
    info: &serde_json::Value,
    source_url: &str,
    kind: crate::model::WorkKind,
) -> crate::model::WorkMetadata {
    let text = |key: &str| {
        info.get(key)
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(str::to_string)
    };
    let title = text("title")
        .or_else(|| text("id"))
        .unwrap_or_else(|| source_url.to_string());
    let author = text("uploader")
        .or_else(|| text("channel"))
        .or_else(|| text("uploader_id"));
    let mut tags: Vec<String> = Vec::new();
    for key in ["tags", "categories"] {
        for tag in info.get(key).and_then(|v| v.as_array()).into_iter().flatten() {
            if let Some(tag) = tag.as_str().map(str::trim).filter(|t| !t.is_empty())
                && !tags.iter().any(|t| t == tag)
            {
                tags.push(tag.to_string());
            }
        }
    }
    crate::model::WorkMetadata::new(title, source_url)
        .author(author)
        .tags(tags)
        .kind(kind)
        .published_at(published_at(info))
}

/// yt-dlpの出力(エラーメッセージに使う標準エラー出力)。
struct RunOutput {
    stderr: String,
}

/// yt-dlpの作業フォルダ。yt-dlpは途中経過のファイル(`.part`・結合前の映像/音声)を
/// 出力先の隣に作るため、1回の取得専用の隠しフォルダを出力先にする(ライブラリの
/// 走査は`.`始まりのフォルダを無視する)。
fn work_dir_in(temp_dir: &Path) -> Result<tempfile::TempDir, ScraperError> {
    tempfile::Builder::new()
        .prefix(".yt-dlp-")
        .tempdir_in(temp_dir)
        .map_err(work_dir_error)
}

fn work_dir_error(e: std::io::Error) -> ScraperError {
    ScraperError::NotSupported(format!("yt-dlpの作業フォルダを用意できません: {e}"))
}

/// yt-dlpを`args -- url`で起動し、終わるまで待つ。進捗行は`on_bytes`へ渡し、
/// 中断要求があればyt-dlpを止めて[`ScraperError::Cancelled`]を返す。失敗
/// (0以外の終了コード)は[`classify_failure`]で分類する。
fn run(
    options: &YtDlpOptions,
    args: Vec<String>,
    url: &str,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
) -> Result<RunOutput, ScraperError> {
    run_with_lines(options, args, url, cancel, on_bytes, &mut |_| true)
}

/// 標準出力の1行分(yt-dlpの読み取りスレッドから届く)。
enum OutputEvent {
    Progress(u64, Option<u64>),
    Line(String),
}

/// [`run`]に加えて、進捗行以外の標準出力を1行ずつ`on_line`へ渡す。`on_line`が
/// `false`を返したら、その時点でyt-dlpを止めて(失敗ではなく)それまでの結果で
/// 終える(一覧を既知の作品で打ち切る場合)。
fn run_with_lines(
    options: &YtDlpOptions,
    args: Vec<String>,
    url: &str,
    cancel: &dyn Fn() -> bool,
    on_bytes: &dyn Fn(u64, Option<u64>),
    on_line: &mut dyn FnMut(&str) -> bool,
) -> Result<RunOutput, ScraperError> {
    let mut command = Command::new(&options.program);
    command
        .args(args)
        .arg("--")
        .arg(url)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some((proxy, no_proxy)) = &options.proxy {
        // 引数で渡すと(認証情報が)プロセス一覧から見えてしまうため、環境変数で渡す。
        for key in [
            "HTTP_PROXY",
            "HTTPS_PROXY",
            "ALL_PROXY",
            "http_proxy",
            "https_proxy",
            "all_proxy",
        ] {
            command.env(key, proxy);
        }
        if let Some(no_proxy) = no_proxy {
            command.env("NO_PROXY", no_proxy).env("no_proxy", no_proxy);
        }
    }
    let mut child = command.spawn().map_err(|e| {
        ScraperError::NotSupported(format!("yt-dlp({})を起動できません: {e}", options.program.display()))
    })?;

    // 標準出力は行ごとに見て、進捗行とそれ以外(一覧のJSON等)を送る。標準エラー
    // 出力はエラーメッセージ用に残す。どちらも読み続けないとパイプが詰まって
    // yt-dlpが止まる。
    let (events_tx, events_rx) = mpsc::channel();
    let stdout = child.stdout.take().expect("pipedにしている");
    let stdout_reader = std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            let event = match parse_progress(&line) {
                Some((done, total)) => OutputEvent::Progress(done, total),
                None => OutputEvent::Line(line),
            };
            if events_tx.send(event).is_err() {
                break;
            }
        }
    });
    let mut stderr = child.stderr.take().expect("pipedにしている");
    let stderr_reader = std::thread::spawn(move || {
        let mut out = String::new();
        let _ = stderr.read_to_string(&mut out);
        out
    });

    let mut tracker = ProgressTracker::default();
    // 届いた1行を処理する。`false`なら呼び出し側が打ち切りを求めている。
    let mut handle = |event: OutputEvent| -> bool {
        match event {
            OutputEvent::Progress(done, total) => {
                let delta = tracker.advance(done);
                if delta > 0 {
                    on_bytes(delta, total);
                }
                true
            }
            OutputEvent::Line(line) => on_line(&line),
        }
    };

    let status = loop {
        match events_rx.recv_timeout(POLL) {
            Ok(event) => {
                if !handle(event) {
                    // 打ち切り: 読み取りスレッドはyt-dlpの終了とともに終わるので待たない。
                    terminate(&mut child);
                    return Ok(RunOutput { stderr: String::new() });
                }
            }
            Err(mpsc::RecvTimeoutError::Timeout | mpsc::RecvTimeoutError::Disconnected) => {}
        }
        if cancel() {
            terminate(&mut child);
            return Err(ScraperError::Cancelled);
        }
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {}
            Err(e) => return Err(ScraperError::NotSupported(format!("yt-dlpの状態を確認できません: {e}"))),
        }
    };
    // 終了後に届いた分(パイプに残っていた行)も処理する。
    let _ = stdout_reader.join();
    for event in events_rx.try_iter() {
        if !handle(event) {
            break;
        }
    }
    let stderr = stderr_reader.join().unwrap_or_default();
    if !status.success() {
        return Err(classify_failure(url, &stderr, status));
    }
    Ok(RunOutput { stderr })
}

/// 作業フォルダ内の動画を、作業フォルダの外(同じ`temp_dir`内)の一時ファイルへ
/// 移す(作業フォルダはこのあと片付けられる)。
fn take_video(work_dir: &Path, temp_dir: &Path, url: &str, stderr: &str) -> Result<Downloaded, ScraperError> {
    let (path, ext) = find_output(work_dir).ok_or_else(|| ScraperError::NoDownloadableContent {
        item: url.to_string(),
        hint: Some(format!(
            "yt-dlpは正常終了しましたが、再生できる形式(mp4/webm)の動画が出力されませんでした{}",
            stderr_tail(stderr).map(|t| format!(": {t}")).unwrap_or_default()
        )),
    })?;
    let file = tempfile::Builder::new()
        .prefix(".yt-dlp-")
        .suffix(&format!(".{ext}"))
        .tempfile_in(temp_dir)
        .map_err(work_dir_error)?
        .into_temp_path();
    std::fs::rename(&path, &file).map_err(work_dir_error)?;
    Ok(Downloaded { file, ext })
}

/// 作業フォルダ内のサムネイル画像(`--write-thumbnail`が`video.<拡張子>`で書く)。
fn find_thumbnail(work_dir: &Path) -> Option<(Vec<u8>, String)> {
    std::fs::read_dir(work_dir).ok()?.find_map(|e| {
        let path = e.ok()?.path();
        let ext = path.extension()?.to_str()?.to_ascii_lowercase();
        if !matches!(ext.as_str(), "jpg" | "jpeg" | "png" | "webp" | "gif" | "avif") {
            return None;
        }
        Some((std::fs::read(&path).ok()?, ext))
    })
}

/// SIGTERMのあと、SIGKILLに切り替えるまで待つ時間。
#[cfg(unix)]
const TERMINATE_GRACE: Duration = Duration::from_secs(5);

/// yt-dlpを止める。
///
/// 配布版のyt-dlp(PyInstallerで1ファイルにまとめたもの)は、起動したプロセスが
/// 実際に処理する子プロセスを立ち上げる。SIGKILLで親だけを止めると子が残って
/// ダウンロードを続けてしまうため、まずSIGTERMを送り(PyInstallerの親は子へ
/// 転送する)、猶予内に終わらなければSIGKILLにする。
#[cfg(unix)]
fn terminate(child: &mut std::process::Child) {
    if let Ok(pid) = libc::pid_t::try_from(child.id()) {
        // SAFETY: 自分が起動し、まだ回収(wait)していない子プロセスのPIDへの
        // シグナル送信で、メモリ安全性に関わる操作は無い。
        unsafe { libc::kill(pid, libc::SIGTERM) };
        let deadline = std::time::Instant::now() + TERMINATE_GRACE;
        while std::time::Instant::now() < deadline {
            if let Ok(Some(_)) = child.try_wait() {
                return;
            }
            std::thread::sleep(POLL);
        }
    }
    let _ = child.kill();
    let _ = child.wait();
}

#[cfg(not(unix))]
fn terminate(child: &mut std::process::Child) {
    let _ = child.kill();
    let _ = child.wait();
}

/// 一覧・取得に共通の引数。
fn common_args(options: &YtDlpOptions) -> Vec<String> {
    let mut args = vec![
        // 利用者の設定ファイル(`~/.config/yt-dlp/config`等)に左右されないようにする。
        "--ignore-config".to_string(),
        "--no-colors".to_string(),
    ];
    if let Some(cookies) = &options.cookies {
        args.push("--cookies".to_string());
        args.push(cookies.display().to_string());
    }
    args
}

fn download_args(options: &YtDlpOptions, work_dir: &Path) -> Vec<String> {
    let mut args = common_args(options);
    args.extend([
        "--no-playlist".to_string(),
        "--no-mtime".to_string(),
        "--newline".to_string(),
        "--progress".to_string(),
        "--progress-template".to_string(),
        format!(
            "download:{PROGRESS_PREFIX} %(progress.downloaded_bytes)s %(progress.total_bytes,progress.total_bytes_estimate)s"
        ),
        "-f".to_string(),
        options.format.clone(),
        "--merge-output-format".to_string(),
        "mp4".to_string(),
        "--remux-video".to_string(),
        "webm>webm/mp4".to_string(),
        "-o".to_string(),
        // `%`はyt-dlpの出力テンプレートの記号なので、作業フォルダのパスに含まれて
        // いれば`%%`にする。
        format!("{}/video.%(ext)s", work_dir.display().to_string().replace('%', "%%")),
    ]);
    if let Some(ffmpeg) = &options.ffmpeg {
        args.push("--ffmpeg-location".to_string());
        args.push(ffmpeg.display().to_string());
    }
    args
}

/// 進捗行(`[fetchtrove-progress] <受信済み> <全体>`)を読む。全体が不明なら
/// yt-dlpは`NA`を出力する。
fn parse_progress(line: &str) -> Option<(u64, Option<u64>)> {
    let mut parts = line.trim().strip_prefix(PROGRESS_PREFIX)?.split_whitespace();
    let parse = |s: &str| s.parse::<f64>().ok().filter(|v| *v >= 0.0).map(|v| v as u64);
    let done = parse(parts.next()?)?;
    let total = parts.next().and_then(parse);
    Some((done, total))
}

/// yt-dlpが報告する「受信済みバイト数」(ファイルごとの累計)を、前回からの
/// 増分に直す。映像と音声を別々に取得する場合、2本目で累計が0から数え直される
/// ため、前回より小さくなったら新しいファイルとみなす。
#[derive(Default)]
struct ProgressTracker {
    last: u64,
}

impl ProgressTracker {
    fn advance(&mut self, done: u64) -> u64 {
        let delta = if done >= self.last { done - self.last } else { done };
        self.last = done;
        delta
    }
}

/// 作業フォルダ内の、再生できる形式の動画(途中経過のファイルを除く)。
fn find_output(dir: &Path) -> Option<(PathBuf, String)> {
    std::fs::read_dir(dir)
        .ok()?
        .filter_map(|e| {
            let path = e.ok()?.path();
            let ext = path.extension()?.to_str()?.to_ascii_lowercase();
            (path.is_file() && matches!(ext.as_str(), "mp4" | "webm")).then_some((path, ext))
        })
        .max_by_key(|(path, _)| std::fs::metadata(path).map(|m| m.len()).unwrap_or(0))
}

fn stderr_tail(stderr: &str) -> Option<String> {
    let lines: Vec<&str> = stderr.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let tail = lines[lines.len().saturating_sub(STDERR_TAIL_LINES)..].join(" / ");
    (!tail.is_empty()).then_some(tail)
}

/// yt-dlpの失敗を[`ScraperError`]に分類する。HTTP 404は、他の取得と同じく
/// 「除外」候補として案内できるよう[`ScraperError::NotFound`]にする。
fn classify_failure(url: &str, stderr: &str, status: std::process::ExitStatus) -> ScraperError {
    let error_lines: Vec<&str> = stderr
        .lines()
        .map(str::trim)
        .filter(|l| l.starts_with("ERROR:"))
        .collect();
    let detail = if error_lines.is_empty() {
        stderr_tail(stderr).unwrap_or_else(|| format!("終了コード {status}"))
    } else {
        error_lines.join(" / ")
    };
    if detail.contains("HTTP Error 404") || detail.contains("404: Not Found") {
        ScraperError::NotFound(format!("404 Not Found: {url}(yt-dlp: {detail})"))
    } else {
        ScraperError::Network(format!("yt-dlpでの取得に失敗しました: {url}: {detail}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // 偽のyt-dlp(シェルスクリプト)を使うUnix限定のテストでだけ使う。
    #[cfg(unix)]
    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-ytdlp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn parse_progress_reads_the_template_output() {
        assert_eq!(
            parse_progress("[fetchtrove-progress] 1024 4096"),
            Some((1024, Some(4096)))
        );
        assert_eq!(
            parse_progress("[fetchtrove-progress] 1024 NA"),
            Some((1024, None)),
            "全体が不明ならNA"
        );
        assert_eq!(
            parse_progress("[fetchtrove-progress] 10.0 2048.5"),
            Some((10, Some(2048))),
            "推定値は小数になることがある"
        );
        assert_eq!(parse_progress("[download] Destination: video.mp4"), None);
    }

    #[test]
    fn progress_tracker_restarts_for_each_downloaded_stream() {
        let mut tracker = ProgressTracker::default();
        assert_eq!(tracker.advance(100), 100);
        assert_eq!(tracker.advance(250), 150);
        assert_eq!(tracker.advance(30), 30, "音声など2本目のファイルは0から数え直される");
        assert_eq!(tracker.advance(80), 50);
    }

    #[test]
    fn listed_item_reads_flat_entries_and_single_videos() {
        let entry = serde_json::json!({
            "_type": "url", "url": "https://www.video.example/video/aaa", "title": "動画A", "uploader": "作者",
            "thumbnails": [{"url": "https://i.example/a-small.jpg"}, {"url": "https://i.example/a.jpg"}]
        });
        assert_eq!(
            listed_item(&entry, "https://www.video.example/profile/someone/videos"),
            Some(ListedItem {
                url: "https://www.video.example/video/aaa".into(),
                title: "動画A".into(),
                thumbnail_url: Some("https://i.example/a.jpg".into()),
                author: Some("作者".into()),
                published_at: None,
            })
        );
        let bare =
            serde_json::json!({"_type": "url", "webpage_url": "https://www.video.example/video/bbb", "id": "bbb"});
        let bare = listed_item(&bare, "https://www.video.example/profile/x").unwrap();
        assert_eq!(
            (bare.url.as_str(), bare.title.as_str()),
            ("https://www.video.example/video/bbb", "bbb")
        );
        assert_eq!(
            listed_item(&serde_json::json!({"_type": "url", "title": "URLなし"}), "u"),
            None
        );

        let single =
            serde_json::json!({"_type": "video", "id": "ccc", "title": "単体", "thumbnail": "https://i.example/c.jpg"});
        let single = listed_item(&single, "https://www.video.example/video/ccc/slug").unwrap();
        assert_eq!(
            single.url, "https://www.video.example/video/ccc/slug",
            "単体の動画は指定されたURLのまま"
        );
        assert_eq!(single.title, "単体");
    }

    #[test]
    fn work_metadata_maps_title_uploader_and_tags() {
        use crate::model::WorkKind;
        let info = serde_json::json!({
            "id": "abc", "title": " タイトル ", "uploader": "投稿者",
            "tags": ["タグ1", "", "タグ2"], "categories": ["タグ2", "カテゴリ"],
            "timestamp": 1759644000.5, "upload_date": "20251005"
        });
        let metadata = work_metadata(&info, "https://www.video.example/video/abc", WorkKind::Video);
        assert_eq!(metadata.title, "タイトル");
        assert_eq!(metadata.author.as_deref(), Some("投稿者"));
        assert_eq!(
            metadata.tags,
            vec!["タグ1", "タグ2", "カテゴリ"],
            "空・重複を除いて合わせる"
        );
        assert_eq!(metadata.source_url, "https://www.video.example/video/abc");
        assert_eq!(metadata.kind, WorkKind::Video);
        assert_eq!(
            metadata.published_at.as_deref(),
            Some("2025-10-05T06:00:00Z"),
            "timestampがあれば時刻まで"
        );

        let date_only = work_metadata(
            &serde_json::json!({"id": "d", "upload_date": "20251005"}),
            "u",
            WorkKind::Video,
        );
        assert_eq!(date_only.published_at.as_deref(), Some("2025-10-05"));

        let bare = work_metadata(
            &serde_json::json!({"id": "xyz", "channel": "チャンネル"}),
            "u",
            WorkKind::Video,
        );
        assert_eq!(
            (bare.title.as_str(), bare.author.as_deref()),
            ("xyz", Some("チャンネル"))
        );
    }

    #[test]
    fn format_for_max_height_limits_the_height_but_falls_back_to_the_default() {
        assert_eq!(format_for_max_height(None), DEFAULT_FORMAT);
        let limited = format_for_max_height(Some(720));
        assert!(
            limited.starts_with("bv*[ext=mp4][height<=720]+ba[ext=m4a]/"),
            "{limited}"
        );
        assert!(
            limited.ends_with(DEFAULT_FORMAT),
            "上限以下が無ければ既定の選び方に戻る: {limited}"
        );
    }

    #[test]
    fn cookies_are_passed_to_both_listing_and_downloading() {
        let options = YtDlpOptions {
            program: PathBuf::from("yt-dlp"),
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: Some(PathBuf::from("/data/tools/yt-dlp-cookies.txt")),
        };
        for args in [common_args(&options), download_args(&options, Path::new("/tmp/work"))] {
            let at = args.iter().position(|a| a == "--cookies").expect("--cookiesが渡ること");
            assert_eq!(args[at + 1], "/data/tools/yt-dlp-cookies.txt");
        }
    }

    #[test]
    fn classify_failure_maps_404_to_not_found() {
        // 終了状態は文言にしか使わないため、OSに依存しない既定値で足りる。
        let status = std::process::ExitStatus::default();
        let err = classify_failure(
            "https://example.com/v/1",
            "WARNING: something\nERROR: [generic] Unable to download webpage: HTTP Error 404: Not Found\n",
            status,
        );
        assert!(matches!(err, ScraperError::NotFound(_)), "{err:?}");

        let err = classify_failure("https://example.com/v/1", "ERROR: Unsupported URL\n", status);
        match err {
            ScraperError::Network(msg) => assert!(msg.contains("Unsupported URL"), "{msg}"),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn download_args_escape_the_output_template_and_pass_the_ffmpeg_location() {
        let options = YtDlpOptions {
            program: PathBuf::from("yt-dlp"),
            ffmpeg: Some(PathBuf::from("/data/tools")),
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };
        let args = download_args(&options, Path::new("/tmp/100%/work"));
        assert!(args.contains(&"--ignore-config".to_string()));
        assert!(args.contains(&"/tmp/100%%/work/video.%(ext)s".to_string()));
        let ffmpeg = args.iter().position(|a| a == "--ffmpeg-location").unwrap();
        assert_eq!(args[ffmpeg + 1], "/data/tools");
    }

    /// yt-dlpの代わりに、引数から出力先を読み取って動画ファイルを書き、
    /// 進捗行を出力するシェルスクリプト。
    #[cfg(unix)]
    fn fake_yt_dlp(dir: &Path, body: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let script = dir.join("fake-yt-dlp");
        std::fs::write(
            &script,
            format!(
                r#"#!/bin/sh
out=""
while [ $# -gt 0 ]; do
  case "$1" in
    -o) out="$2"; shift 2 ;;
    --) url="$2"; break ;;
    *) shift ;;
  esac
done
echo "[fetchtrove-progress] 5 10"
echo "[fetchtrove-progress] 10 10"
{body}
"#
            ),
        )
        .unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script
    }

    #[cfg(unix)]
    #[test]
    fn download_returns_the_video_and_cleans_up_the_work_folder() {
        let dir = temp_dir("download");
        let tools = temp_dir("download-tools");
        let script = fake_yt_dlp(
            &tools,
            r#"file=$(echo "$out" | sed 's/%(ext)s/mp4/'); printf 'video:%s' "$url" > "$file"; : > "${file%.mp4}.f1.part""#,
        );
        let options = YtDlpOptions {
            program: script,
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };
        let received = std::sync::Mutex::new(Vec::new());

        let downloaded = download(&options, "https://example.com/v/1", &dir, &|| false, &|n, total| {
            received.lock().unwrap().push((n, total))
        })
        .unwrap();

        assert_eq!(downloaded.ext, "mp4");
        assert_eq!(
            std::fs::read(&downloaded.file).unwrap(),
            b"video:https://example.com/v/1"
        );
        assert_eq!(*received.lock().unwrap(), vec![(5, Some(10)), (5, Some(10))]);
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        assert_eq!(
            names.len(),
            1,
            "作業フォルダが片付けられ、動画だけが残ること: {names:?}"
        );
        drop(downloaded);
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&tools).ok();
    }

    #[cfg(unix)]
    #[test]
    fn download_work_also_returns_the_metadata_and_thumbnail() {
        let dir = temp_dir("download-work");
        let tools = temp_dir("download-work-tools");
        let script = fake_yt_dlp(
            &tools,
            r#"base=$(echo "$out" | sed 's/\.%(ext)s//')
printf 'video' > "$base.mp4"
printf 'thumb' > "$base.jpg"
printf '{"id":"abc","title":"動画のタイトル","uploader":"投稿者","tags":["タグ"]}' > "$base.info.json""#,
        );
        let options = YtDlpOptions {
            program: script,
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };

        let work = download_work(
            &options,
            "https://www.video.example/video/abc",
            &dir,
            &|| false,
            &|_, _| {},
        )
        .unwrap();
        assert_eq!(std::fs::read(&work.video.file).unwrap(), b"video");
        assert_eq!(work.thumbnail, Some((b"thumb".to_vec(), "jpg".to_string())));
        assert_eq!(work.info["title"], "動画のタイトル");
        drop(work);
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            0,
            "作業フォルダ・動画とも片付けられること"
        );
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&tools).ok();
    }

    #[cfg(unix)]
    fn list_options(body: &str, name: &str) -> (YtDlpOptions, PathBuf) {
        let tools = temp_dir(name);
        let script = fake_yt_dlp(&tools, body);
        let options = YtDlpOptions {
            program: script,
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };
        (options, tools)
    }

    #[cfg(unix)]
    #[test]
    fn list_reads_one_json_line_per_entry() {
        let (options, tools) = list_options(
            r#"echo '{"_type":"url","url":"https://www.video.example/video/a","title":"A"}'
echo '{"_type":"url","url":"https://www.video.example/video/b","title":"B"}'"#,
            "list-tools",
        );
        let items = list(
            &options,
            "https://www.video.example/profile/x/videos",
            &|| false,
            &|_| false,
        )
        .unwrap();
        let urls: Vec<_> = items.iter().map(|i| i.url.as_str()).collect();
        assert_eq!(
            urls,
            vec!["https://www.video.example/video/a", "https://www.video.example/video/b"]
        );
        std::fs::remove_dir_all(&tools).ok();
    }

    /// 既知の作品が続いたら、yt-dlpが一覧の残りを出し終えるのを待たずに打ち切ること。
    #[cfg(unix)]
    #[test]
    fn list_stops_after_a_streak_of_known_items() {
        let (options, tools) = list_options(
            r#"echo '{"_type":"url","url":"https://www.video.example/video/new","title":"新着"}'
i=0
while [ $i -lt 100 ]; do
  echo "{\"_type\":\"url\",\"url\":\"https://www.video.example/video/old$i\",\"title\":\"既知\"}"
  i=$((i+1))
done
sleep 30"#,
            "list-stop-tools",
        );
        let started = std::time::Instant::now();
        let items = list(
            &options,
            "https://www.video.example/profile/x/videos",
            &|| false,
            &|url| url.contains("/old"),
        )
        .unwrap();
        assert_eq!(items.len(), 1 + KNOWN_STREAK_TO_STOP, "新着1件+既知が続いた分で止まる");
        assert_eq!(items[0].url, "https://www.video.example/video/new");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "yt-dlpの終了を待たずに打ち切ること"
        );
        std::fs::remove_dir_all(&tools).ok();
    }

    #[cfg(unix)]
    #[test]
    fn download_reports_yt_dlp_errors_and_leaves_nothing_behind() {
        let dir = temp_dir("download-error");
        let tools = temp_dir("download-error-tools");
        let script = fake_yt_dlp(&tools, "echo 'ERROR: [generic] HTTP Error 404: Not Found' >&2; exit 1");
        let options = YtDlpOptions {
            program: script,
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };

        let err = download(&options, "https://example.com/v/404", &dir, &|| false, &|_, _| {}).unwrap_err();
        assert!(matches!(err, ScraperError::NotFound(_)), "{err:?}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&tools).ok();
    }

    #[cfg(unix)]
    #[test]
    fn download_stops_yt_dlp_when_cancelled() {
        let dir = temp_dir("download-cancel");
        let tools = temp_dir("download-cancel-tools");
        let script = fake_yt_dlp(&tools, "sleep 30");
        let options = YtDlpOptions {
            program: script,
            ffmpeg: None,
            format: DEFAULT_FORMAT.into(),
            proxy: None,
            cookies: None,
        };
        let started = std::time::Instant::now();
        let calls = std::sync::atomic::AtomicUsize::new(0);
        let cancel = || calls.fetch_add(1, std::sync::atomic::Ordering::Relaxed) >= 2;

        let err = download(&options, "https://example.com/v/1", &dir, &cancel, &|_, _| {}).unwrap_err();
        assert!(matches!(err, ScraperError::Cancelled), "{err:?}");
        assert!(
            started.elapsed() < Duration::from_secs(10),
            "sleepの終わりを待たずに止めること"
        );
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(&dir).ok();
        std::fs::remove_dir_all(&tools).ok();
    }
}
