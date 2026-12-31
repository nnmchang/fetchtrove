//! 作品一覧画面向けAPI: フォルダ走査・サムネイル画像配信・検索条件の
//! お気に入り登録。

use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::{IntoParams, ToSchema};

use fetchtrove::library::{self, GroupFilter, Grouping, IndexQuery, IndexSortKey, SortOrder as IndexSortOrder};
use fetchtrove::model::WorkKind;
use fetchtrove::tools::{self, Tool};

use crate::auth::{AuthUser, PersonalLibraryAccess};
use crate::favorites::{self, SearchFavorite};
use crate::handlers::folders::ensure_folder;
use crate::mime::{etag_for, etag_for_file, guess_media_mime, if_none_match_matches, not_modified};
use crate::plugin_settings::{self, LibraryGroupingSetting};
use crate::ratings;
use crate::settings::{self, ReadProgress};
use crate::state::AppState;

/// 1回のフェッチ件数の既定値。画面に何件表示されるか(画面幅・カード
/// サイズ)とは独立した、通信のチャンクサイズ(`VirtualizedGrid`の
/// 無限スクロールが取得済み範囲の終端に近づくたびにこの件数ずつ追記する)。
const LIBRARY_DEFAULT_PAGE_SIZE: usize = 150;
/// クライアント指定の`limit`をこの値でクランプする(他プラグインの
/// `MAX_SEARCH_PAGES`等と同じ、クライアント値を信用しない方針)。
const LIBRARY_MAX_PAGE_SIZE: usize = 500;
/// 一覧カードに載せる概要文の最大文字数。全文はビューア詳細
/// (`GET /api/work`の`WorkDto::description`)で見られるため、一覧では
/// カードの高さが揃うようここで切り詰める。
const DESCRIPTION_SUMMARY_MAX_CHARS: usize = 200;

/// 概要文を一覧カード表示用に切り詰める。マルチバイト文字境界で
/// 壊さないよう`chars()`単位で数える。
fn truncate_description(description: &str) -> String {
    let mut chars = description.chars();
    let head: String = chars.by_ref().take(DESCRIPTION_SUMMARY_MAX_CHARS).collect();
    if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum LibrarySortKey {
    Title,
    Author,
    PageCount,
    Path,
    /// 取得元での掲載日時。日付の無い作品は並び順に関わらず末尾。
    PublishedAt,
    /// ★評価。`ratings`テーブル(ユーザーごと、索引DBとは別)に依存するため、
    /// SQLへpushdownできずアプリ層で並び替える。
    Rating,
    /// 検索語との関連度(高い順。`order`は使わない)。検索語が無ければタイトル順。
    Relevance,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LibrarySortOrder {
    Asc,
    Desc,
}

#[derive(Debug, Clone, Copy, Deserialize, ToSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum LibraryProgressFilter {
    Unread,
    Reading,
    Done,
}

/// APIで受け渡す作品種別(`fetchtrove::model::WorkKind`のワイヤ表現)。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum WorkKindDto {
    Manga,
    Illustration,
    Video,
}

impl From<WorkKindDto> for WorkKind {
    fn from(kind: WorkKindDto) -> Self {
        match kind {
            WorkKindDto::Manga => WorkKind::Manga,
            WorkKindDto::Illustration => WorkKind::Illustration,
            WorkKindDto::Video => WorkKind::Video,
        }
    }
}

impl From<WorkKind> for WorkKindDto {
    fn from(kind: WorkKind) -> Self {
        match kind {
            WorkKind::Manga => WorkKindDto::Manga,
            WorkKind::Illustration => WorkKindDto::Illustration,
            WorkKind::Video => WorkKindDto::Video,
        }
    }
}

#[derive(Deserialize, IntoParams)]
pub struct LibraryQuery {
    pub dir: String,
    /// 検索語。空白区切りの各語をすべて満たす作品を部分一致で探す(全角・半角、
    /// 大文字・小文字は区別しない)。何も付けない語はタイトル・タグ・作者名のどれか、
    /// `title:`・`tag:`・`author:`を付けた語はその項目から探す。`-`を前に付けると
    /// 除き、`tag:=x`のように`=`を付けると値全体と一致するものだけになる。空白を
    /// 含む語は`"`で囲む。`source:`は取得元URLの部分一致(`source:=example.com`ならホスト名との
    /// 一致)。`has:video`(動画を含む)・`has:description`(概要文がある)・
    /// `has:link`(外部リンクがある)・`is:manga`/`is:illustration`/`is:video`(種別)で
    /// 作品の状態でも絞れる。全文検索の索引を用意している間はSQLの部分一致で探す。
    #[serde(default)]
    pub q: Option<String>,
    /// タグの部分一致検索(カンマ区切り、複数指定時はAND条件)。`q`の`tag:`と同じ
    /// (以前のタグ検索欄との互換のため残している)。
    #[serde(default)]
    pub tags: Option<String>,
    /// 取得元グループのホスト名(`GET /api/sites`が返す`host`)。
    #[serde(default)]
    pub source_host: Option<String>,
    /// 作品種別での絞り込み(`manga` / `illustration`)。省略時は全種別。
    #[serde(default)]
    pub kind: Option<WorkKindDto>,
    /// 未読/読書中/読了での絞り込み。
    #[serde(default)]
    pub progress: Option<LibraryProgressFilter>,
    /// 取得元(`source_host`)の作品をまとめたフォルダの1つに絞る(`GET /api/library/groups`が
    /// 返す`key`)。取得元をフォルダにまとめていない(設定で外した等)場合は無視する。
    #[serde(default)]
    pub group: Option<String>,
    /// ライブラリ直下のフォルダ(`GET /api/library/folders`)に絞る。`source_host`と同時には
    /// 使えない。`group`は、このフォルダの中の作者のキーになる。
    #[serde(default)]
    pub folder: Option<String>,
    #[serde(default)]
    pub sort: Option<LibrarySortKey>,
    #[serde(default)]
    pub order: Option<LibrarySortOrder>,
    #[serde(default)]
    pub offset: Option<usize>,
    #[serde(default)]
    pub limit: Option<usize>,
}

#[utoipa::path(
    get,
    path = "/api/library/roots",
    tag = "library",
    responses((status = 200, description = "サーバーが許可しているライブラリルート一覧", body = [String])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list_roots(_user: AuthUser, State(state): State<AppState>) -> Json<Vec<String>> {
    Json(
        state
            .library_roots
            .roots()
            .iter()
            .map(|p| p.to_string_lossy().into_owned())
            .collect(),
    )
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct WorkEntryDto {
    pub path: String,
    pub title: String,
    pub author: Option<String>,
    pub tags: Vec<String>,
    pub page_count: usize,
    pub thumbnail_url: Option<String>,
    /// 0は未評価、1〜5がユーザーの付けた評価。
    pub rating: u8,
    /// cbzファイルのmtime(unix秒)。「最近追加」の判定に使う近似値
    /// (fetchtrove::library::WorkEntry::added_at参照)。
    pub added_at: i64,
    /// 取得元グループ名(取得元ドメインの表示名)。`ComicInfo.xml`に
    /// `<Web>`(取得元URL)が無いcbzでは`None`。
    pub source_group: Option<String>,
    /// 作品種別(`ComicInfo.xml`の`<Format>`)。
    pub kind: WorkKindDto,
    /// 概要文(`ComicInfo.xml`の`<Summary>`)。[`DESCRIPTION_SUMMARY_MAX_CHARS`]を
    /// 超える分は切り詰めてある(全文はビューア詳細`GET /api/work`で取得する)。
    pub description: Option<String>,
    /// 取得元での掲載日時(`2024-01-31T12:34:56+09:00`のようなタイムゾーン付きの
    /// 日時、または`2024-01-31`のような日付だけ)。分からない作品は`None`。
    pub published_at: Option<String>,
    /// 最後に開いていたページ(1始まり)。一度も開いていなければ`None`。
    pub last_read_page: Option<i64>,
    /// 最終ページまで読み終えた日時(unix秒)。`None`なら未読了。
    pub completed_at: Option<i64>,
    /// 取得元でのクリエイターのページ(`https://creators.example/alpha/user/123`)。取得元の
    /// プラグインがクリエイターのページを宣言していない・取得元URLが無ければ`None`。
    pub creator_url: Option<String>,
    /// シリーズ名。シリーズに属さないか、索引がまだ読み取っていなければ`None`。
    pub series: Option<String>,
    /// シリーズの中での巻。
    pub series_number: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryListResponse {
    /// `offset`/`limit`適用前の、絞り込み後の総件数。
    pub total: usize,
    pub items: Vec<WorkEntryDto>,
}

fn classify_progress(progress: Option<&ReadProgress>) -> LibraryProgressFilter {
    match progress {
        Some(p) if p.completed_at.is_some() => LibraryProgressFilter::Done,
        Some(p) if p.last_read_page > 0 => LibraryProgressFilter::Reading,
        _ => LibraryProgressFilter::Unread,
    }
}

/// ★評価並び替え・進捗絞り込みが絡む場合の、候補集合に対するアプリ層
/// (Rust)側の絞り込み・並び替え・ページング処理。`candidates`(作品のパス)は既に
/// タイトル/タグ/取得元での絞り込みがSQL側で済んだ状態を想定する
/// (`list`から呼ばれる想定だが、DB/ファイルI/Oを含まない純粋関数として
/// 切り出すことでユニットテストできるようにしている)。
///
/// 返り値の`usize`は`offset`/`limit`適用前の総件数。
fn apply_hybrid_ordering<'a>(
    mut candidates: Vec<std::path::PathBuf>,
    progress_filter: Option<LibraryProgressFilter>,
    sort_by_rating: bool,
    order: LibrarySortOrder,
    ratings: &std::collections::HashMap<String, u8>,
    progress_for: impl Fn(&std::path::Path) -> Option<&'a ReadProgress>,
    // (offset, limit)。引数を7個までに抑えるため1つにまとめている。
    page: (usize, usize),
) -> (usize, Vec<std::path::PathBuf>) {
    if let Some(filter) = progress_filter {
        candidates.retain(|path| classify_progress(progress_for(path)) == filter);
    }
    if sort_by_rating {
        let rating_of = |path: &std::path::PathBuf| ratings.get(&path.display().to_string()).copied().unwrap_or(0);
        candidates.sort_by(|a, b| {
            let cmp = rating_of(a).cmp(&rating_of(b));
            if order == LibrarySortOrder::Desc {
                cmp.reverse()
            } else {
                cmp
            }
        });
    }
    let total = candidates.len();
    let (offset, limit) = page;
    let page_entries = candidates.into_iter().skip(offset).take(limit).collect();
    (total, page_entries)
}

#[utoipa::path(
    get,
    path = "/api/library",
    tag = "library",
    params(LibraryQuery),
    responses(
        (status = 200, description = "指定フォルダ配下の作品一覧(ページング済み)", body = LibraryListResponse),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
        (status = 404, description = "フォルダ(`folder`)が見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list(
    user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<LibraryQuery>,
) -> Result<Json<LibraryListResponse>, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&q.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;

    let tags = parse_tags(q.tags.as_deref());
    check_folder(&dir, q.folder.as_deref(), q.source_host.as_deref()).await?;
    let group = match (q.source_host.as_deref(), q.group.clone()) {
        (_, Some(key)) if q.folder.is_some() => Some(GroupFilter {
            grouping: Grouping::Author,
            key,
        }),
        (Some(host), Some(key)) => grouping_for_host(&state, host)
            .await?
            .map(|grouping| GroupFilter { grouping, key }),
        _ => None,
    };
    let sort = q.sort.unwrap_or(LibrarySortKey::Title);
    let order = q.order.unwrap_or(LibrarySortOrder::Asc);
    let offset = q.offset.unwrap_or(0);
    let limit = q.limit.unwrap_or(LIBRARY_DEFAULT_PAGE_SIZE).min(LIBRARY_MAX_PAGE_SIZE);
    // ★評価・進捗はユーザーごとの別DBにあり索引DBへpushdownできないため、
    // これらが絡む場合だけアプリ層(Rust)で並び替え/絞り込みを行う。
    let is_hybrid = sort == LibrarySortKey::Rating || q.progress.is_some();

    let base_index_sort = match sort {
        LibrarySortKey::Title | LibrarySortKey::Rating => IndexSortKey::Title,
        LibrarySortKey::Author => IndexSortKey::Author,
        LibrarySortKey::PageCount => IndexSortKey::PageCount,
        LibrarySortKey::Path => IndexSortKey::FileName,
        LibrarySortKey::PublishedAt => IndexSortKey::PublishedAt,
        LibrarySortKey::Relevance => IndexSortKey::Relevance,
    };
    let index_order = match order {
        LibrarySortOrder::Asc => IndexSortOrder::Asc,
        LibrarySortOrder::Desc => IndexSortOrder::Desc,
    };

    let index_query = IndexQuery {
        title: q.q.clone(),
        tags,
        source_host: q.source_host.clone(),
        kind: q.kind.map(Into::into),
        exclude_video_folders: false,
        folder: q.folder.clone(),
        group,
        sort: base_index_sort,
        order: index_order,
        offset,
        limit: Some(limit),
    };

    let marks = UserMarks::load(&state, &user.id, &dir).await?;

    let (total, page_entries): (usize, Vec<library::WorkEntry>) = if is_hybrid {
        // ★評価並び替え・進捗絞り込みは、SQLでは絞り込めないユーザーごとの
        // データに依存するため、ここ(アプリ層)で候補集合に対して行う。
        // 候補集合はタイトル/タグ/取得元での絞り込みだけ済ませたパスの一覧で、
        // 全列(概要文など)は並び替え・ページングの後に表示する分だけ読む。
        let dir_for_query = dir.clone();
        let candidates =
            tokio::task::spawn_blocking(move || library::query_paths_indexed(&dir_for_query, &index_query))
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
                .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        let (total, page_paths) = apply_hybrid_ordering(
            candidates,
            q.progress,
            sort == LibrarySortKey::Rating,
            order,
            &marks.ratings,
            |path| marks.progress_for(path),
            (offset, limit),
        );
        let dir_for_query = dir.clone();
        let entries = tokio::task::spawn_blocking(move || library::entries_indexed(&dir_for_query, &page_paths))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
        (total, entries)
    } else {
        let dir_for_query = dir.clone();
        tokio::task::spawn_blocking(move || library::query_dir_indexed(&dir_for_query, &index_query))
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
            .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?
    };

    let items = page_entries
        .into_iter()
        .map(|entry| marks.entry_dto(&state, entry))
        .collect();

    Ok(Json(LibraryListResponse { total, items }))
}

/// 絞り込みの`folder`があり、`source_host`と同時に指定されていないことを確かめる。
async fn check_folder(
    dir: &std::path::Path,
    folder: Option<&str>,
    source_host: Option<&str>,
) -> Result<(), (StatusCode, String)> {
    let Some(folder) = folder else { return Ok(()) };
    if source_host.is_some() {
        let message = "フォルダと取得元は同時に指定できません";
        return Err((StatusCode::BAD_REQUEST, message.to_string()));
    }
    ensure_folder(dir.to_path_buf(), folder.to_string()).await
}

/// ユーザーごとの、作品の★評価と読書進捗。
pub(crate) struct UserMarks {
    ratings: std::collections::HashMap<String, u8>,
    progress: std::collections::HashMap<String, ReadProgress>,
    dir: std::path::PathBuf,
    canonical_dir: std::path::PathBuf,
}

impl UserMarks {
    /// `dir`は、作品を読む索引のフォルダ。
    pub(crate) async fn load(
        state: &AppState,
        user_id: &str,
        dir: &std::path::Path,
    ) -> Result<Self, (StatusCode, String)> {
        // 読書進捗(`viewer_settings`)のキーは保存時に`fs::canonicalize`済みの
        // パスなので、索引側の(canonicalize前の)パスと直接は突き合わせられ
        // ない。ディレクトリ自体のcanonicalize化はここで1回だけ行い、各エントリ
        // は`dir`からの相対パス(ドメインサブフォルダを含みうる)を付け替える
        // だけにする(ファイル1件ごとにcanonicalizeのsyscallを出すと数千件規模で
        // 無視できない負荷になる)。
        let dir = dir.to_path_buf();
        let dir_for_canon = dir.clone();
        let canonical_dir =
            tokio::task::spawn_blocking(move || std::fs::canonicalize(&dir_for_canon).unwrap_or(dir_for_canon))
                .await
                .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let ratings = ratings::all(&state.db, user_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        let progress = settings::progress_all(&state.db, user_id)
            .await
            .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
        Ok(Self {
            ratings,
            progress,
            dir,
            canonical_dir,
        })
    }

    fn progress_for(&self, path: &std::path::Path) -> Option<&ReadProgress> {
        let relative = path.strip_prefix(&self.dir).ok()?;
        self.progress
            .get(&self.canonical_dir.join(relative).display().to_string())
    }

    pub(crate) fn entry_dto(&self, state: &AppState, entry: library::WorkEntry) -> WorkEntryDto {
        let path = entry.path.display().to_string();
        // サムネイルは一覧走査では読まないので、ページが1枚以上あれば
        // (=ページ0が存在するはずなので) URLだけ発行し、実際の画像は
        // /api/library/thumbnail への個別リクエストで遅延取得させる。
        let thumbnail_url = (entry.page_count > 0).then(|| thumbnail_url_for(&path, entry.added_at, entry.page_count));
        let source_group = entry
            .source_url
            .as_deref()
            .and_then(library::extract_host)
            .map(|host| state.plugin_manager.site_label(host));
        let creator_url = entry.source_url.as_deref().and_then(|url| creator_url_for(state, url));
        let progress = self.progress_for(&entry.path);
        WorkEntryDto {
            rating: self.ratings.get(&path).copied().unwrap_or(0),
            path,
            title: entry.title,
            author: entry.author,
            tags: entry.tags,
            page_count: entry.page_count,
            thumbnail_url,
            added_at: entry.added_at,
            source_group,
            kind: entry.kind.into(),
            description: entry.description.as_deref().map(truncate_description),
            published_at: entry.published_at,
            last_read_page: progress.map(|p| p.last_read_page),
            completed_at: progress.and_then(|p| p.completed_at),
            creator_url,
            series: entry.series.filter(|name| !name.is_empty()),
            series_number: entry.series_number,
        }
    }
}

/// カンマ区切りのタグ(`LibraryQuery::tags`)。
fn parse_tags(tags: Option<&str>) -> Vec<String> {
    tags.map(|s| {
        s.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// 作品のサムネイルのURL。ブラウザが前のサムネイルをキャッシュから出さないよう、作品が
/// 変わると変わる版(`v`)を付ける。一覧でファイルを見に行かないよう、索引の値から作る。
pub(crate) fn thumbnail_url_for(path: &str, added_at: i64, page_count: usize) -> String {
    format!(
        "/api/library/thumbnail?path={}&v={added_at:x}-{page_count:x}",
        urlencoding::encode(path)
    )
}

/// 取得元`host`を担当するプラグインの、クリエイターのページのパターンとアイコンの
/// URLのテンプレート。
struct CreatorDecl {
    page: Option<String>,
    icon: Option<String>,
}

impl CreatorDecl {
    fn of(state: &AppState, host: &str) -> Option<(String, Self)> {
        state
            .plugin_manager
            .find_for_url(&format!("https://{host}/"))
            .map(|plugin| {
                let decl = Self {
                    page: plugin.creator_page().map(str::to_string),
                    icon: plugin.creator_icon().map(str::to_string),
                };
                (plugin.name().to_string(), decl)
            })
    }

    /// クリエイター`key`のアイコンの取得元のURL(宣言が無い・キーが合わなければ`None`)。
    fn icon_url(&self, host: &str, key: &str) -> Option<String> {
        library::creator_icon_url(self.page.as_deref()?, self.icon.as_deref()?, host, key)
    }
}

/// 取得元URL`source_url`の作品を投稿したクリエイターのページのURL。担当プラグインが
/// クリエイターのページを宣言していなければ`None`。
fn creator_url_for(state: &AppState, source_url: &str) -> Option<String> {
    let plugin = state.plugin_manager.find_for_url(source_url)?;
    library::creator_page_url(plugin.creator_page()?, source_url)
}

/// 取得元`host`の作品を一覧でまとめる方法。担当プラグインの設定(無ければ
/// プラグインの宣言)から決める。まとめないなら`None`。
async fn grouping_for_host(state: &AppState, host: &str) -> Result<Option<Grouping>, (StatusCode, String)> {
    let Some((name, decl)) = CreatorDecl::of(state, host) else {
        return Ok(None);
    };
    let setting = plugin_settings::library_grouping(&state.db, &name)
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?;
    Ok(LibraryGroupingSetting::resolve(setting, decl.page.as_deref()))
}

/// 作品が一覧で属するフォルダ(サイドバーの取得元と、その中の作者・クリエイターの
/// フォルダ)。ビューアから同じ作者・クリエイターの作品一覧へ移るのに使う。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFolderDto {
    /// 取得元(`GET /api/sites`の1件。`GET /api/library`の`source_host`に渡す)。
    pub source: SourceGroupDto,
    /// `GET /api/library`の`group`に渡す値(`GET /api/library/groups`の`key`)。
    pub key: String,
}

/// 取得元URL`source_url`・作者名`author`の作品が一覧で属するフォルダ。取得元が
/// サイドバーに無い・フォルダにまとめない・作者やクリエイターが分からなければ`None`。
pub async fn library_folder_of(
    state: &AppState,
    source_url: &str,
    author: Option<&str>,
) -> Result<Option<LibraryFolderDto>, (StatusCode, String)> {
    let Some(host) = url::Url::parse(source_url)
        .ok()
        .and_then(|u| u.host_str().map(str::to_string))
    else {
        return Ok(None);
    };
    // サイドバーの取得元(プラグインの対応ドメイン)のうち、この作品のホストを指すもの。
    let site = state
        .plugin_manager
        .loaded()
        .iter()
        .flat_map(|plugin| plugin.domains())
        .filter(|domain| !domain.contains('*'))
        .find(|domain| host == **domain || host.ends_with(&format!(".{domain}")))
        .cloned();
    let Some(site) = site else {
        return Ok(None);
    };
    let Some(grouping) = grouping_for_host(state, &site).await? else {
        return Ok(None);
    };
    let key = grouping.key(Some(source_url), author);
    Ok((!key.is_empty()).then(|| LibraryFolderDto {
        source: SourceGroupDto {
            label: state.plugin_manager.site_label(&site),
            host: site,
        },
        key,
    }))
}

#[derive(Deserialize, IntoParams)]
pub struct LibraryGroupsQuery {
    pub dir: String,
    /// 取得元グループのホスト名(`GET /api/library/facets`が返す`host`)。`folder`と、
    /// どちらか一方だけを指定する。
    #[serde(default)]
    pub source_host: Option<String>,
    /// ライブラリ直下のフォルダ(`GET /api/library/folders`)。作者ごとにまとめる。
    #[serde(default)]
    pub folder: Option<String>,
    /// 検索語(`GET /api/library`と同じ)。
    #[serde(default)]
    pub q: Option<String>,
    /// タグの部分一致検索(`GET /api/library`と同じ)。
    #[serde(default)]
    pub tags: Option<String>,
    /// 作品種別での絞り込み(`GET /api/library`と同じ)。
    #[serde(default)]
    pub kind: Option<WorkKindDto>,
}

/// 作品をまとめた単位。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum LibraryGroupingDto {
    /// クリエイターのページごと(配信元のサービスが違えば別のフォルダ)。
    Creator,
    /// 作者名ごと。
    Author,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryGroupDto {
    /// `GET /api/library`の`group`に渡す値。空文字は、作者名が無い・クリエイターが
    /// 分からない作品をまとめた「その他」のフォルダ。
    pub key: String,
    /// 作者名(クリエイター別なら最も新しい作品の作者名)。分からなければ`null`。
    pub author: Option<String>,
    pub count: usize,
    /// 最も新しい作品のサムネイル。
    pub thumbnail_url: Option<String>,
    /// クリエイターのアイコン(`GET /api/library/creator-icon`)。取得元のプラグインが
    /// アイコンを宣言していなければ`null`。アイコンが無いクリエイターでは404になるので、
    /// その場合は`thumbnailUrl`を使う。
    pub icon_url: Option<String>,
    /// 取得元でのクリエイターのページ(作者名でまとめたフォルダは最も新しい作品の
    /// クリエイター)。分からなければ`null`。
    pub creator_url: Option<String>,
    /// 最も新しい作品の掲載日時(無ければ追加日時)のUNIX時刻(秒)。
    pub latest_at: i64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryGroupsResponse {
    /// まとめ方。この取得元をフォルダにまとめないなら`null`(`groups`は空)。
    pub grouping: Option<LibraryGroupingDto>,
    pub groups: Vec<LibraryGroupDto>,
}

/// 取得元を選んだときの一覧の「フォルダ」(クリエイター・作者ごとのまとまり)。
/// まとめ方はその取得元を担当するプラグインの設定(管理画面)か、プラグインの宣言で決まる。
#[utoipa::path(
    get,
    path = "/api/library/groups",
    tag = "library",
    params(LibraryGroupsQuery),
    responses(
        (status = 200, description = "フォルダの一覧(キーの順)", body = LibraryGroupsResponse),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました・取得元とフォルダの指定が正しくありません"),
        (status = 404, description = "フォルダ(`folder`)が見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn groups(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<LibraryGroupsQuery>,
) -> Result<Json<LibraryGroupsResponse>, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&q.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    check_folder(&dir, q.folder.as_deref(), q.source_host.as_deref()).await?;
    let grouping = match &q.source_host {
        _ if q.folder.is_some() => Some(Grouping::Author),
        Some(host) => grouping_for_host(&state, host).await?,
        None => {
            let message = "取得元かフォルダを指定してください";
            return Err((StatusCode::BAD_REQUEST, message.to_string()));
        }
    };
    let Some(grouping) = grouping else {
        return Ok(Json(LibraryGroupsResponse {
            grouping: None,
            groups: Vec::new(),
        }));
    };
    let grouping_dto = match grouping {
        Grouping::Author => LibraryGroupingDto::Author,
        Grouping::CreatorPage(_) => LibraryGroupingDto::Creator,
    };
    let query = IndexQuery {
        title: q.q.clone(),
        tags: parse_tags(q.tags.as_deref()),
        source_host: q.source_host.clone(),
        folder: q.folder.clone(),
        kind: q.kind.map(Into::into),
        ..Default::default()
    };
    let decl = q
        .source_host
        .as_deref()
        .and_then(|host| CreatorDecl::of(&state, host))
        .map(|(_, decl)| decl);
    let groups = tokio::task::spawn_blocking(move || library::list_groups_indexed(&dir, &query, &grouping))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let icon_url_for = |group: &library::WorkGroup| -> Option<String> {
        let (decl, host) = (decl.as_ref()?, q.source_host.as_deref()?);
        // 作者名でまとめたフォルダは、最も新しい作品のクリエイターのアイコンにする。
        let key = match grouping_dto {
            LibraryGroupingDto::Creator => Some(group.key.clone()).filter(|k| !k.is_empty()),
            LibraryGroupingDto::Author => {
                library::creator_key(decl.page.as_deref()?, group.latest_source_url.as_deref()?)
            }
        }?;
        decl.icon_url(host, &key)?;
        Some(format!(
            "/api/library/creator-icon?dir={}&source_host={}&key={}",
            urlencoding::encode(&q.dir),
            urlencoding::encode(host),
            urlencoding::encode(&key)
        ))
    };
    Ok(Json(LibraryGroupsResponse {
        grouping: Some(grouping_dto),
        groups: groups
            .iter()
            .map(|g| LibraryGroupDto {
                thumbnail_url: (g.latest_page_count > 0).then(|| {
                    thumbnail_url_for(&g.latest.display().to_string(), g.latest_added_at, g.latest_page_count)
                }),
                icon_url: icon_url_for(g),
                creator_url: g
                    .latest_source_url
                    .as_deref()
                    .and_then(|url| creator_url_for(&state, url)),
                key: g.key.clone(),
                author: g.author.clone(),
                count: g.count,
                latest_at: g.latest_at,
            })
            .collect(),
    }))
}

#[derive(Deserialize, IntoParams)]
pub struct CreatorIconQuery {
    pub dir: String,
    /// 取得元グループのホスト名。
    pub source_host: String,
    /// クリエイターのキー(`GET /api/library/groups`が返すクリエイター別のフォルダの`key`)。
    pub key: String,
}

/// クリエイターのアイコン画像(縮小したJPEG)。取得元を担当するプラグインの宣言から
/// アイコンのURLを組み立て、初回だけ取得してライブラリのフォルダにキャッシュする。
#[utoipa::path(
    get,
    path = "/api/library/creator-icon",
    tag = "library",
    params(CreatorIconQuery),
    responses(
        (status = 200, description = "アイコン画像(JPEG)", content_type = "image/jpeg"),
        (status = 304, description = "変更なし(`If-None-Match`がETagと一致)"),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 404, description = "アイコンが無い(宣言が無い・キーが合わない・取得元に無い)"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn creator_icon(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<CreatorIconQuery>,
    headers: HeaderMap,
) -> Response {
    let dir = match state.library_roots.resolve(&q.dir) {
        Ok(dir) => dir,
        Err(e) => return (StatusCode::FORBIDDEN, e).into_response(),
    };
    let not_found = || (StatusCode::NOT_FOUND, "アイコンがありません").into_response();
    let Some(icon_url) =
        CreatorDecl::of(&state, &q.source_host).and_then(|(_, decl)| decl.icon_url(&q.source_host, &q.key))
    else {
        return not_found();
    };
    let fetcher = state.plugin_manager.fetcher().clone();
    let loaded =
        tokio::task::spawn_blocking(move || crate::creator_icons::load_or_fetch(&fetcher, &dir, &icon_url)).await;
    let Ok(Some(bytes)) = loaded else {
        return not_found();
    };
    let etag = etag_for(&bytes);
    if if_none_match_matches(&headers, &etag) {
        return (
            StatusCode::NOT_MODIFIED,
            [
                (header::ETAG, etag),
                (header::CACHE_CONTROL, crate::mime::IMAGE_CACHE_CONTROL.to_string()),
            ],
        )
            .into_response();
    }
    (
        [
            (header::CONTENT_TYPE, "image/jpeg".to_string()),
            (header::CACHE_CONTROL, crate::mime::IMAGE_CACHE_CONTROL.to_string()),
            (header::ETAG, etag),
        ],
        bytes,
    )
        .into_response()
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SourceGroupDto {
    pub host: String,
    pub label: String,
}

/// タグ・作者1件分の名前と作品数。
#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct NameCountDto {
    pub name: String,
    /// その名前を持つ作品の数。
    pub count: u64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryFacetsDto {
    /// 全タグ(作品の多い順、同数なら名前順)。
    pub tags: Vec<NameCountDto>,
    /// 全作者(並びは`tags`と同じ)。
    pub authors: Vec<NameCountDto>,
    pub source_groups: Vec<SourceGroupDto>,
}

#[derive(Deserialize, IntoParams)]
pub struct LibraryFacetsQuery {
    pub dir: String,
}

/// タグ・作者・取得元グループの絞り込みUI向けの候補一覧(タグ・作者は作品数付き)。一覧本体
/// (`GET /api/library`)がページングで全件を保持しなくなったため、
/// 別途これで取得する。
#[utoipa::path(
    get,
    path = "/api/library/facets",
    tag = "library",
    params(LibraryFacetsQuery),
    responses(
        (status = 200, description = "指定フォルダのタグ・作者・取得元グループ候補一覧", body = LibraryFacetsDto),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn facets(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<LibraryFacetsQuery>,
) -> Result<Json<LibraryFacetsDto>, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&q.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let facets = tokio::task::spawn_blocking(move || library::list_facets(&dir))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;
    let name_counts = |list: Vec<library::NameCount>| {
        list.into_iter()
            .map(|n| NameCountDto {
                name: n.name,
                count: n.count,
            })
            .collect()
    };
    let mut source_groups: Vec<SourceGroupDto> = facets
        .source_hosts
        .into_iter()
        .map(|host| SourceGroupDto {
            label: state.plugin_manager.site_label(&host),
            host,
        })
        .collect();
    source_groups.sort_by(|a, b| a.label.cmp(&b.label));
    Ok(Json(LibraryFacetsDto {
        tags: name_counts(facets.tags),
        authors: name_counts(facets.authors),
        source_groups,
    }))
}

#[derive(Deserialize, IntoParams)]
pub struct ThumbnailQuery {
    pub path: String,
}

#[utoipa::path(
    get,
    path = "/api/library/thumbnail",
    tag = "library",
    params(ThumbnailQuery),
    responses(
        (status = 200, description = "サムネイル画像バイナリ(image/*)"),
        (status = 403, description = "許可されていないパスです"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn thumbnail(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<ThumbnailQuery>,
    headers: HeaderMap,
) -> Response {
    let path = match state.library_roots.resolve(&q.path) {
        Ok(path) => path,
        Err(e) => return (StatusCode::FORBIDDEN, e).into_response(),
    };
    // ライブラリの索引作成(scan_dir_indexed)で縮小済みサムネイルが既に
    // キャッシュされていればそれを読むだけで済む(cbzを開かない)。無ければ
    // フォールバックでcbzから直接取り出す。
    //
    // 同じパスのサムネイルは(ファイルを上書きしない限り)常に同じ
    // 内容なのでブラウザキャッシュを許可する。仮想スクロールで
    // <img> が何度も再マウントされるため、ここをキャッシュ不可に
    // すると毎回フルで再取得/再デコードすることになり重くなる。
    // `Cache-Control`のmax-age内ならブラウザはそもそもリクエストを
    // 出さないが、強制リロード等で再検証が来た場合はETagで304に
    // 落とし、フルボディの再転送を避ける。キャッシュ済みならETagは
    // キャッシュファイルの更新時刻・サイズから作り、再検証では読まずに済ませる。
    let request_headers = headers.clone();
    let tools = state.tools.clone();
    let result = tokio::task::spawn_blocking(move || {
        let cache_etag = library::thumbnail_cache_path(&path).and_then(|cache| etag_for_file(&cache, "t"));
        if let Some(etag) = cache_etag.as_deref()
            && if_none_match_matches(&request_headers, etag)
        {
            return Ok(Thumbnail::NotModified(etag.to_string()));
        }
        library::read_thumbnail(&path)
            // 動画だけの作品は、ffmpegがあれば動画から作る。
            .or_else(|e| match tools::locate(tools.dir(), Tool::Ffmpeg) {
                Some(ffmpeg) => library::create_video_thumbnail(&path, &ffmpeg.path),
                None => Err(e),
            })
            .map(|bytes| Thumbnail::Content(cache_etag, bytes))
    })
    .await;

    match result {
        Ok(Ok(Thumbnail::NotModified(etag))) => not_modified(etag),
        Ok(Ok(Thumbnail::Content(cache_etag, bytes))) => {
            let etag = cache_etag.unwrap_or_else(|| etag_for(&bytes));
            if if_none_match_matches(&headers, &etag) {
                return not_modified(etag);
            }
            let mime = guess_media_mime(&bytes);
            (
                [
                    (header::CONTENT_TYPE, mime.to_string()),
                    (header::CACHE_CONTROL, crate::mime::IMAGE_CACHE_CONTROL.to_string()),
                    (header::ETAG, etag),
                ],
                bytes,
            )
                .into_response()
        }
        Ok(Err(e)) => (StatusCode::NOT_FOUND, e.to_string()).into_response(),
        Err(e) => (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response(),
    }
}

/// [`thumbnail`]がブロッキング処理の中で決めた結果。
enum Thumbnail {
    /// 再検証に一致した(中身は読んでいない)。
    NotModified(String),
    /// 読み込んだサムネイルと、キャッシュファイルから作れた場合のETag。
    Content(Option<String>, Vec<u8>),
}

#[utoipa::path(
    get,
    path = "/api/library/favorites",
    tag = "library",
    responses((status = 200, description = "保存済みの検索条件一覧", body = [SearchFavorite])),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn list_favorites(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
) -> Result<Json<Vec<SearchFavorite>>, StatusCode> {
    let rows = favorites::list(&state.db, &user.id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(rows))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct CreateFavoriteRequest {
    pub name: String,
    pub dir: String,
    #[serde(default)]
    pub title_query: String,
    #[serde(default)]
    pub tag_filters: Vec<String>,
    pub sort_key: String,
    pub sort_order: String,
}

#[utoipa::path(
    post,
    path = "/api/library/favorites",
    tag = "library",
    request_body = CreateFavoriteRequest,
    responses((status = 200, description = "保存しました", body = SearchFavorite)),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn create_favorite(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Json(req): Json<CreateFavoriteRequest>,
) -> Result<Json<SearchFavorite>, StatusCode> {
    let fav = favorites::create(
        &state.db,
        &user.id,
        req.name,
        req.dir,
        req.title_query,
        req.tag_filters,
        req.sort_key,
        req.sort_order,
    )
    .await
    .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(Json(fav))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct UpdateFavoriteRequest {
    pub name: String,
}

#[utoipa::path(
    patch,
    path = "/api/library/favorites/{id}",
    tag = "library",
    params(("id" = String, Path, description = "お気に入りID")),
    request_body = UpdateFavoriteRequest,
    responses(
        (status = 200, description = "名前を変更しました", body = SearchFavorite),
        (status = 400, description = "名前が空です"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn update_favorite(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
    Json(req): Json<UpdateFavoriteRequest>,
) -> Result<Json<SearchFavorite>, StatusCode> {
    let name = req.name.trim();
    if name.is_empty() {
        return Err(StatusCode::BAD_REQUEST);
    }
    favorites::rename(&state.db, &user.id, &id, name.to_string())
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?
        .map(Json)
        .ok_or(StatusCode::NOT_FOUND)
}

#[utoipa::path(
    delete,
    path = "/api/library/favorites/{id}",
    tag = "library",
    params(("id" = String, Path, description = "お気に入りID")),
    responses(
        (status = 204, description = "削除しました"),
        (status = 404, description = "見つかりません"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn delete_favorite(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Path(id): Path<String>,
) -> Result<StatusCode, StatusCode> {
    let deleted = favorites::delete(&state.db, &user.id, &id)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(if deleted {
        StatusCode::NO_CONTENT
    } else {
        StatusCode::NOT_FOUND
    })
}

/// タグの一致度が高い作品同士を結ぶ「関連マップ」1件分のエッジ計算で
/// 既定とする値。クエリで上書きできる。
const DEFAULT_MIN_SIMILARITY: f64 = 0.15;
/// 1作品あたり結ぶ相手の上限。無制限にすると密結合フォルダで線が
/// 見づらいほど増えるため、上位N件だけに絞る。
const DEFAULT_MAX_EDGES_PER_NODE: usize = 5;

#[derive(Deserialize, IntoParams)]
pub struct RelatedGraphQuery {
    pub dir: String,
    #[serde(default)]
    pub min_similarity: Option<f64>,
    #[serde(default)]
    pub max_edges_per_node: Option<usize>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelatedGraphNodeDto {
    pub path: String,
    pub title: String,
    pub author: Option<String>,
    pub thumbnail_url: Option<String>,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelatedGraphEdgeDto {
    pub source: String,
    pub target: String,
    pub weight: f64,
}

#[derive(Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct RelatedGraphResponse {
    pub nodes: Vec<RelatedGraphNodeDto>,
    pub edges: Vec<RelatedGraphEdgeDto>,
}

/// タグの一致度(Jaccard係数)が`min_similarity`以上のペアをエッジ候補とし、
/// 各作品ごとに上位`max_edges_per_node`件だけを残す(片方の視点からだけ
/// 上位に入るペアも、その作品にとっては十分似ているとみなして採用する
/// = OR条件でのマージ)。DB/ファイルI/Oを含まない純粋関数として切り出し、
/// ユニットテストできるようにしている。
fn compute_related_edges(
    entries: &[library::WorkEntry],
    min_similarity: f64,
    max_edges_per_node: usize,
) -> Vec<RelatedGraphEdgeDto> {
    let n = entries.len();
    let mut candidates: Vec<Vec<(usize, f64)>> = vec![Vec::new(); n];
    for i in 0..n {
        for j in (i + 1)..n {
            let sim = library::tag_similarity(&entries[i].tags, &entries[j].tags);
            if sim >= min_similarity {
                candidates[i].push((j, sim));
                candidates[j].push((i, sim));
            }
        }
    }

    let mut seen_pairs: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
    let mut edges = Vec::new();
    for (i, list) in candidates.iter_mut().enumerate() {
        list.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap());
        for &(j, weight) in list.iter().take(max_edges_per_node) {
            let key = if i < j { (i, j) } else { (j, i) };
            if seen_pairs.insert(key) {
                edges.push(RelatedGraphEdgeDto {
                    source: entries[key.0].path.display().to_string(),
                    target: entries[key.1].path.display().to_string(),
                    weight,
                });
            }
        }
    }
    edges
}

#[utoipa::path(
    get,
    path = "/api/library/related-graph",
    tag = "library",
    params(RelatedGraphQuery),
    responses(
        (status = 200, description = "タグの一致度で結んだ作品間の関連マップ", body = RelatedGraphResponse),
        (status = 403, description = "許可されていないフォルダです"),
        (status = 400, description = "走査に失敗しました"),
    ),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn related_graph(
    _user: AuthUser,
    State(state): State<AppState>,
    Query(q): Query<RelatedGraphQuery>,
) -> Result<Json<RelatedGraphResponse>, (StatusCode, String)> {
    let dir = state
        .library_roots
        .resolve(&q.dir)
        .map_err(|e| (StatusCode::FORBIDDEN, e))?;
    let min_similarity = q.min_similarity.unwrap_or(DEFAULT_MIN_SIMILARITY);
    let max_edges_per_node = q.max_edges_per_node.unwrap_or(DEFAULT_MAX_EDGES_PER_NODE);

    let index_query = IndexQuery::default();
    let (_total, entries) = tokio::task::spawn_blocking(move || library::query_dir_indexed(&dir, &index_query))
        .await
        .map_err(|e| (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()))?
        .map_err(|e| (StatusCode::BAD_REQUEST, e.to_string()))?;

    let edges = compute_related_edges(&entries, min_similarity, max_edges_per_node);

    // 孤立ノード(どのエッジにも参加しない作品)は関連マップに表示しても
    // 意味が無いため除外する。
    let connected: std::collections::HashSet<&str> = edges
        .iter()
        .flat_map(|e| [e.source.as_str(), e.target.as_str()])
        .collect();
    let nodes = entries
        .into_iter()
        .filter_map(|entry| {
            let path = entry.path.display().to_string();
            if !connected.contains(path.as_str()) {
                return None;
            }
            let thumbnail_url =
                (entry.page_count > 0).then(|| thumbnail_url_for(&path, entry.added_at, entry.page_count));
            Some(RelatedGraphNodeDto {
                path,
                title: entry.title,
                author: entry.author,
                thumbnail_url,
            })
        })
        .collect();

    Ok(Json(RelatedGraphResponse { nodes, edges }))
}

#[derive(Deserialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct SetRatingRequest {
    pub path: String,
    pub rating: u8,
}

#[utoipa::path(
    put,
    path = "/api/library/rating",
    tag = "library",
    request_body = SetRatingRequest,
    responses((status = 204, description = "保存しました(0は未評価)")),
    security(("session_cookie" = []), ("bearer_token" = [])),
)]
pub async fn set_rating(
    PersonalLibraryAccess(user): PersonalLibraryAccess,
    State(state): State<AppState>,
    Json(req): Json<SetRatingRequest>,
) -> Result<StatusCode, StatusCode> {
    ratings::set(&state.db, &user.id, &req.path, req.rating)
        .await
        .map_err(|_| StatusCode::INTERNAL_SERVER_ERROR)?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::*;

    fn entry(path: &str) -> library::WorkEntry {
        library::WorkEntry {
            path: PathBuf::from(path),
            title: path.to_string(),
            author: None,
            tags: Vec::new(),
            page_count: 1,
            added_at: 0,
            source_url: None,
            kind: Default::default(),
            description: None,
            external_links: None,
            published_at: None,
            has_video: false,
            series: None,
            series_number: None,
            thumbnail: None,
        }
    }

    fn entry_with_tags(path: &str, tags: &[&str]) -> library::WorkEntry {
        library::WorkEntry {
            tags: tags.iter().map(|t| t.to_string()).collect(),
            ..entry(path)
        }
    }

    #[test]
    fn compute_related_edges_links_only_pairs_at_or_above_the_threshold() {
        let entries = vec![
            entry_with_tags("/lib/a.cbz", &["恋愛", "学園", "コメディ"]),
            entry_with_tags("/lib/b.cbz", &["恋愛", "学園", "ファンタジー"]),
            entry_with_tags("/lib/c.cbz", &["ホラー"]),
        ];
        // a-b: 共通2/和集合4 = 0.5。a-c, b-cは共通タグ無しで0。
        let edges = compute_related_edges(&entries, 0.15, 5);
        assert_eq!(edges.len(), 1, "閾値未満のペアは結ばれない");
        assert_eq!(edges[0].source, "/lib/a.cbz");
        assert_eq!(edges[0].target, "/lib/b.cbz");
        assert_eq!(edges[0].weight, 0.5);
    }

    #[test]
    fn compute_related_edges_does_not_duplicate_a_pair_seen_from_both_sides() {
        let entries = vec![
            entry_with_tags("/lib/a.cbz", &["x", "y"]),
            entry_with_tags("/lib/b.cbz", &["x", "y"]),
        ];
        let edges = compute_related_edges(&entries, 0.15, 5);
        assert_eq!(edges.len(), 1, "A→BとB→Aの両視点から見えても1本にまとめる");
    }

    #[test]
    fn compute_related_edges_caps_edges_per_node_to_the_strongest_matches() {
        let entries = vec![
            entry_with_tags("/lib/a.cbz", &["x", "y"]),
            entry_with_tags("/lib/b.cbz", &["x", "y"]),
            entry_with_tags("/lib/c.cbz", &["x", "y"]),
        ];
        // 3作品totally同一タグ、max_edges_per_node=1なら各ノード最大1本まで。
        let edges = compute_related_edges(&entries, 0.15, 1);
        assert!(edges.len() <= 2, "各ノードにつき最大1本までしか候補に残らない");
    }

    #[test]
    fn classify_progress_prioritizes_completed_over_in_progress() {
        assert_eq!(
            classify_progress(Some(&ReadProgress {
                last_read_page: 3,
                completed_at: Some(1),
            })),
            LibraryProgressFilter::Done,
            "completed_atがあれば読み返していても読了扱いのまま"
        );
        assert_eq!(
            classify_progress(Some(&ReadProgress {
                last_read_page: 3,
                completed_at: None,
            })),
            LibraryProgressFilter::Reading
        );
        assert_eq!(
            classify_progress(Some(&ReadProgress {
                last_read_page: 0,
                completed_at: None,
            })),
            LibraryProgressFilter::Unread
        );
        assert_eq!(classify_progress(None), LibraryProgressFilter::Unread);
    }

    /// ★評価ソート・進捗絞り込みが、SQLへpushdownできない候補集合に対して
    /// アプリ層で正しく適用されることを確認する(DB/ファイルI/O無しの
    /// 純粋関数として切り出したことでネットワーク/ディスクに触れずに
    /// テストできる)。
    #[test]
    fn apply_hybrid_ordering_filters_by_progress_and_sorts_by_rating_desc() {
        let candidates: Vec<PathBuf> = ["/lib/a.cbz", "/lib/b.cbz", "/lib/c.cbz"].map(PathBuf::from).into();
        let mut ratings = HashMap::new();
        ratings.insert("/lib/a.cbz".to_string(), 3u8);
        ratings.insert("/lib/b.cbz".to_string(), 5u8);
        // c.cbzは未評価(0扱い)。

        let mut progress = HashMap::new();
        progress.insert(
            "b.cbz".to_string(),
            ReadProgress {
                last_read_page: 10,
                completed_at: Some(100),
            },
        );
        // a.cbz/c.cbzは進捗無し(未読)。

        let progress_for = |path: &std::path::Path| -> Option<&ReadProgress> {
            path.file_name().and_then(|n| progress.get(n.to_str().unwrap()))
        };

        // 進捗フィルタ無し、rating降順: b(5) > a(3) > c(0)。
        let (total, page) = apply_hybrid_ordering(
            candidates.clone(),
            None,
            true,
            LibrarySortOrder::Desc,
            &ratings,
            progress_for,
            (0, 10),
        );
        assert_eq!(total, 3);
        assert_eq!(
            page.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            vec!["/lib/b.cbz", "/lib/a.cbz", "/lib/c.cbz"]
        );

        // 「未読」だけに絞り込み: b.cbz(読了)は除外され、a/cの2件だけが残る。
        let (total, page) = apply_hybrid_ordering(
            candidates.clone(),
            Some(LibraryProgressFilter::Unread),
            false,
            LibrarySortOrder::Asc,
            &ratings,
            progress_for,
            (0, 10),
        );
        assert_eq!(total, 2);
        assert_eq!(
            page.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            vec!["/lib/a.cbz", "/lib/c.cbz"]
        );

        // offset/limitがフィルタ・ソート後の集合に対して効くこと。
        let (total, page) = apply_hybrid_ordering(
            candidates,
            None,
            true,
            LibrarySortOrder::Desc,
            &ratings,
            progress_for,
            (1, 1),
        );
        assert_eq!(total, 3, "totalはoffset/limit適用前の件数");
        assert_eq!(
            page.iter().map(|p| p.display().to_string()).collect::<Vec<_>>(),
            vec!["/lib/a.cbz"]
        );
    }
}
