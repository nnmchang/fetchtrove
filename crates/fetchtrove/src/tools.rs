//! 外部ツール(yt-dlp・ffmpeg)の配置場所の解決と、自動導入。
//!
//! 動画配信サイトからの取得はyt-dlpに任せる(プラグインが`ImageRef`で指示する)。
//! yt-dlpはサイト側の変更に追従するため頻繁に更新されるので、管理画面から
//! 導入・更新できるようにしている。
//!
//! # 置き場所
//!
//! 1. 環境変数(`FETCHTROVE_YTDLP_PATH`/`FETCHTROVE_FFMPEG_PATH`)で指定
//!    されていれば、それを使う(システムに導入済みのものを使う場合)。
//! 2. 無ければ、データフォルダ直下の`tools/`に自動導入したものを使う。
//!
//! 実行ファイルのパスを管理画面から自由に指定できるようにはしない(管理者の
//! アカウントが乗っ取られた場合に、任意のプログラムを実行させられてしまうため)。
//!
//! # 自動導入
//!
//! 実行中のOS/CPU向けの配布物([`assets_for`])と、同じリリースのチェックサム
//! ファイルを取得し、SHA-256が一致した場合だけ配置する。配布元はGitHub Releases
//! (macOS向けのffmpegだけはmartin-riedl.de)。配置前に
//! 実際に起動してバージョンを取得できることも確認する(C標準ライブラリの
//! 不一致などで動かない配布物を置いてしまわないため)。通信はすべて
//! [`Fetcher`]を通すため、画面で設定したプロキシも効く。

use std::io::{BufReader, Read, Seek};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, bail};
use sha2::{Digest, Sha256};

use crate::http::Fetcher;

/// 自動導入・場所の解決の対象となる外部ツール。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Tool {
    YtDlp,
    Ffmpeg,
}

impl Tool {
    pub const ALL: [Tool; 2] = [Tool::YtDlp, Tool::Ffmpeg];

    /// API・画面で使う識別子。
    pub fn id(self) -> &'static str {
        match self {
            Tool::YtDlp => "yt-dlp",
            Tool::Ffmpeg => "ffmpeg",
        }
    }

    pub fn parse(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|t| t.id() == id)
    }

    /// 場所を上書きする環境変数。
    pub fn env_var(self) -> &'static str {
        match self {
            Tool::YtDlp => "FETCHTROVE_YTDLP_PATH",
            Tool::Ffmpeg => "FETCHTROVE_FFMPEG_PATH",
        }
    }

    /// 自動導入で`tools/`に置く実行ファイル名(拡張子を除く)。先頭が本体。
    /// ffmpegは、yt-dlpが動画の結合・変換後の確認に使う`ffprobe`も一緒に置く。
    fn binaries(self) -> &'static [&'static str] {
        match self {
            Tool::YtDlp => &["yt-dlp"],
            Tool::Ffmpeg => &["ffmpeg", "ffprobe"],
        }
    }

    fn version_arg(self) -> &'static str {
        match self {
            Tool::YtDlp => "--version",
            Tool::Ffmpeg => "-version",
        }
    }
}

/// 実行ファイル名に、OSの実行ファイル拡張子を付ける(Windowsなら`.exe`)。
fn exe_name(name: &str) -> String {
    format!("{name}{}", std::env::consts::EXE_SUFFIX)
}

/// ツールの場所がどこから決まったか。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolSource {
    /// 環境変数で指定されている。
    Env,
    /// `tools/`に自動導入したもの。
    Managed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolLocation {
    pub path: PathBuf,
    pub source: ToolSource,
}

/// `tool`の実行ファイルの場所。環境変数の指定を優先し(ファイルが無くても
/// 指定どおりのパスを返す。管理画面で「指定されているが見つからない」と
/// 分かるように)、無ければ`tools_dir`に導入済みのものを返す。どちらも
/// 無ければ`None`。
pub fn locate(tools_dir: &Path, tool: Tool) -> Option<ToolLocation> {
    if let Some(path) = std::env::var_os(tool.env_var()).filter(|v| !v.is_empty()) {
        return Some(ToolLocation {
            path: PathBuf::from(path),
            source: ToolSource::Env,
        });
    }
    let path = managed_path(tools_dir, tool);
    path.is_file().then_some(ToolLocation {
        path,
        source: ToolSource::Managed,
    })
}

/// 管理画面から登録した、yt-dlpに渡すcookies.txt(Netscape形式)の置き場所。
/// ログインが必要な動画を取得するために使う(認証情報そのものなので、書き込む
/// 側は所有者だけが読める権限で置くこと)。
pub fn cookies_path(tools_dir: &Path) -> PathBuf {
    tools_dir.join("yt-dlp-cookies.txt")
}

/// cookies.txtとして受け付けられる内容か(Netscape形式: 先頭のコメント行か、
/// タブ区切りで7項目の行が1行以上あること)。明らかに別のもの(JSONでの書き出し
/// 等)を登録してyt-dlpが失敗し続けるのを、登録の時点で防ぐ。
pub fn looks_like_cookies_txt(content: &str) -> bool {
    let mut has_cookie = false;
    for line in content.lines().map(str::trim_end) {
        if line.is_empty() {
            continue;
        }
        // `#HttpOnly_`で始まる行はコメントではなくHttpOnlyのcookie。
        if let Some(rest) = line.strip_prefix("#HttpOnly_") {
            has_cookie |= rest.split('\t').count() == 7;
            continue;
        }
        if line.starts_with('#') {
            continue;
        }
        if line.split('\t').count() != 7 {
            return false;
        }
        has_cookie = true;
    }
    has_cookie
}

/// `tools_dir`に自動導入した場合の本体のパス。
pub fn managed_path(tools_dir: &Path, tool: Tool) -> PathBuf {
    tools_dir.join(exe_name(tool.binaries()[0]))
}

/// バージョン確認の起動を待つ上限(PyInstallerで固めたyt-dlpは初回起動時に
/// 展開が走るため、少し長めにとる)。
const VERSION_TIMEOUT: Duration = Duration::from_secs(30);

/// 実行ファイルを起動してバージョン文字列を得る(yt-dlpは`2026.08.19`、
/// ffmpegは`ffmpeg version`に続く部分)。起動できない・時間内に終わらない
/// 場合はエラー。
pub fn version(path: &Path, tool: Tool) -> anyhow::Result<String> {
    let out = run(Command::new(path).arg(tool.version_arg()), path, VERSION_TIMEOUT)?;
    parse_version(tool, &String::from_utf8_lossy(&out))
        .with_context(|| format!("{}のバージョンを読み取れません", path.display()))
}

/// 動画から1フレームを切り出すのを待つ上限。
const FRAME_TIMEOUT: Duration = Duration::from_secs(30);

/// 動画`video`の1秒の位置(それより短ければ先頭)のフレームを、`max_dim`以下に
/// 縮小したPNGで得る。`ffmpeg`は実行ファイルのパス。
pub fn video_frame(ffmpeg: &Path, video: &Path, max_dim: u32) -> anyhow::Result<Vec<u8>> {
    // 名前に`:`などを含むパスを、プロトコルの指定と解釈させない。
    let mut input = std::ffi::OsString::from("file:");
    input.push(video);
    for start in ["1", "0"] {
        let mut command = Command::new(ffmpeg);
        command
            .args(["-nostdin", "-v", "error"])
            // 動画を装ったプレイリストに、通信や他のファイルの読み込みをさせない。
            .args(["-protocol_whitelist", "file"])
            .args(["-format_whitelist", "mov,mp4,m4a,3gp,3g2,mj2,matroska,webm"])
            .args(["-ss", start, "-i"])
            .arg(&input)
            .args(["-frames:v", "1", "-an", "-sn", "-vf"])
            .arg(format!(
                "scale={max_dim}:{max_dim}:force_original_aspect_ratio=decrease"
            ))
            .args(["-c:v", "png", "-f", "image2pipe", "pipe:1"]);
        let frame = run(&mut command, ffmpeg, FRAME_TIMEOUT)?;
        // 指定の位置より短い動画では、何も出力せずに成功する。
        if !frame.is_empty() {
            return Ok(frame);
        }
    }
    bail!("動画からフレームを取り出せませんでした: {}", video.display())
}

/// `command`(実行ファイルは`path`)を実行し、標準出力を得る。起動できない・`timeout`内に
/// 終わらない・失敗した場合はエラー。
fn run(command: &mut Command, path: &Path, timeout: Duration) -> anyhow::Result<Vec<u8>> {
    let mut child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .with_context(|| format!("{}を起動できません", path.display()))?;
    let mut stdout = child.stdout.take().context("標準出力を取得できません")?;
    // 出力が多くてもパイプが詰まらないよう、別スレッドで読み切る。
    let reader = std::thread::spawn(move || {
        let mut out = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        out
    });

    let deadline = Instant::now() + timeout;
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if Instant::now() >= deadline {
            let _ = child.kill();
            let _ = child.wait();
            bail!("{}が{}秒以内に終了しませんでした", path.display(), timeout.as_secs());
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    let out = reader.join().unwrap_or_default();
    if !status.success() {
        bail!("{}の実行に失敗しました({status})", path.display());
    }
    Ok(out)
}

fn parse_version(tool: Tool, output: &str) -> Option<String> {
    let first = output.lines().map(str::trim).find(|l| !l.is_empty())?;
    match tool {
        Tool::YtDlp => Some(first.to_string()),
        Tool::Ffmpeg => first
            .strip_prefix("ffmpeg version ")
            .and_then(|rest| rest.split_whitespace().next())
            .map(str::to_string),
    }
}

/// 配布物の形式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum AssetKind {
    /// そのまま実行ファイル(配置するときの名前。拡張子を除く)。
    Binary(&'static str),
    /// `.tar.xz`の中の`bin/`に実行ファイルがある(ffmpegのLinux向け)。
    TarXz,
    /// `.zip`の中の`bin/`に実行ファイルがある(ffmpegのWindows向け)。
    Zip,
    /// `.zip`の中に、この名前の実行ファイルが1つある(ffmpegのmacOS向け)。
    SingleZip(&'static str),
}

/// 配布物のSHA-256の期待値の得かた。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Checksum {
    /// 同じリリースのチェックサムファイル(`<sha256>  <ファイル名>`の行が並ぶ)のURL。
    File(String),
    /// 配布物のURLの転送先(版ごとのURL)に`.sha256`を付けたURL。最新版のURL自体には
    /// チェックサムが無い配布元向け。
    BesideRedirectTarget,
}

/// 導入する配布物1つ分。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Asset {
    pub url: String,
    pub checksum: Checksum,
    /// 配布物の名前(チェックサムファイル内での名前でもある)。
    pub file_name: String,
    kind: AssetKind,
}

const YT_DLP_RELEASE: &str = "https://github.com/yt-dlp/yt-dlp/releases/latest/download";
const FFMPEG_RELEASE: &str = "https://github.com/yt-dlp/FFmpeg-Builds/releases/latest/download";

/// macOS向けのffmpeg。上の配布元にはmacOS向けが無いため、別の配布元を使う。
/// 最新リリースへの固定のURLで、版ごとのURLへ転送される。
const FFMPEG_MACOS_RELEASE: &str = "https://ffmpeg.martin-riedl.de/redirect/latest/macos";

/// macOS向けのffmpegとffprobe(1つずつ別の`.zip`で配布されている)。
fn macos_ffmpeg_assets(arch: &str) -> Option<Vec<Asset>> {
    let arch = match arch {
        "aarch64" => "arm64",
        "x86_64" => "amd64",
        _ => return None,
    };
    let assets = ["ffmpeg", "ffprobe"].map(|name| Asset {
        url: format!("{FFMPEG_MACOS_RELEASE}/{arch}/release/{name}.zip"),
        checksum: Checksum::BesideRedirectTarget,
        file_name: format!("{name}.zip"),
        kind: AssetKind::SingleZip(name),
    });
    Some(assets.into())
}

/// `os`/`arch`(`std::env::consts`の値)向けの配布物。全部を導入してはじめて
/// `tool`の実行ファイルが揃う。自動導入に対応していない組み合わせでは`None`
/// (環境変数でパスを指定してもらう)。
pub fn assets_for(tool: Tool, os: &str, arch: &str) -> Option<Vec<Asset>> {
    if (tool, os) == (Tool::Ffmpeg, "macos") {
        return macos_ffmpeg_assets(arch);
    }
    let (base, checksums, file_name, kind) = match (tool, os, arch) {
        (Tool::YtDlp, "linux", "x86_64") => (
            YT_DLP_RELEASE,
            "SHA2-256SUMS",
            "yt-dlp_linux",
            AssetKind::Binary("yt-dlp"),
        ),
        (Tool::YtDlp, "linux", "aarch64") => (
            YT_DLP_RELEASE,
            "SHA2-256SUMS",
            "yt-dlp_linux_aarch64",
            AssetKind::Binary("yt-dlp"),
        ),
        (Tool::YtDlp, "windows", "x86_64") => (
            YT_DLP_RELEASE,
            "SHA2-256SUMS",
            "yt-dlp.exe",
            AssetKind::Binary("yt-dlp"),
        ),
        (Tool::YtDlp, "windows", "aarch64") => (
            YT_DLP_RELEASE,
            "SHA2-256SUMS",
            "yt-dlp_arm64.exe",
            AssetKind::Binary("yt-dlp"),
        ),
        (Tool::YtDlp, "macos", _) => (
            YT_DLP_RELEASE,
            "SHA2-256SUMS",
            "yt-dlp_macos",
            AssetKind::Binary("yt-dlp"),
        ),
        (Tool::Ffmpeg, "linux", "x86_64") => (
            FFMPEG_RELEASE,
            "checksums.sha256",
            "ffmpeg-master-latest-linux64-gpl.tar.xz",
            AssetKind::TarXz,
        ),
        (Tool::Ffmpeg, "linux", "aarch64") => (
            FFMPEG_RELEASE,
            "checksums.sha256",
            "ffmpeg-master-latest-linuxarm64-gpl.tar.xz",
            AssetKind::TarXz,
        ),
        (Tool::Ffmpeg, "windows", "x86_64") => (
            FFMPEG_RELEASE,
            "checksums.sha256",
            "ffmpeg-master-latest-win64-gpl.zip",
            AssetKind::Zip,
        ),
        (Tool::Ffmpeg, "windows", "aarch64") => (
            FFMPEG_RELEASE,
            "checksums.sha256",
            "ffmpeg-master-latest-winarm64-gpl.zip",
            AssetKind::Zip,
        ),
        _ => return None,
    };
    Some(vec![Asset {
        url: format!("{base}/{file_name}"),
        checksum: Checksum::File(format!("{base}/{checksums}")),
        file_name: file_name.to_string(),
        kind,
    }])
}

/// 実行中の環境向けの配布物([`assets_for`])。
pub fn current_assets(tool: Tool) -> Option<Vec<Asset>> {
    assets_for(tool, std::env::consts::OS, std::env::consts::ARCH)
}

/// 自動導入の進み具合。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallProgress {
    /// 取得・検証・展開など、件数の無い工程。
    Step(String),
    /// 配布物をダウンロード中。`total`は分かれば全体のバイト数。
    Downloading { done: u64, total: Option<u64> },
}

/// `tool`を、`assets`の配布物から`tools_dir`へ導入する(導入済みなら置き換える)。
///
/// 途中で失敗・中断した場合、既存の導入物はそのまま残る(新しい実行ファイルは
/// 検証が済んでから、名前の変更で差し替える)。
pub fn install(
    fetcher: &Fetcher,
    tools_dir: &Path,
    tool: Tool,
    assets: &[Asset],
    cancel: &dyn Fn() -> bool,
    on_progress: &dyn Fn(InstallProgress),
) -> anyhow::Result<String> {
    std::fs::create_dir_all(tools_dir)
        .with_context(|| format!("ツール用のフォルダを作れません: {}", tools_dir.display()))?;

    // 全部の検証が済むまで何も配置しない(ffmpegだけ新しくなる、等を防ぐ)。
    let mut staged = Vec::new();
    for asset in assets {
        staged.extend(fetch_binaries(fetcher, tools_dir, tool, asset, cancel, on_progress)?);
    }
    for (name, _) in &staged {
        if !tool.binaries().contains(name) {
            bail!("想定外のファイルを展開しました: {name}");
        }
    }
    let missing: Vec<_> = tool
        .binaries()
        .iter()
        .filter(|name| !staged.iter().any(|(n, _)| n == *name))
        .collect();
    if !missing.is_empty() {
        bail!("{}の配布物に{missing:?}が含まれていません", tool.id());
    }

    on_progress(InstallProgress::Step("起動を確認中".into()));
    for (_, path) in &staged {
        set_executable(path)?;
    }
    let main = &staged
        .iter()
        .find(|(n, _)| *n == tool.binaries()[0])
        .expect("上で確認済み")
        .1;
    let version = version(main, tool)?;

    for (name, path) in staged {
        let dest = tools_dir.join(exe_name(name));
        path.persist(&dest)
            .map_err(|e| anyhow::anyhow!("{}を配置できません: {}", dest.display(), e.error))?;
    }
    Ok(version)
}

/// 配布物1つを取得・検証し、中の実行ファイルを`tools_dir`の一時ファイルとして
/// 用意する(名前 → 一時ファイル)。
fn fetch_binaries(
    fetcher: &Fetcher,
    tools_dir: &Path,
    tool: Tool,
    asset: &Asset,
    cancel: &dyn Fn() -> bool,
    on_progress: &dyn Fn(InstallProgress),
) -> anyhow::Result<Vec<(&'static str, tempfile::TempPath)>> {
    on_progress(InstallProgress::Step("チェックサムを取得中".into()));
    let (url, checksums_url) = match &asset.checksum {
        Checksum::File(checksums_url) => (asset.url.clone(), checksums_url.clone()),
        // 途中で新しい版が出ても食い違わないよう、配布物も転送先から取得する。
        Checksum::BesideRedirectTarget => {
            let url = fetcher.resolve_redirects(&asset.url, cancel)?;
            let checksums_url = format!("{url}.sha256");
            (url, checksums_url)
        }
    };
    let checksums = fetcher.get_bytes(&checksums_url, cancel)?;
    let expected = parse_checksums(&String::from_utf8_lossy(&checksums), &asset.file_name)
        .with_context(|| format!("チェックサムファイルに{}が見つかりません", asset.file_name))?;

    let done = std::sync::atomic::AtomicU64::new(0);
    let downloaded = fetcher.download_to_file(&url, Some(tools_dir), cancel, &|n, total| {
        let done = done.fetch_add(n, std::sync::atomic::Ordering::Relaxed) + n;
        on_progress(InstallProgress::Downloading { done, total });
    })?;

    on_progress(InstallProgress::Step("チェックサムを検証中".into()));
    let actual = sha256_file(&downloaded)?;
    if !actual.eq_ignore_ascii_case(&expected) {
        bail!(
            "ダウンロードした{}のチェックサムが一致しません(期待値 {expected}、実際 {actual})",
            asset.file_name
        );
    }

    match asset.kind {
        AssetKind::Binary(name) => Ok(vec![(name, downloaded)]),
        AssetKind::TarXz => {
            on_progress(InstallProgress::Step("展開中".into()));
            let tar = tempfile::NamedTempFile::new_in(tools_dir)?;
            let mut tar_file = tar.reopen()?;
            lzma_rs::xz_decompress(&mut BufReader::new(std::fs::File::open(&downloaded)?), &mut tar_file)
                .map_err(|e| anyhow::anyhow!("{}を展開できません: {e:?}", asset.file_name))?;
            drop(downloaded);
            tar_file.rewind()?;
            extract_binaries_from_tar(tar_file, tool, tools_dir)
        }
        AssetKind::Zip => {
            on_progress(InstallProgress::Step("展開中".into()));
            let zip = std::fs::File::open(&downloaded)?;
            extract_binaries_from_zip(zip, tools_dir, |path| binary_name_in_archive(tool, path))
        }
        AssetKind::SingleZip(name) => {
            on_progress(InstallProgress::Step("展開中".into()));
            let zip = std::fs::File::open(&downloaded)?;
            extract_binaries_from_zip(zip, tools_dir, |path| {
                (path.rsplit('/').next() == Some(name)).then_some(name)
            })
        }
    }
}

/// `tools_dir`に自動導入した`tool`を削除する(環境変数で指定したものには触れない)。
pub fn uninstall(tools_dir: &Path, tool: Tool) -> anyhow::Result<()> {
    for name in tool.binaries() {
        let path = tools_dir.join(exe_name(name));
        match std::fs::remove_file(&path) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(e).with_context(|| format!("{}を削除できません", path.display())),
        }
    }
    Ok(())
}

/// `sha256sum`形式(`<16進ハッシュ>  <ファイル名>`、ファイル名の前に`*`が付く
/// こともある)の内容から、`file_name`の行のハッシュを取り出す。
fn parse_checksums(content: &str, file_name: &str) -> Option<String> {
    content.lines().find_map(|line| {
        let (hash, name) = line.trim().split_once(char::is_whitespace)?;
        let name = name.trim().trim_start_matches('*');
        (name == file_name && hash.len() == 64 && hash.chars().all(|c| c.is_ascii_hexdigit())).then(|| hash.to_string())
    })
}

/// `bytes`のSHA-256(16進)。
pub(crate) fn sha256_hex(bytes: &[u8]) -> String {
    Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
}

fn sha256_file(path: &Path) -> anyhow::Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    std::io::copy(&mut file, &mut hasher)?;
    Ok(hasher.finalize().iter().map(|b| format!("{b:02x}")).collect())
}

/// アーカイブ内のパスが`tool`の実行ファイル(`.../bin/<名前>[.exe]`)なら、その名前。
fn binary_name_in_archive(tool: Tool, entry_path: &str) -> Option<&'static str> {
    let mut parts = entry_path.rsplit(['/', '\\']);
    let file = parts.next()?;
    if parts.next()? != "bin" {
        return None;
    }
    tool.binaries()
        .iter()
        .copied()
        .find(|name| file == *name || file == format!("{name}.exe"))
}

/// アーカイブ内の実行ファイルを`tools_dir`の一時ファイルへ書き出す。
fn stage(reader: &mut dyn Read, tools_dir: &Path) -> anyhow::Result<tempfile::TempPath> {
    let mut staged = tempfile::NamedTempFile::new_in(tools_dir)?;
    std::io::copy(reader, &mut staged)?;
    Ok(staged.into_temp_path())
}

fn extract_binaries_from_tar(
    tar: impl Read,
    tool: Tool,
    tools_dir: &Path,
) -> anyhow::Result<Vec<(&'static str, tempfile::TempPath)>> {
    let mut archive = tar::Archive::new(tar);
    let mut staged = Vec::new();
    for entry in archive.entries()? {
        let mut entry = entry?;
        if !entry.header().entry_type().is_file() {
            continue;
        }
        let path = entry.path()?.to_string_lossy().into_owned();
        if let Some(name) = binary_name_in_archive(tool, &path) {
            staged.push((name, stage(&mut entry, tools_dir)?));
        }
    }
    Ok(staged)
}

/// `binary_name`は、zip内のパスが取り出す実行ファイルならその名前を返す。
fn extract_binaries_from_zip(
    zip: impl Read + Seek,
    tools_dir: &Path,
    binary_name: impl Fn(&str) -> Option<&'static str>,
) -> anyhow::Result<Vec<(&'static str, tempfile::TempPath)>> {
    let mut archive = zip::ZipArchive::new(zip)?;
    let mut staged = Vec::new();
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i)?;
        if !entry.is_file() {
            continue;
        }
        if let Some(name) = binary_name(entry.name()) {
            staged.push((name, stage(&mut entry, tools_dir)?));
        }
    }
    Ok(staged)
}

#[cfg(unix)]
fn set_executable(path: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))?;
    Ok(())
}

#[cfg(not(unix))]
fn set_executable(_path: &Path) -> anyhow::Result<()> {
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    // 以下は、偽の配布物をローカルのHTTPサーバーから導入するテスト(実行ファイルの
    // 代わりにシェルスクリプトを使うためUnix限定)でだけ使う。
    #[cfg(unix)]
    use crate::concurrency::DomainLimits;
    #[cfg(unix)]
    use crate::http::HttpOptions;
    #[cfg(unix)]
    use std::collections::HashMap;
    #[cfg(unix)]
    use std::net::TcpListener;
    #[cfg(unix)]
    use std::sync::Arc;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-tools-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// パス → 本文 の表どおりに応答する最小限のHTTPサーバー。本文が`redirect:`で
    /// 始まるなら、続きのパスへ転送する。
    #[cfg(unix)]
    fn serve(files: HashMap<String, Vec<u8>>) -> u16 {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let files = Arc::new(files);
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                let mut stream = stream.unwrap();
                let files = Arc::clone(&files);
                std::thread::spawn(move || {
                    let mut buf = [0u8; 2048];
                    let n = stream.read(&mut buf).unwrap_or(0);
                    let request = String::from_utf8_lossy(&buf[..n]);
                    let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                    match files.get(&path) {
                        Some(body) if body.starts_with(b"redirect:") => {
                            let to = String::from_utf8_lossy(&body["redirect:".len()..]).into_owned();
                            let head = format!(
                                "HTTP/1.1 307 Temporary Redirect\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                            );
                            let _ = stream.write_all(head.as_bytes());
                        }
                        Some(body) => {
                            let head = format!(
                                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                body.len()
                            );
                            let _ = stream.write_all(head.as_bytes());
                            let _ = stream.write_all(body);
                        }
                        None => {
                            let _ = stream
                                .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
                        }
                    }
                });
            }
        });
        port
    }

    #[cfg(unix)]
    fn fetcher() -> Arc<Fetcher> {
        let fetcher = Fetcher::with_options(DomainLimits::unlimited(), HttpOptions::default()).unwrap();
        fetcher.set_min_interval_ms(0);
        fetcher
    }

    #[cfg(unix)]
    fn sha256_hex(bytes: &[u8]) -> String {
        Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect()
    }

    /// `--version`/`-version`に`output`を出力する、実行可能なシェルスクリプト。
    #[cfg(unix)]
    fn fake_binary(output: &str) -> Vec<u8> {
        format!("#!/bin/sh\necho '{output}'\n").into_bytes()
    }

    /// 配布物が1つだけの環境の、その配布物。
    fn only_asset(tool: Tool, os: &str, arch: &str) -> Asset {
        let mut assets = assets_for(tool, os, arch).unwrap();
        assert_eq!(assets.len(), 1);
        assets.remove(0)
    }

    #[test]
    fn assets_for_macos_ffmpeg_picks_the_latest_release_for_the_cpu() {
        for (arch, dir) in [("aarch64", "arm64"), ("x86_64", "amd64")] {
            let assets = assets_for(Tool::Ffmpeg, "macos", arch).unwrap();
            assert_eq!(assets.len(), 2);
            for (asset, name) in assets.iter().zip(["ffmpeg", "ffprobe"]) {
                assert_eq!(
                    asset.url,
                    format!("https://ffmpeg.martin-riedl.de/redirect/latest/macos/{dir}/release/{name}.zip")
                );
                assert_eq!(asset.file_name, format!("{name}.zip"));
                assert_eq!(asset.checksum, Checksum::BesideRedirectTarget);
                assert_eq!(asset.kind, AssetKind::SingleZip(name));
            }
        }
    }

    /// 実行ファイル1つだけのzip。
    #[cfg(unix)]
    fn single_zip(name: &str, body: &[u8]) -> Vec<u8> {
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        zip.start_file(name, zip::write::SimpleFileOptions::default()).unwrap();
        zip.write_all(body).unwrap();
        zip.finish().unwrap().into_inner()
    }

    /// macOS向けと同じく、最新版のURLから版ごとのURLへ転送し、その隣に
    /// チェックサムを置くサーバーと、その配布物。`tampered`の配布物は
    /// チェックサムが合わない。
    #[cfg(unix)]
    fn serve_macos_ffmpeg(tampered: Option<&str>) -> Vec<Asset> {
        let mut files = HashMap::new();
        for name in ["ffmpeg", "ffprobe"] {
            let zip = single_zip(name, &fake_binary(&format!("{name} version 9.1 Copyright")));
            let hash = if tampered == Some(name) {
                "0".repeat(64)
            } else {
                sha256_hex(&zip)
            };
            files.insert(
                format!("/latest/{name}.zip"),
                format!("redirect:/download/9.1/{name}.zip").into_bytes(),
            );
            files.insert(format!("/download/9.1/{name}.zip"), zip);
            files.insert(
                format!("/download/9.1/{name}.zip.sha256"),
                format!("{hash}  {name}.zip\n").into_bytes(),
            );
        }
        let port = serve(files);
        ["ffmpeg", "ffprobe"]
            .into_iter()
            .map(|name| Asset {
                url: format!("http://127.0.0.1:{port}/latest/{name}.zip"),
                checksum: Checksum::BesideRedirectTarget,
                file_name: format!("{name}.zip"),
                kind: AssetKind::SingleZip(name),
            })
            .collect()
    }

    #[cfg(unix)]
    #[test]
    fn install_follows_the_latest_url_and_verifies_against_the_checksum_beside_the_target() {
        let dir = temp_dir("install-separate");
        let assets = serve_macos_ffmpeg(None);

        let version = install(&fetcher(), &dir, Tool::Ffmpeg, &assets, &|| false, &|_| {}).unwrap();

        assert_eq!(version, "9.1");
        for name in ["ffmpeg", "ffprobe"] {
            assert_eq!(
                std::fs::read(dir.join(name)).unwrap(),
                fake_binary(&format!("{name} version 9.1 Copyright"))
            );
        }
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            2,
            "一時ファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn install_places_nothing_when_one_of_the_separate_files_is_tampered() {
        let dir = temp_dir("install-separate-mismatch");
        let assets = serve_macos_ffmpeg(Some("ffprobe"));

        let err = install(&fetcher(), &dir, Tool::Ffmpeg, &assets, &|| false, &|_| {}).unwrap_err();

        assert!(err.to_string().contains("チェックサムが一致しません"), "{err}");
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0, "片方だけ配置しないこと");
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn assets_for_picks_the_platform_specific_release_file() {
        let linux = only_asset(Tool::YtDlp, "linux", "x86_64");
        assert_eq!(
            linux.url,
            "https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp_linux"
        );
        assert_eq!(
            linux.checksum,
            Checksum::File("https://github.com/yt-dlp/yt-dlp/releases/latest/download/SHA2-256SUMS".into())
        );
        assert_eq!(only_asset(Tool::YtDlp, "windows", "x86_64").file_name, "yt-dlp.exe");
        let ffmpeg = only_asset(Tool::Ffmpeg, "linux", "x86_64");
        assert_eq!(ffmpeg.file_name, "ffmpeg-master-latest-linux64-gpl.tar.xz");
        assert_eq!(ffmpeg.kind, AssetKind::TarXz);
        assert_eq!(only_asset(Tool::Ffmpeg, "windows", "x86_64").kind, AssetKind::Zip);
        assert!(assets_for(Tool::YtDlp, "freebsd", "x86_64").is_none());
        assert!(assets_for(Tool::Ffmpeg, "freebsd", "x86_64").is_none());
    }

    #[test]
    fn looks_like_cookies_txt_accepts_only_the_netscape_format() {
        let valid = "# Netscape HTTP Cookie File\n.video.example\tTRUE\t/\tTRUE\t1893456000\ttoken\tabc\n";
        assert!(looks_like_cookies_txt(valid));
        assert!(looks_like_cookies_txt(
            "#HttpOnly_.video.example\tTRUE\t/\tTRUE\t0\tsession\txyz\n"
        ));
        assert!(
            !looks_like_cookies_txt("# Netscape HTTP Cookie File\n"),
            "cookieが1つも無い"
        );
        assert!(
            !looks_like_cookies_txt(r#"[{"name":"token","value":"abc"}]"#),
            "JSONは受け付けない"
        );
        assert!(
            !looks_like_cookies_txt(".video.example TRUE / TRUE 0 token abc"),
            "タブ区切りでない"
        );
    }

    #[test]
    fn parse_checksums_finds_the_line_for_the_file() {
        let hash = "a".repeat(64);
        let other = "b".repeat(64);
        let content = format!("{other}  yt-dlp\n{hash}  yt-dlp_linux\n{other} *yt-dlp.exe\n");
        assert_eq!(parse_checksums(&content, "yt-dlp_linux"), Some(hash));
        assert_eq!(parse_checksums(&content, "yt-dlp.exe"), Some(other));
        assert_eq!(parse_checksums(&content, "yt-dlp_macos"), None);
        assert_eq!(
            parse_checksums("xyz  yt-dlp_linux", "yt-dlp_linux"),
            None,
            "不正なハッシュは無視"
        );
    }

    #[test]
    fn parse_version_reads_each_tool_format() {
        assert_eq!(
            parse_version(Tool::YtDlp, "2026.08.19\n").as_deref(),
            Some("2026.08.19")
        );
        assert_eq!(
            parse_version(
                Tool::Ffmpeg,
                "ffmpeg version N-120000-gabc Copyright (c) 2000-2026\nbuilt with gcc"
            )
            .as_deref(),
            Some("N-120000-gabc")
        );
        assert_eq!(parse_version(Tool::Ffmpeg, "something else"), None);
    }

    #[test]
    fn binary_name_in_archive_only_accepts_files_under_bin() {
        assert_eq!(
            binary_name_in_archive(Tool::Ffmpeg, "ffmpeg-master-latest-linux64-gpl/bin/ffmpeg"),
            Some("ffmpeg")
        );
        assert_eq!(
            binary_name_in_archive(Tool::Ffmpeg, "ffmpeg-master-latest-win64-gpl/bin/ffprobe.exe"),
            Some("ffprobe")
        );
        assert_eq!(binary_name_in_archive(Tool::Ffmpeg, "ffmpeg-master/bin/ffplay"), None);
        assert_eq!(binary_name_in_archive(Tool::Ffmpeg, "ffmpeg-master/doc/ffmpeg"), None);
        assert_eq!(binary_name_in_archive(Tool::Ffmpeg, "ffmpeg"), None);
    }

    #[test]
    fn locate_prefers_the_managed_file_only_when_it_exists() {
        let dir = temp_dir("locate");
        // 環境変数が設定されているテスト環境では判定が変わるため、未設定の場合のみ確認する。
        if std::env::var_os(Tool::YtDlp.env_var()).is_none() {
            assert_eq!(locate(&dir, Tool::YtDlp), None);
            std::fs::write(managed_path(&dir, Tool::YtDlp), b"").unwrap();
            assert_eq!(
                locate(&dir, Tool::YtDlp),
                Some(ToolLocation {
                    path: managed_path(&dir, Tool::YtDlp),
                    source: ToolSource::Managed
                })
            );
        }
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn install_verifies_the_checksum_and_places_a_runnable_binary() {
        let dir = temp_dir("install-binary");
        let binary = fake_binary("2099.01.01");
        let sums = format!("{}  yt-dlp_linux\n", sha256_hex(&binary));
        let port = serve(HashMap::from([
            ("/yt-dlp_linux".to_string(), binary.clone()),
            ("/SHA2-256SUMS".to_string(), sums.into_bytes()),
        ]));
        let asset = Asset {
            url: format!("http://127.0.0.1:{port}/yt-dlp_linux"),
            checksum: Checksum::File(format!("http://127.0.0.1:{port}/SHA2-256SUMS")),
            file_name: "yt-dlp_linux".into(),
            kind: AssetKind::Binary("yt-dlp"),
        };
        let steps = std::sync::Mutex::new(Vec::new());

        let version = install(
            &fetcher(),
            &dir,
            Tool::YtDlp,
            std::slice::from_ref(&asset),
            &|| false,
            &|p| steps.lock().unwrap().push(p),
        )
        .unwrap();

        assert_eq!(version, "2099.01.01");
        assert_eq!(std::fs::read(dir.join("yt-dlp")).unwrap(), binary);
        assert_eq!(super::version(&dir.join("yt-dlp"), Tool::YtDlp).unwrap(), "2099.01.01");
        let steps = steps.into_inner().unwrap();
        assert!(steps.iter().any(|s| matches!(
            s,
            InstallProgress::Downloading { total: Some(t), .. } if *t == binary.len() as u64
        )));
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(
            names,
            vec![std::ffi::OsString::from("yt-dlp")],
            "一時ファイルが残らないこと"
        );

        uninstall(&dir, Tool::YtDlp).unwrap();
        assert!(!dir.join("yt-dlp").exists());
        uninstall(&dir, Tool::YtDlp).unwrap();
        std::fs::remove_dir_all(&dir).ok();
    }

    #[cfg(unix)]
    #[test]
    fn install_rejects_a_checksum_mismatch_and_keeps_the_existing_binary() {
        let dir = temp_dir("install-mismatch");
        std::fs::write(dir.join("yt-dlp"), b"existing").unwrap();
        let port = serve(HashMap::from([
            ("/yt-dlp_linux".to_string(), fake_binary("tampered")),
            (
                "/SHA2-256SUMS".to_string(),
                format!("{}  yt-dlp_linux\n", "0".repeat(64)).into_bytes(),
            ),
        ]));
        let asset = Asset {
            url: format!("http://127.0.0.1:{port}/yt-dlp_linux"),
            checksum: Checksum::File(format!("http://127.0.0.1:{port}/SHA2-256SUMS")),
            file_name: "yt-dlp_linux".into(),
            kind: AssetKind::Binary("yt-dlp"),
        };

        let err = install(
            &fetcher(),
            &dir,
            Tool::YtDlp,
            std::slice::from_ref(&asset),
            &|| false,
            &|_| {},
        )
        .unwrap_err();
        assert!(err.to_string().contains("チェックサムが一致しません"), "{err}");
        assert_eq!(
            std::fs::read(dir.join("yt-dlp")).unwrap(),
            b"existing",
            "既存の導入物は残ること"
        );
        assert_eq!(
            std::fs::read_dir(&dir).unwrap().count(),
            1,
            "一時ファイルが残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    /// ffmpegのLinux向け配布物と同じ構成の`.tar.xz`を作る。
    #[cfg(unix)]
    fn ffmpeg_tar_xz() -> Vec<u8> {
        let mut tar = tar::Builder::new(Vec::new());
        for (path, body) in [
            (
                "ffmpeg-master-latest-linux64-gpl/bin/ffmpeg",
                fake_binary("ffmpeg version N-1-gtest Copyright"),
            ),
            (
                "ffmpeg-master-latest-linux64-gpl/bin/ffprobe",
                fake_binary("ffprobe version N-1-gtest"),
            ),
            ("ffmpeg-master-latest-linux64-gpl/bin/ffplay", fake_binary("ffplay")),
            ("ffmpeg-master-latest-linux64-gpl/LICENSE.txt", b"license".to_vec()),
        ] {
            let mut header = tar::Header::new_gnu();
            header.set_size(body.len() as u64);
            header.set_mode(0o644);
            header.set_cksum();
            tar.append_data(&mut header, path, body.as_slice()).unwrap();
        }
        let tar = tar.into_inner().unwrap();
        let mut xz = Vec::new();
        lzma_rs::xz_compress(&mut tar.as_slice(), &mut xz).unwrap();
        xz
    }

    #[cfg(unix)]
    #[test]
    fn install_extracts_ffmpeg_and_ffprobe_from_the_tar_xz() {
        let dir = temp_dir("install-ffmpeg");
        let archive = ffmpeg_tar_xz();
        let name = "ffmpeg-master-latest-linux64-gpl.tar.xz";
        let port = serve(HashMap::from([
            (format!("/{name}"), archive.clone()),
            (
                "/checksums.sha256".to_string(),
                format!("{}  {name}\n", sha256_hex(&archive)).into_bytes(),
            ),
        ]));
        let asset = Asset {
            url: format!("http://127.0.0.1:{port}/{name}"),
            checksum: Checksum::File(format!("http://127.0.0.1:{port}/checksums.sha256")),
            file_name: name.into(),
            kind: AssetKind::TarXz,
        };

        let version = install(
            &fetcher(),
            &dir,
            Tool::Ffmpeg,
            std::slice::from_ref(&asset),
            &|| false,
            &|_| {},
        )
        .unwrap();
        assert_eq!(version, "N-1-gtest");
        let mut names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().into_string().unwrap())
            .collect();
        names.sort();
        assert_eq!(
            names,
            vec!["ffmpeg", "ffprobe"],
            "ffplay等は置かず、一時ファイルも残らないこと"
        );
        std::fs::remove_dir_all(&dir).ok();
    }

    #[test]
    fn extract_binaries_from_zip_finds_the_windows_executables() {
        let dir = temp_dir("extract-zip");
        let mut zip = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        let options = zip::write::SimpleFileOptions::default();
        for path in [
            "ffmpeg-master-latest-win64-gpl/bin/ffmpeg.exe",
            "ffmpeg-master-latest-win64-gpl/bin/ffprobe.exe",
            "ffmpeg-master-latest-win64-gpl/bin/ffplay.exe",
        ] {
            zip.start_file(path, options).unwrap();
            zip.write_all(path.as_bytes()).unwrap();
        }
        let cursor = zip.finish().unwrap();

        let staged = extract_binaries_from_zip(std::io::Cursor::new(cursor.into_inner()), &dir, |path| {
            binary_name_in_archive(Tool::Ffmpeg, path)
        })
        .unwrap();
        let names: Vec<_> = staged.iter().map(|(n, _)| *n).collect();
        assert_eq!(names, vec!["ffmpeg", "ffprobe"]);
        assert_eq!(
            std::fs::read(&staged[0].1).unwrap(),
            b"ffmpeg-master-latest-win64-gpl/bin/ffmpeg.exe"
        );
        drop(staged);
        std::fs::remove_dir_all(&dir).ok();
    }
}
