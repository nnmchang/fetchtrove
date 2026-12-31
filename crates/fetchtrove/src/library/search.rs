//! ライブラリの全文検索(Tantivy)。
//!
//! 作品の情報の正本は索引DB(SQLite、[`super::INDEX_DB_FILE_NAME`])のままにし、
//! ここで持つTantivyの索引は「索引DBからいつでも作り直せる派生物」として扱う。
//! 消えても壊れても作り直せば済むため、ライブラリのフォルダ(Windowsのドライブ
//! 上のこともあり、mmapが遅く不安定)ではなく、Webサーバーのデータフォルダ
//! (ローカルディスク)に置く([`configure`])。置き場所が設定されていない
//! プロセス(CLI等)では全文検索を使わず、従来どおりSQLの部分一致で探す。
//!
//! ## 索引DBとの同期
//!
//! 索引DBにはWebサーバー以外(CLIでのダウンロード等)も別プロセスから書き込む
//! 一方、Tantivyの索引に書き込めるのは1プロセスだけ。そこで索引DBへの書き込み
//! (追加・更新・削除)ごとに変更番号(`search_meta.seq`)を1つ進め、追加・更新した
//! 行には`entries.search_seq`、削除した作品には`entry_deletions.seq`としてその番号を
//! 記録する([`super::upsert_entries`]・[`super::delete_entries`])。Webサーバーは
//! 検索の前に、前回反映した番号より新しい変更だけを読んでTantivyへ反映し
//! ([`SearchIndex::catch_up`])、反映した番号をTantivyのコミットに添えて保存する
//! (コミットと番号が必ず一緒に残るため、途中で落ちても続きから追いつける)。
//!
//! 索引DBが作り直された(ファイルを消した等)・スキーマを変えた・番号が巻き戻った
//! 場合は、裏で全件から作り直す。作り直している間は呼び出し側がSQLの部分一致に
//! 切り替えるため、検索が止まることはない。
//!
//! ## 分かち書き
//!
//! タイトルには日本語・英語・中国語が混ざり、キャラクター名・サークル名のような
//! 辞書に無い固有名詞が多いため、形態素解析ではなく、NFKC正規化・小文字化した
//! 文字列の英数字の連なりを2文字ずつに区切る(bigram。1文字だけの連なりはその
//! 1文字)。検索語も同じく区切ってフレーズとして探すことで、従来の部分一致と
//! 同じ感覚で探せる(英字も単語単位ではないので「lpha」で「Alpha」が見つかる)。

use std::cell::OnceCell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use anyhow::Context;
use sea_orm::entity::prelude::*;
use sea_orm::{DatabaseConnection, FromQueryResult, QuerySelect, Statement};
use serde::{Deserialize, Serialize};
use sha2::Digest;
use tantivy::collector::{Collector, SegmentCollector};
use tantivy::columnar::StrColumn;
use tantivy::query::{AllQuery, BooleanQuery, BoostQuery, Occur, PhraseQuery, Query, RegexQuery, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, NumericOptions, STRING, Schema, TextFieldIndexing, TextOptions};
use tantivy::tokenizer::{Token, TokenStream, Tokenizer};
use tantivy::{
    DocId, Index, IndexReader, IndexWriter, ReloadPolicy, Score, SegmentOrdinal, SegmentReader, TantivyDocument, Term,
};
use unicode_normalization::UnicodeNormalization;

use super::query_syntax::{SearchField, SearchFlag, SearchTerm, flags_of, terms_of};
use super::{Entries, EntryColumn, IndexDb, IndexQuery, IndexSortKey, SortOrder, index_runtime};

/// Tantivyの索引の形(フィールド・分かち書き)を変えたら上げる。保存済みの索引の
/// 番号と違えば全件から作り直す。
const SCHEMA_VERSION: u32 = 3;

/// 分かち書き([`BigramTokenizer`])の登録名。保存済みの索引が参照するため、旧名のまま。
const TOKENIZER_NAME: &str = "comic_scraper_bigram";

/// 書き込みに使うメモリの上限。10万件規模の作り直しでも数回のフラッシュで済む。
const WRITER_MEMORY_BUDGET: usize = 50_000_000;

/// 作り直しに失敗した後、次に試すまでの間隔(失敗し続ける状態で検索のたびに
/// 作り直しを走らせないため)。
const RETRY_AFTER_FAILURE: Duration = Duration::from_secs(300);

/// 各フィールドの重み。タイトルに一致した作品を、タグ・作者名だけに一致した
/// 作品より上に出す。
const TITLE_BOOST: Score = 3.0;
const TAGS_BOOST: Score = 2.0;
const AUTHOR_BOOST: Score = 1.5;

// --- 置き場所 -----------------------------------------------------------------

static ROOT: OnceLock<PathBuf> = OnceLock::new();

#[cfg(test)]
thread_local! {
    /// テストはプロセス内で並行に走るため、置き場所をテストごと(スレッドごと)に
    /// 設定する(他のテストが従来のSQLの部分一致のまま動くように)。
    static TEST_ROOT: std::cell::RefCell<Option<PathBuf>> = const { std::cell::RefCell::new(None) };
}

#[cfg(test)]
pub(super) fn set_test_root(root: Option<PathBuf>) {
    TEST_ROOT.with(|r| *r.borrow_mut() = root);
}

/// 全文検索の索引を置くフォルダを設定する(Webサーバーの起動時に1回だけ呼ぶ)。
/// 呼ばなければ全文検索は使わない。
pub fn configure(root: PathBuf) {
    let _ = ROOT.set(root);
}

fn root() -> Option<PathBuf> {
    #[cfg(test)]
    if let Some(root) = TEST_ROOT.with(|r| r.borrow().clone()) {
        return Some(root);
    }
    ROOT.get().cloned()
}

/// ライブラリのフォルダ`dir`(正規化済み)の索引を置くフォルダ。フォルダごとに
/// パスのハッシュで分ける。
fn index_dir(root: &Path, dir: &Path) -> PathBuf {
    let hash = sha2::Sha256::digest(dir.to_string_lossy().as_bytes());
    let name: String = hash[..8].iter().map(|b| format!("{b:02x}")).collect();
    root.join(name)
}

// --- 分かち書き ---------------------------------------------------------------

/// `text`をNFKC正規化・小文字化し、英数字の連なりごとに2文字ずつ区切る。
/// 1文字だけの連なりはその1文字を返す。記号・空白は連なりの区切りとして捨てる。
pub(super) fn bigrams(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut run: Vec<char> = Vec::new();
    let flush = |run: &mut Vec<char>, out: &mut Vec<String>| {
        match run.len() {
            0 => {}
            1 => out.push(run[0].to_string()),
            _ => out.extend(run.windows(2).map(|pair| pair.iter().collect::<String>())),
        }
        run.clear();
    };
    for c in text.nfkc().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            run.push(c);
        } else {
            flush(&mut run, &mut out);
        }
    }
    flush(&mut run, &mut out);
    out
}

/// [`bigrams`]で区切るTantivyの分かち書き。
#[derive(Clone, Default)]
struct BigramTokenizer;

struct BigramTokenStream {
    tokens: Vec<Token>,
    current: Option<usize>,
}

impl Tokenizer for BigramTokenizer {
    type TokenStream<'a> = BigramTokenStream;

    fn token_stream<'a>(&'a mut self, text: &'a str) -> BigramTokenStream {
        let tokens = bigrams(text)
            .into_iter()
            .enumerate()
            .map(|(position, text)| Token {
                // 元の文字列での位置(強調表示用)は使わないので持たない。
                offset_from: 0,
                offset_to: 0,
                position,
                text,
                position_length: 1,
            })
            .collect();
        BigramTokenStream { tokens, current: None }
    }
}

impl TokenStream for BigramTokenStream {
    fn advance(&mut self) -> bool {
        let next = self.current.map_or(0, |i| i + 1);
        self.current = Some(next);
        next < self.tokens.len()
    }

    fn token(&self) -> &Token {
        &self.tokens[self.current.unwrap_or(0)]
    }

    fn token_mut(&mut self) -> &mut Token {
        &mut self.tokens[self.current.unwrap_or(0)]
    }
}

// --- スキーマ -----------------------------------------------------------------

#[derive(Clone, Copy)]
struct Fields {
    /// 索引DBのキー。更新・削除で文書を探すのにも使う。
    file_name: Field,
    title: Field,
    author: Field,
    /// タグ(1つずつ別の値として入れる)。検索用。
    tags: Field,
    /// 以下は絞り込み・並び替えのために、一致した作品ごとに読み出す値。
    /// 索引DBの`tags`列(JSON配列)そのもの。
    tags_json: Field,
    source_url: Field,
    kind: Field,
    page_count: Field,
    added_at: Field,
    published_ts: Field,
    /// 作品の状態のビットの組([`FLAG_DESCRIPTION`]等。`has:`の判定用)。
    flags: Field,
}

/// [`Fields::flags`]のビット: 概要文がある。
const FLAG_DESCRIPTION: i64 = 1;
/// [`Fields::flags`]のビット: 外部リンクがある。
const FLAG_LINK: i64 = 2;
/// [`Fields::flags`]のビット: 動画を含む。
const FLAG_VIDEO: i64 = 4;

fn build_schema() -> (Schema, Fields) {
    let mut builder = Schema::builder();
    let searchable = TextOptions::default()
        .set_indexing_options(
            TextFieldIndexing::default()
                .set_tokenizer(TOKENIZER_NAME)
                .set_index_option(IndexRecordOption::WithFreqsAndPositions),
        )
        .set_fast("raw");
    let fast_only = TextOptions::default().set_fast("raw");
    let fast_i64 = NumericOptions::default().set_fast();
    let fields = Fields {
        file_name: builder.add_text_field("file_name", STRING.set_fast("raw")),
        title: builder.add_text_field("title", searchable.clone()),
        author: builder.add_text_field("author", searchable.clone()),
        tags: builder.add_text_field(
            "tags",
            TextOptions::default().set_indexing_options(
                TextFieldIndexing::default()
                    .set_tokenizer(TOKENIZER_NAME)
                    .set_index_option(IndexRecordOption::WithFreqsAndPositions),
            ),
        ),
        tags_json: builder.add_text_field("tags_json", fast_only.clone()),
        source_url: builder.add_text_field("source_url", fast_only.clone()),
        kind: builder.add_text_field("kind", fast_only),
        page_count: builder.add_i64_field("page_count", fast_i64.clone()),
        added_at: builder.add_i64_field("added_at", fast_i64.clone()),
        published_ts: builder.add_i64_field("published_ts", fast_i64.clone()),
        flags: builder.add_i64_field("flags", fast_i64),
    };
    (builder.build(), fields)
}

/// 索引DBから読む、Tantivyへ入れる列。
#[derive(Debug, FromQueryResult)]
struct SourceRow {
    file_name: String,
    title: String,
    author: Option<String>,
    tags: String,
    source_url: Option<String>,
    kind: String,
    page_count: i64,
    added_at: i64,
    published_ts: Option<i64>,
    /// [`Fields::flags`]の値([`read_rows`]がSQLで求める)。
    flags: i64,
}

const SOURCE_COLUMNS: [EntryColumn; 9] = [
    EntryColumn::FileName,
    EntryColumn::Title,
    EntryColumn::Author,
    EntryColumn::Tags,
    EntryColumn::SourceUrl,
    EntryColumn::Kind,
    EntryColumn::PageCount,
    EntryColumn::AddedAt,
    EntryColumn::PublishedTs,
];

fn to_document(fields: &Fields, row: &SourceRow) -> TantivyDocument {
    let mut doc = TantivyDocument::new();
    doc.add_text(fields.file_name, &row.file_name);
    doc.add_text(fields.title, &row.title);
    if let Some(author) = &row.author {
        doc.add_text(fields.author, author);
    }
    for tag in serde_json::from_str::<Vec<String>>(&row.tags).unwrap_or_default() {
        doc.add_text(fields.tags, &tag);
    }
    doc.add_text(fields.tags_json, &row.tags);
    if let Some(url) = &row.source_url {
        doc.add_text(fields.source_url, url);
    }
    doc.add_text(fields.kind, &row.kind);
    doc.add_i64(fields.page_count, row.page_count);
    doc.add_i64(fields.added_at, row.added_at);
    if let Some(ts) = row.published_ts {
        doc.add_i64(fields.published_ts, ts);
    }
    doc.add_i64(fields.flags, row.flags);
    doc
}

// --- 索引DB側の変更番号 -----------------------------------------------------

/// Tantivyのコミットに添えて保存する値。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Payload {
    schema: u32,
    /// 索引DBを作った時に決める識別子([`DbMeta::db_id`])。索引DBが作り直されたことを
    /// 見分ける(作り直すと変更番号が0から振り直されるため、番号だけでは分からない)。
    db_id: String,
    /// ここまでの変更を反映済みという変更番号。
    seq: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DbMeta {
    db_id: String,
    seq: i64,
}

async fn read_db_meta(db: &DatabaseConnection) -> anyhow::Result<DbMeta> {
    let row = db
        .query_one_raw(Statement::from_string(
            db.get_database_backend(),
            "SELECT seq, db_id FROM search_meta WHERE id = 1",
        ))
        .await
        .context("ライブラリ索引の変更番号を読めませんでした")?
        .context("ライブラリ索引に変更番号がありません")?;
    Ok(DbMeta {
        seq: row.try_get("", "seq")?,
        db_id: row.try_get("", "db_id")?,
    })
}

async fn read_rows(db: &DatabaseConnection, after_seq: Option<i64>) -> anyhow::Result<Vec<SourceRow>> {
    let flags = format!(
        "({}) * {FLAG_DESCRIPTION} + ({}) * {FLAG_LINK} + \"has_video\" * {FLAG_VIDEO}",
        super::HAS_DESCRIPTION_SQL,
        super::HAS_LINK_SQL
    );
    let mut select = Entries::find()
        .select_only()
        .columns(SOURCE_COLUMNS)
        .expr_as(Expr::cust(flags), "flags");
    if let Some(seq) = after_seq {
        select = select.filter(EntryColumn::SearchSeq.gt(seq));
    }
    select
        .into_model::<SourceRow>()
        .all(db)
        .await
        .context("ライブラリ索引の読み込みに失敗しました")
}

async fn read_deletions(db: &DatabaseConnection, after_seq: i64) -> anyhow::Result<Vec<String>> {
    let rows = db
        .query_all_raw(Statement::from_sql_and_values(
            db.get_database_backend(),
            "SELECT file_name FROM entry_deletions WHERE seq > ?",
            [after_seq.into()],
        ))
        .await
        .context("ライブラリ索引の削除記録を読めませんでした")?;
    rows.into_iter()
        .map(|row| row.try_get("", "file_name").map_err(Into::into))
        .collect()
}

// --- 索引本体 -----------------------------------------------------------------

/// 1つのライブラリ(索引DB)に対応するTantivyの索引。
pub(super) struct SearchIndex {
    fields: Fields,
    reader: IndexReader,
    writer: Mutex<IndexWriter>,
    /// 反映済みの位置。書き込み(反映)は1つずつ行うため、ロックも兼ねる。
    synced: Mutex<Synced>,
}

struct Synced {
    payload: Payload,
    /// 最後に追いついた時の索引DBの状態([`IndexDb::version`])。変わっていなければ
    /// 索引DBを読みに行かない。
    version: Option<super::IndexVersion>,
}

impl SearchIndex {
    /// `path`の索引を開く(無ければ作る)。中身は呼び出し側が確かめる。
    ///
    /// 保存済みの索引の形(フィールド)が今の形と違えば、作り直す。中身を入れ直す
    /// だけでは、索引は保存済みの形のままで、今の形の文書を書き込めないため。
    fn open(path: &Path) -> anyhow::Result<(Self, Option<Payload>)> {
        let (schema, _) = build_schema();
        if path.join("meta.json").is_file() {
            let index = Index::open_in_dir(path).context("全文検索の索引を開けませんでした")?;
            if index.schema() == schema {
                return Self::open_index(index, true);
            }
            // 書き込みのロックを取れる(他のプロセスが使っていない)ことを確かめてから消す。
            let writer: IndexWriter = index
                .writer_with_num_threads(1, WRITER_MEMORY_BUDGET)
                .context("全文検索の索引に書き込めません(別のプロセスが使用中の可能性があります)")?;
            drop(writer);
            drop(index);
            std::fs::remove_dir_all(path).context("形の古い全文検索の索引を消せませんでした")?;
        }
        std::fs::create_dir_all(path).context("全文検索の索引のフォルダを作れませんでした")?;
        let index = Index::create_in_dir(path, schema).context("全文検索の索引を作れませんでした")?;
        Self::open_index(index, false)
    }

    /// 開いた(作った)索引`index`を使えるようにする。`existing`なら保存済みの
    /// 反映位置を読む。
    fn open_index(index: Index, existing: bool) -> anyhow::Result<(Self, Option<Payload>)> {
        let (_, fields) = build_schema();
        let payload = if existing {
            index
                .load_metas()
                .ok()
                .and_then(|meta| meta.payload)
                .and_then(|p| serde_json::from_str::<Payload>(&p).ok())
                .filter(|p| p.schema == SCHEMA_VERSION)
        } else {
            None
        };
        index.tokenizers().register(TOKENIZER_NAME, BigramTokenizer);
        let writer = index
            .writer_with_num_threads(1, WRITER_MEMORY_BUDGET)
            .context("全文検索の索引に書き込めません(別のプロセスが使用中の可能性があります)")?;
        let reader = index
            .reader_builder()
            .reload_policy(ReloadPolicy::Manual)
            .try_into()
            .context("全文検索の索引を読めませんでした")?;
        let search_index = SearchIndex {
            fields,
            reader,
            writer: Mutex::new(writer),
            synced: Mutex::new(Synced {
                payload: payload.clone().unwrap_or(Payload {
                    schema: SCHEMA_VERSION,
                    db_id: String::new(),
                    seq: -1,
                }),
                version: None,
            }),
        };
        Ok((search_index, payload))
    }

    /// 全件を索引DBから読み直して入れ直す。
    fn rebuild(&self, db: &DatabaseConnection) -> anyhow::Result<()> {
        let mut synced = self.synced.lock().unwrap_or_else(|e| e.into_inner());
        // 番号を先に読む。行を読む間に書き込まれた変更はこの番号より新しいため、
        // 次の追いつきで拾われる。
        let meta = index_runtime().block_on(read_db_meta(db))?;
        let rows = index_runtime().block_on(read_rows(db, None))?;
        let payload = Payload {
            schema: SCHEMA_VERSION,
            db_id: meta.db_id,
            seq: meta.seq,
        };
        let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
        writer.delete_all_documents()?;
        for row in &rows {
            writer.add_document(to_document(&self.fields, row))?;
        }
        self.commit(&mut writer, &payload)?;
        synced.payload = payload;
        synced.version = None;
        Ok(())
    }

    fn commit(&self, writer: &mut IndexWriter, payload: &Payload) -> anyhow::Result<()> {
        let mut prepared = writer.prepare_commit().context("全文検索の索引の更新に失敗しました")?;
        prepared.set_payload(&serde_json::to_string(payload)?);
        prepared.commit().context("全文検索の索引の更新に失敗しました")?;
        self.reader.reload().context("全文検索の索引を読めませんでした")?;
        Ok(())
    }

    /// 前回反映した後の索引DBの変更を反映する。索引DBが作り直されていた等で
    /// 差分では追いつけなければ`Ok(false)`(呼び出し側が作り直す)。
    fn catch_up(&self, index: &IndexDb) -> anyhow::Result<bool> {
        let version = index.version();
        let mut synced = self.synced.lock().unwrap_or_else(|e| e.into_inner());
        if synced.version.as_ref() == Some(&version) {
            return Ok(true);
        }
        let db = &index.reader;
        let rt = index_runtime();
        let meta = rt.block_on(read_db_meta(db))?;
        if meta.db_id != synced.payload.db_id || meta.seq < synced.payload.seq {
            return Ok(false);
        }
        if meta.seq > synced.payload.seq {
            let after = synced.payload.seq;
            // 削除を先に、追加・更新を後に反映する(消してから同じ名前で保存し直した
            // 作品を正しく残すため)。番号は先に読んだ`meta.seq`までを反映済みとする。
            // それより後の変更を読んでしまっても、次回もう一度反映するだけで害は無い。
            let deleted = rt.block_on(read_deletions(db, after))?;
            let rows = rt.block_on(read_rows(db, Some(after)))?;
            let payload = Payload {
                seq: meta.seq,
                ..synced.payload.clone()
            };
            let mut writer = self.writer.lock().unwrap_or_else(|e| e.into_inner());
            for name in deleted.iter().chain(rows.iter().map(|row| &row.file_name)) {
                writer.delete_term(Term::from_field_text(self.fields.file_name, name));
            }
            for row in &rows {
                writer.add_document(to_document(&self.fields, row))?;
            }
            self.commit(&mut writer, &payload)?;
            synced.payload = payload;
        }
        synced.version = Some(version);
        Ok(true)
    }

    /// 検索語`terms`に一致する作品を、関連度とともに返す(絞り込み・並び替えはしない)。
    /// どの語にも英数字が1文字も無ければ`None`(呼び出し側がSQLの部分一致で探す)。
    fn search(&self, terms: &[SearchTerm]) -> anyhow::Result<Option<Vec<SearchHit>>> {
        let Some(query) = build_query(&self.fields, terms) else {
            return Ok(None);
        };
        let searcher = self.reader.searcher();
        let mut hits = searcher
            .search(query.as_ref(), &HitCollector)
            .context("全文検索に失敗しました")?;
        let checks: Vec<(&SearchTerm, Vec<String>)> = terms
            .iter()
            .filter(|term| (term.negated || term.exact) && term.field != SearchField::Source)
            .map(|term| (term, bigrams(&term.text)))
            .filter(|(_, tokens)| !tokens.is_empty())
            .collect();
        if !checks.is_empty() {
            hits.retain(|hit| {
                let target = MatchTarget::new(hit);
                checks
                    .iter()
                    .all(|(term, tokens)| target.matches(term.field, tokens, term.exact) != term.negated)
            });
        }
        let sources: Vec<&SearchTerm> = terms.iter().filter(|term| term.field == SearchField::Source).collect();
        if !sources.is_empty() {
            hits.retain(|hit| {
                let url = hit.source_url.as_deref().unwrap_or_default();
                sources.iter().all(|term| {
                    let matched = if term.exact {
                        super::source_host_matches(url, &term.text)
                    } else {
                        contains_ignore_ascii_case(url, &term.text)
                    };
                    matched != term.negated
                })
            });
        }
        Ok(Some(hits))
    }
}

/// 検索語のすべての語を満たす作品を探す問い合わせ。項目を指定しない語は
/// タイトル・タグ・作者名のいずれかに含まれればよい。
///
/// 除く語(`-`)と値全体との一致(`=`)はここでは候補を絞るだけにし、正確な判定は
/// 一致した作品を読み出してから行う([`SearchIndex::search`])。英数字を含まない語は
/// 区切った断片が無く探せないため無視する。
fn build_query(fields: &Fields, terms: &[SearchTerm]) -> Option<Box<dyn Query>> {
    let mut usable = false;
    let mut musts: Vec<(Occur, Box<dyn Query>)> = Vec::new();
    for term in terms {
        // 取得元は索引に分かち書きして持たないため、一致した作品をあとから絞る
        // ([`SearchIndex::search`])。
        if term.field == SearchField::Source {
            continue;
        }
        let tokens = bigrams(&term.text);
        if tokens.is_empty() {
            continue;
        }
        usable = true;
        if term.negated {
            continue;
        }
        let targets: &[(Field, Score)] = match term.field {
            SearchField::Any => &[
                (fields.title, TITLE_BOOST),
                (fields.tags, TAGS_BOOST),
                (fields.author, AUTHOR_BOOST),
            ],
            SearchField::Title => &[(fields.title, TITLE_BOOST)],
            SearchField::Tag => &[(fields.tags, TAGS_BOOST)],
            SearchField::Author => &[(fields.author, AUTHOR_BOOST)],
            SearchField::Source => continue,
        };
        let per_field: Vec<(Occur, Box<dyn Query>)> = targets
            .iter()
            .map(|&(field, boost)| {
                let query: Box<dyn Query> = Box::new(BoostQuery::new(word_query(field, &tokens), boost));
                (Occur::Should, query)
            })
            .collect();
        let query: Box<dyn Query> = if per_field.len() == 1 {
            per_field.into_iter().next().map(|(_, q)| q)?
        } else {
            Box::new(BooleanQuery::new(per_field))
        };
        musts.push((Occur::Must, query));
    }
    if !usable {
        return None;
    }
    match musts.len() {
        // 除く語だけなら、全作品から除く。
        0 => Some(Box::new(AllQuery)),
        1 => musts.into_iter().next().map(|(_, q)| q),
        _ => Some(Box::new(BooleanQuery::new(musts))),
    }
}

/// `hay`(ある値を[`bigrams`]で区切ったもの)が、`needle`(検索語を区切ったもの)を
/// 含むか。[`word_query`]と同じ判定(断片が連続して現れる。1文字の語はその文字を
/// 含む断片がある)。`exact`なら値全体が一致するか。
fn tokens_contain(hay: &[String], needle: &[String], exact: bool) -> bool {
    if exact {
        return hay == needle;
    }
    match needle {
        [single] if single.chars().count() == 1 => {
            let c = single.chars().next().unwrap_or_default();
            hay.iter().any(|token| token.contains(c))
        }
        _ => hay.windows(needle.len()).any(|window| window == needle),
    }
}

/// 一致した作品のうち、語の判定に使う項目を区切ったもの(要るものだけ作る)。
struct MatchTarget<'a> {
    hit: &'a SearchHit,
    title: OnceCell<Vec<String>>,
    author: OnceCell<Vec<String>>,
    tags: OnceCell<Vec<Vec<String>>>,
}

impl<'a> MatchTarget<'a> {
    fn new(hit: &'a SearchHit) -> Self {
        MatchTarget {
            hit,
            title: OnceCell::new(),
            author: OnceCell::new(),
            tags: OnceCell::new(),
        }
    }

    fn matches(&self, field: SearchField, needle: &[String], exact: bool) -> bool {
        let title = || tokens_contain(self.title.get_or_init(|| bigrams(&self.hit.title)), needle, exact);
        let author = || {
            tokens_contain(
                self.author
                    .get_or_init(|| self.hit.author.as_deref().map(bigrams).unwrap_or_default()),
                needle,
                exact,
            )
        };
        let tags = || {
            self.tags
                .get_or_init(|| {
                    serde_json::from_str::<Vec<String>>(&self.hit.tags_json)
                        .unwrap_or_default()
                        .iter()
                        .map(|tag| bigrams(tag))
                        .collect()
                })
                .iter()
                .any(|tag| tokens_contain(tag, needle, exact))
        };
        match field {
            SearchField::Any => title() || tags() || author(),
            SearchField::Title => title(),
            SearchField::Tag => tags(),
            SearchField::Author => author(),
            // 取得元は分かち書きせずに判定する([`SearchIndex::search`])。
            SearchField::Source => false,
        }
    }
}

/// 1語分の問い合わせ。区切った断片が連続して現れる(=元の語を部分文字列として含む)
/// 文書に一致する。
fn word_query(field: Field, tokens: &[String]) -> Box<dyn Query> {
    match tokens {
        [single] => {
            let mut chars = single.chars();
            match (chars.next(), chars.next()) {
                // 1文字だけの語は、その文字を含む断片(1文字だけの連なり・2文字の
                // 断片のどちらの側でも)すべてに一致させる。
                (Some(c), None) => {
                    let c = regex_escape(c);
                    match RegexQuery::from_pattern(&format!("{c}.?|.{c}"), field) {
                        Ok(query) => Box::new(query),
                        Err(_) => Box::new(TermQuery::new(
                            Term::from_field_text(field, single),
                            IndexRecordOption::WithFreqs,
                        )),
                    }
                }
                _ => Box::new(TermQuery::new(
                    Term::from_field_text(field, single),
                    IndexRecordOption::WithFreqs,
                )),
            }
        }
        _ => Box::new(PhraseQuery::new(
            tokens.iter().map(|t| Term::from_field_text(field, t)).collect(),
        )),
    }
}

fn regex_escape(c: char) -> String {
    if c.is_alphanumeric() {
        c.to_string()
    } else {
        format!("\\{c}")
    }
}

// --- 一致した作品の読み出し ---------------------------------------------------

/// 全文検索に一致した作品1件分。絞り込み・並び替え・フォルダ分けに要る値を持つ。
#[derive(Debug, Clone)]
pub(super) struct SearchHit {
    pub file_name: String,
    pub score: Score,
    pub title: String,
    pub author: Option<String>,
    /// 索引DBの`tags`列(JSON配列)そのもの。
    pub tags_json: String,
    pub source_url: Option<String>,
    pub kind: String,
    pub page_count: i64,
    pub added_at: i64,
    pub published_ts: Option<i64>,
    /// [`Fields::flags`]の値。
    pub flags: i64,
}

/// 一致した作品をすべて([`SearchHit`]として)集める。
struct HitCollector;

/// 文字列の値を読み出すフィールド。
const STR_FIELDS: [&str; 6] = ["file_name", "title", "author", "tags_json", "source_url", "kind"];
const FILE_NAME: usize = 0;
const TITLE: usize = 1;
const AUTHOR: usize = 2;
const TAGS_JSON: usize = 3;
const SOURCE_URL: usize = 4;
const KIND: usize = 5;

/// 一致した文書1件分の、文字列をまだ取り出していない(辞書の番号のままの)値。
struct RawHit {
    score: Score,
    ords: [Option<u64>; STR_FIELDS.len()],
    page_count: i64,
    added_at: i64,
    published_ts: Option<i64>,
    flags: i64,
}

/// セグメントごとの収集。文字列は一致した文書ごとに辞書を引くと、数万件に
/// 一致する検索語(1文字等)では秒単位かかるため、辞書の番号だけを集めておき、
/// 最後に番号順にまとめて取り出す。
struct HitSegmentCollector {
    columns: [Option<StrColumn>; STR_FIELDS.len()],
    page_count: tantivy::columnar::Column<i64>,
    added_at: tantivy::columnar::Column<i64>,
    published_ts: tantivy::columnar::Column<i64>,
    flags: tantivy::columnar::Column<i64>,
    hits: Vec<RawHit>,
}

impl Collector for HitCollector {
    type Fruit = Vec<SearchHit>;
    type Child = HitSegmentCollector;

    fn for_segment(&self, _: SegmentOrdinal, segment: &SegmentReader) -> tantivy::Result<HitSegmentCollector> {
        let fast = segment.fast_fields();
        let mut columns: [Option<StrColumn>; STR_FIELDS.len()] = Default::default();
        for (column, name) in columns.iter_mut().zip(STR_FIELDS) {
            *column = fast.str(name)?;
        }
        Ok(HitSegmentCollector {
            columns,
            page_count: fast.i64("page_count")?,
            added_at: fast.i64("added_at")?,
            published_ts: fast.i64("published_ts")?,
            flags: fast.i64("flags")?,
            hits: Vec::new(),
        })
    }

    fn requires_scoring(&self) -> bool {
        true
    }

    fn merge_fruits(&self, fruits: Vec<Vec<SearchHit>>) -> tantivy::Result<Vec<SearchHit>> {
        Ok(fruits.into_iter().flatten().collect())
    }
}

/// `column`の辞書から、`hits`が持つ`field`の番号の文字列をまとめて取り出す
/// (番号の昇順に並べた番号と文字列の組)。
fn decode_column(column: &StrColumn, hits: &[RawHit], field: usize) -> Vec<(u64, String)> {
    let mut ords: Vec<u64> = hits.iter().filter_map(|hit| hit.ords[field]).collect();
    ords.sort_unstable();
    ords.dedup();
    let mut values = Vec::with_capacity(ords.len());
    let ok = column
        .dictionary()
        .sorted_ords_to_term_cb(&ords, |bytes| values.push(String::from_utf8_lossy(bytes).into_owned()));
    if !matches!(ok, Ok(true)) || values.len() != ords.len() {
        return Vec::new();
    }
    ords.into_iter().zip(values).collect()
}

impl SegmentCollector for HitSegmentCollector {
    type Fruit = Vec<SearchHit>;

    fn collect(&mut self, doc: DocId, score: Score) {
        let mut ords = [None; STR_FIELDS.len()];
        for (ord, column) in ords.iter_mut().zip(&self.columns) {
            *ord = column.as_ref().and_then(|c| c.term_ords(doc).next());
        }
        self.hits.push(RawHit {
            score,
            ords,
            page_count: self.page_count.first(doc).unwrap_or(0),
            added_at: self.added_at.first(doc).unwrap_or(0),
            published_ts: self.published_ts.first(doc),
            flags: self.flags.first(doc).unwrap_or(0),
        });
    }

    fn harvest(self) -> Vec<SearchHit> {
        let decoded: Vec<Vec<(u64, String)>> = self
            .columns
            .iter()
            .enumerate()
            .map(|(field, column)| {
                column
                    .as_ref()
                    .map(|c| decode_column(c, &self.hits, field))
                    .unwrap_or_default()
            })
            .collect();
        let value = |hit: &RawHit, field: usize| -> Option<String> {
            let ord = hit.ords[field]?;
            let table = &decoded[field];
            let i = table.binary_search_by_key(&ord, |(o, _)| *o).ok()?;
            Some(table[i].1.clone())
        };
        self.hits
            .iter()
            .filter_map(|hit| {
                Some(SearchHit {
                    file_name: value(hit, FILE_NAME)?,
                    score: hit.score,
                    title: value(hit, TITLE).unwrap_or_default(),
                    author: value(hit, AUTHOR),
                    tags_json: value(hit, TAGS_JSON).unwrap_or_else(|| "[]".to_string()),
                    source_url: value(hit, SOURCE_URL),
                    kind: value(hit, KIND).unwrap_or_default(),
                    page_count: hit.page_count,
                    added_at: hit.added_at,
                    published_ts: hit.published_ts,
                    flags: hit.flags,
                })
            })
            .collect()
    }
}

// --- 絞り込み・並び替え -------------------------------------------------------

/// SQLiteの`LIKE '%needle%'`と同じく、ASCIIの大文字小文字だけを区別せずに含むか。
fn contains_ignore_ascii_case(haystack: &str, needle: &str) -> bool {
    haystack.to_ascii_lowercase().contains(&needle.to_ascii_lowercase())
}

/// [`super::filtered_entries`]と同じ絞り込み(検索語以外)を、一致した作品に適用する。
pub(super) fn filter_hits(hits: &mut Vec<SearchHit>, query: &IndexQuery) {
    let host = query.source_host.as_deref().map(str::trim).filter(|s| !s.is_empty());
    let kind = query.kind.map(|k| k.as_format());
    let flags = flags_of(query);
    let folder = super::folder_prefix(query);
    hits.retain(|hit| {
        host.is_none_or(|host| {
            hit.source_url
                .as_deref()
                .is_some_and(|url| contains_ignore_ascii_case(url, host))
        }) && kind.is_none_or(|kind| hit.kind == kind)
            && folder.as_deref().is_none_or(|prefix| hit.file_name.starts_with(prefix))
            && (!query.exclude_video_folders
                || hit.flags & FLAG_VIDEO == 0
                || hit.file_name.to_ascii_lowercase().ends_with(".cbz"))
            && query
                .group
                .as_ref()
                .is_none_or(|group| group.grouping.key(hit.source_url.as_deref(), hit.author.as_deref()) == group.key)
            && flags.iter().all(|term| {
                let matched = match term.flag {
                    SearchFlag::HasVideo => hit.flags & FLAG_VIDEO != 0,
                    SearchFlag::HasDescription => hit.flags & FLAG_DESCRIPTION != 0,
                    SearchFlag::HasLink => hit.flags & FLAG_LINK != 0,
                    SearchFlag::Kind(kind) => hit.kind == kind.as_format(),
                };
                matched != term.negated
            })
    });
}

/// [`super::sorted_entries`]と同じ並び替えを、一致した作品に適用する。関連度順は
/// 並び順(`order`)によらず関連度の高い順。同じ値の作品同士はタイトル順にする。
pub(super) fn sort_hits(hits: &mut [SearchHit], query: &IndexQuery) {
    use std::cmp::Ordering;
    let by_title = |a: &SearchHit, b: &SearchHit| a.title.cmp(&b.title).then_with(|| a.file_name.cmp(&b.file_name));
    let directed = |ord: Ordering| match query.order {
        SortOrder::Asc => ord,
        SortOrder::Desc => ord.reverse(),
    };
    match query.sort {
        IndexSortKey::Relevance => hits.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| by_title(a, b))),
        IndexSortKey::Title => hits.sort_by(|a, b| directed(by_title(a, b))),
        IndexSortKey::Author => hits.sort_by(|a, b| directed(a.author.cmp(&b.author)).then_with(|| by_title(a, b))),
        IndexSortKey::PageCount => {
            hits.sort_by(|a, b| directed(a.page_count.cmp(&b.page_count)).then_with(|| by_title(a, b)))
        }
        IndexSortKey::FileName => hits.sort_by(|a, b| directed(a.file_name.cmp(&b.file_name))),
        // 日付の無い作品は並び順によらず末尾。
        IndexSortKey::PublishedAt => hits.sort_by(|a, b| match (a.published_ts, b.published_ts) {
            (Some(x), Some(y)) => directed(x.cmp(&y)).then_with(|| by_title(a, b)),
            (Some(_), None) => Ordering::Less,
            (None, Some(_)) => Ordering::Greater,
            (None, None) => by_title(a, b),
        }),
    }
}

// --- 状態の管理 ---------------------------------------------------------------

/// 索引DB([`IndexDb`])ごとの全文検索の状態。
#[derive(Default)]
pub(super) struct SearchSlot {
    state: Mutex<SlotState>,
}

#[derive(Default)]
enum SlotState {
    #[default]
    NotStarted,
    Building,
    Ready(Arc<SearchIndex>),
    Failed(Instant),
}

/// `query`の検索語を全文検索で探せるなら、その索引を返す。まだ作っていなければ
/// 裏で作り始めて`None`を返す(呼び出し側はSQLの部分一致で探す)。
pub(super) fn engine_for(index: &Arc<IndexDb>, query: &IndexQuery) -> Option<Arc<SearchIndex>> {
    if terms_of(query).is_empty() {
        return None;
    }
    let root = root()?;
    let mut state = index.search.state.lock().unwrap_or_else(|e| e.into_inner());
    match &*state {
        SlotState::Ready(engine) => return Some(Arc::clone(engine)),
        SlotState::Building => return None,
        SlotState::Failed(at) if at.elapsed() < RETRY_AFTER_FAILURE => return None,
        SlotState::NotStarted | SlotState::Failed(_) => {}
    }
    *state = SlotState::Building;
    drop(state);
    let building = Arc::clone(index);
    let spawned = std::thread::Builder::new()
        .name("library-search-build".to_string())
        .spawn(move || {
            let result = prepare(&root, &building);
            let mut state = building.search.state.lock().unwrap_or_else(|e| e.into_inner());
            *state = match result {
                Ok(engine) => SlotState::Ready(Arc::new(engine)),
                Err(e) => {
                    eprintln!(
                        "警告: 全文検索の索引を用意できませんでした({}): {e:#}",
                        building.path.display()
                    );
                    SlotState::Failed(Instant::now())
                }
            };
        });
    if spawned.is_err() {
        *index.search.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::Failed(Instant::now());
    }
    None
}

/// 索引を開き、索引DBと食い違っていれば作り直してから、最新の変更まで追いつかせる。
fn prepare(root: &Path, index: &IndexDb) -> anyhow::Result<SearchIndex> {
    let dir = index.path.parent().unwrap_or(Path::new("."));
    let path = index_dir(root, dir);
    let (engine, payload) = match SearchIndex::open(&path) {
        Ok(opened) => opened,
        Err(e) => {
            // 開けない(壊れている・形が違う)索引は消して作り直す。別のプロセスが
            // 使用中で書き込めない場合は消さない。
            let locked = e.chain().any(|c| {
                matches!(
                    c.downcast_ref::<tantivy::TantivyError>(),
                    Some(tantivy::TantivyError::LockFailure(..))
                )
            });
            if locked {
                return Err(e);
            }
            eprintln!("警告: 全文検索の索引を作り直します({}): {e:#}", path.display());
            std::fs::remove_dir_all(&path).ok();
            SearchIndex::open(&path)?
        }
    };
    std::fs::write(path.join("library-dir.txt"), dir.to_string_lossy().as_bytes()).ok();
    let meta = index_runtime().block_on(read_db_meta(&index.reader))?;
    let reusable = payload.is_some_and(|p| p.db_id == meta.db_id && p.seq <= meta.seq);
    if !reusable {
        engine.rebuild(&index.reader)?;
    }
    if !engine.catch_up(index)? {
        engine.rebuild(&index.reader)?;
    }
    Ok(engine)
}

/// 全文検索で`query`に一致する作品を、`query`の絞り込み(検索語以外。`group`も
/// 含む)を適用して返す(並び替えはしない)。索引DBとの食い違いが見つかった場合は
/// 作り直しを始めて`None`を返す。
pub(super) fn search(
    engine: &SearchIndex,
    index: &Arc<IndexDb>,
    query: &IndexQuery,
) -> anyhow::Result<Option<Vec<SearchHit>>> {
    let terms = terms_of(query);
    if terms.is_empty() {
        return Ok(None);
    }
    if !engine.catch_up(index)? {
        *index.search.state.lock().unwrap_or_else(|e| e.into_inner()) = SlotState::NotStarted;
        engine_for(index, query);
        return Ok(None);
    }
    let Some(mut hits) = engine.search(&terms)? else {
        return Ok(None);
    };
    filter_hits(&mut hits, query);
    Ok(Some(hits))
}

/// 作品名(索引DBのキー)だけを並び順に返す。
pub(super) fn ordered_names(mut hits: Vec<SearchHit>, query: &IndexQuery) -> Vec<String> {
    sort_hits(&mut hits, query);
    hits.into_iter().map(|hit| hit.file_name).collect()
}

/// テスト用: `index`の全文検索の索引を、`old_schema`(以前の形)で作っておく。
#[cfg(test)]
pub(super) fn create_with_old_schema(index: &IndexDb, old_schema: Schema) {
    let root = root().expect("テストの索引の置き場所");
    let path = index_dir(&root, index.path.parent().unwrap_or(Path::new(".")));
    std::fs::create_dir_all(&path).unwrap();
    let old = Index::create_in_dir(&path, old_schema.clone()).unwrap();
    let mut writer: IndexWriter = old.writer_with_num_threads(1, WRITER_MEMORY_BUDGET).unwrap();
    let field = old_schema.get_field("file_name").unwrap();
    let mut doc = TantivyDocument::new();
    doc.add_text(field, "old.cbz");
    writer.add_document(doc).unwrap();
    let mut prepared = writer.prepare_commit().unwrap();
    prepared.set_payload(
        &serde_json::to_string(&Payload {
            schema: SCHEMA_VERSION - 1,
            db_id: String::new(),
            seq: 0,
        })
        .unwrap(),
    );
    prepared.commit().unwrap();
}

/// テスト用: 裏での作り直しが終わるまで待つ。
#[cfg(test)]
pub(super) fn wait_ready(index: &Arc<IndexDb>) -> bool {
    let deadline = Instant::now() + Duration::from_secs(60);
    while Instant::now() < deadline {
        match &*index.search.state.lock().unwrap() {
            SlotState::Ready(_) => return true,
            SlotState::Failed(_) => return false,
            _ => {}
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_is_split_into_overlapping_pairs_of_characters_per_run() {
        assert_eq!(bigrams("魔法少女"), vec!["魔法", "法少", "少女"]);
        assert_eq!(bigrams("Fate/Stay"), vec!["fa", "at", "te", "st", "ta", "ay"]);
        assert_eq!(bigrams("ご主人様 2"), vec!["ご主", "主人", "人様", "2"]);
        assert_eq!(bigrams("・!?"), Vec::<String>::new());
    }

    #[test]
    fn full_width_and_half_width_forms_are_unified() {
        assert_eq!(bigrams("ＡＢＣ"), bigrams("abc"));
        assert_eq!(bigrams("ｶﾞﾝﾏ"), bigrams("ガンマ"));
    }
}
