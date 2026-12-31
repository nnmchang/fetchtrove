//! タスク実行の共通ロジック: ワーカーへ `RunTask` を投げ、完了までイベントを
//! 消費して結果をDB([`crate::tasks::record_result`])と実行時状態
//! ([`TaskRuntime`])に反映する。手動実行(HTTPハンドラ、NDJSON配信あり)と
//! 自動実行(スケジューラ、配信先なし)の両方から使う。

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use tokio::sync::mpsc;

use crate::excluded_urls;
use crate::external_downloads::{self, EnqueueError, EnqueueOutcome};
use crate::state::AppState;
use crate::task_runtime::{MAX_PROGRESS_LOG_LINES, TaskProgress, TaskRuntime};
use crate::tasks::{self, FailedTaskItem, RetryOutcome, ScrapeTask, TaskResultCounts, UnavailableTaskItem};
use crate::worker::{Command, DownloadEvent};

/// [`spawn_run`]が何を実行するか。
pub enum RunKind {
    /// タスクのURL全体を実行し、結果で直近実行の結果を置き換える。
    Full,
    /// 直近実行で失敗した項目1件(`task.url`ではなくこのURL)だけを再実行し、
    /// 結果を失敗項目一覧へ反映する。
    RetryItem { url: String },
}

/// タスクをワーカーに投入し、完了(またはワーカー停止)まで非同期に監視する
/// タスクを spawn する。受け取った各イベントは `on_event` にも転送される
/// (手動実行時のNDJSON配信用。不要なら `|_| {}` を渡す)。
///
/// 呼び出し前に `runtime.try_start(&task.id)` で二重実行防止の確認を
/// 済ませておき、その戻り値(中断フラグ)を`cancel`にそのまま渡すこと
/// (ここでは`try_start`を呼ばない)。`state`から使う各フィールドはこの中で
/// 必要な分だけ`clone()`する(呼び出し側でバラバラに`clone()`して8引数を
/// 並べる必要が無いよう、`AppState`をまとめて受け取る)。
pub async fn spawn_run(
    state: &AppState,
    user_id: String,
    task: ScrapeTask,
    kind: RunKind,
    cancel: Arc<AtomicBool>,
    mut on_event: impl FnMut(DownloadEvent) + Send + 'static,
) -> Result<(), String> {
    let output_dir = state.library_roots.resolve(&task.output_dir)?;
    // ワーカースレッドはTokio外の同期スレッドでDBに直接アクセスできない
    // ため、除外URLはここ(非同期コンテキスト)で事前に読み込んで
    // `Command::RunTask`に渡す。
    let excluded = excluded_urls::all_urls(&state.db, &user_id)
        .await
        .map_err(|e| format!("除外URL一覧の取得に失敗しました: {e}"))?;
    let (run_url, skip_known_listing, use_page_cache) = match &kind {
        RunKind::Full => (task.url.clone(), task.skip_known_listing, task.use_page_cache),
        // 単体作品のURLなので、一覧巡回向けの最適化は無関係。
        RunKind::RetryItem { url } => (url.clone(), false, false),
    };
    let (events_tx, mut events_rx) = mpsc::unbounded_channel::<DownloadEvent>();
    state.cmd_tx.send(Command::RunTask {
        url: run_url,
        output_dir,
        force: task.force,
        skip_known_listing,
        use_page_cache,
        excluded_urls: excluded,
        cancel,
        events: events_tx,
    });

    let runtime = state.task_runtime.clone();
    let pool = state.db.clone();
    let state = state.clone();
    runtime.start_progress(&task.id);

    tokio::spawn(async move {
        let mut succeeded = 0u32;
        let mut skipped = 0u32;
        let mut failed = 0u32;
        let mut unavailable = 0u32;
        let mut cancelled = false;
        let mut run_error: Option<String> = None;
        let mut failed_items = Vec::new();
        let mut unavailable_items = Vec::new();
        // デブリッドサービスが未設定の旨は、1回の実行につき1度だけ伝える。
        let mut debrid_warned = false;
        while let Some(event) = events_rx.recv().await {
            match &event {
                DownloadEvent::ItemSucceeded { .. } => succeeded += 1,
                DownloadEvent::ItemSkipped { .. }
                | DownloadEvent::ItemExcluded { .. }
                | DownloadEvent::ItemNothingToDownload { .. } => skipped += 1,
                DownloadEvent::ItemUnavailable { title, url, reason, .. } => {
                    unavailable += 1;
                    unavailable_items.push(UnavailableTaskItem {
                        url: url.clone(),
                        title: title.clone(),
                        reason: reason.clone(),
                    });
                }
                DownloadEvent::ItemFailed {
                    title,
                    url,
                    error,
                    not_found,
                } => {
                    failed += 1;
                    failed_items.push(FailedTaskItem {
                        url: url.clone(),
                        title: title.clone(),
                        error: error.clone(),
                        not_found: *not_found,
                    });
                }
                DownloadEvent::Cancelled => cancelled = true,
                DownloadEvent::Error { message } => {
                    crate::logging::log(&format!("タスク「{}」の実行に失敗しました: {message}", task.name));
                    run_error = Some(message.clone());
                }
                _ => {}
            }
            if let DownloadEvent::BytesProgress { bytes } = &event {
                runtime.record_bytes(&user_id, *bytes);
            }
            apply_progress_event(&runtime, &task.id, &event);
            // 保存した(または保存済みだった)作品の外部リンクを、デブリッドサービス経由の
            // ダウンロード待ちに追加する。本体がまだ無く、外部リンクのために本文だけの
            // 作品を仮に保存した取得待ちの作品も含む。ダウンロード自体はバックグラウンドで
            // 行い、タスクの完了は待たない。
            let note = match &event {
                DownloadEvent::ItemSucceeded { title, path }
                | DownloadEvent::ItemSkipped { title, path }
                | DownloadEvent::ItemUnavailable {
                    title,
                    path: Some(path),
                    ..
                } if task.download_external_links => {
                    enqueue_external_links(&state, path, title, &mut debrid_warned).await
                }
                _ => None,
            };
            let is_done = matches!(
                event,
                DownloadEvent::Done | DownloadEvent::Cancelled | DownloadEvent::Error { .. }
            );
            on_event(event);
            if let Some(message) = note {
                let note = DownloadEvent::Note { message };
                apply_progress_event(&runtime, &task.id, &note);
                on_event(note);
            }
            if is_done {
                break;
            }
        }
        if let RunKind::RetryItem { url } = kind {
            let outcome = if let Some(item) = failed_items.into_iter().next() {
                RetryOutcome::Failed(item)
            } else if let Some(item) = unavailable_items.into_iter().next() {
                RetryOutcome::Unavailable(item)
            } else if succeeded > 0 {
                RetryOutcome::Succeeded
            } else if skipped > 0 {
                RetryOutcome::Skipped
            } else {
                RetryOutcome::Unknown
            };
            if let Err(e) = tasks::record_retry_result(&pool, &user_id, &task.id, &url, outcome).await {
                crate::logging::log(&format!("警告: 失敗項目の再実行結果の記録に失敗しました: {e}"));
            }
            runtime.clear_progress(&task.id);
            runtime.finish(&task.id);
            return;
        }
        // 一覧の取得などタスク全体が失敗した場合は、0件成功と見分けがつくよう
        // 失敗として記録する(一覧の`hasFailures`は`failed`の件数を見るため1とする)。
        let (summary, counts) = match &run_error {
            Some(message) => (
                format!("失敗: {message}"),
                TaskResultCounts {
                    succeeded,
                    failed: failed.max(1),
                    skipped,
                    unavailable,
                },
            ),
            None => (
                format!(
                    "{}{}",
                    tasks::result_summary(succeeded.into(), skipped.into(), unavailable.into(), failed.into()),
                    if cancelled { "(中断)" } else { "" }
                ),
                TaskResultCounts {
                    succeeded,
                    failed,
                    skipped,
                    unavailable,
                },
            ),
        };
        if let Err(e) = tasks::record_result(
            &pool,
            &user_id,
            &task.id,
            &summary,
            counts,
            &failed_items,
            &unavailable_items,
        )
        .await
        {
            crate::logging::log(&format!("警告: タスク実行結果の記録に失敗しました: {e}"));
        }
        // ブラウザがリロード後にポーリングで見つけられるのは実行中の間だけで
        // よい(完了後は一覧の`lastRunAt`/`lastResult`を見ればよい)ので、
        // ここで消しておく。
        runtime.clear_progress(&task.id);
        runtime.finish(&task.id);
    });

    Ok(())
}

/// [`DownloadEvent`] 1件ぶんを、リロード後の復元用スナップショット
/// ([`TaskProgress`])へ反映する。フロントエンドの `taskManager.ts` が
/// 通常のNDJSON配信を受けて更新するロジックと同じ内容を、サーバー側にも
/// 保持しているだけ。
fn apply_progress_event(runtime: &TaskRuntime, id: &str, event: &DownloadEvent) {
    runtime.update_progress(id, |p| match event {
        DownloadEvent::Started => {
            p.queued = false;
            p.started_at = crate::task_runtime::now_unix();
        }
        DownloadEvent::Message { message } => p.status = message.clone(),
        DownloadEvent::SearchTotal { total } => {
            p.search_current = Some(0);
            p.search_total = Some(*total);
        }
        DownloadEvent::SearchProgress { delta } => {
            p.search_current = Some(p.search_current.unwrap_or(0) + delta);
        }
        DownloadEvent::ItemsTotal { total } => {
            p.search_current = None;
            p.search_total = None;
            p.item_current = Some(0);
            p.item_total = Some(*total);
        }
        DownloadEvent::Total { total } => {
            p.page_current = Some(0);
            p.page_total = Some(*total);
        }
        DownloadEvent::Progress { delta } => {
            p.page_current = Some(p.page_current.unwrap_or(0) + delta);
        }
        DownloadEvent::BytesProgress { bytes } => {
            p.bytes_total += bytes;
        }
        DownloadEvent::ItemSucceeded { title, .. } => {
            p.succeeded += 1;
            push_log(p, format!("完了: {title}"))
        }
        DownloadEvent::ItemSkipped { title, .. } => {
            p.skipped += 1;
            push_log(p, format!("スキップ(既存): {title}"))
        }
        DownloadEvent::ItemExcluded { title, .. } => {
            p.skipped += 1;
            push_log(p, format!("スキップ(除外設定・削除済み): {title}"))
        }
        DownloadEvent::ItemNothingToDownload { title, reason, .. } => {
            p.skipped += 1;
            push_log(p, format!("スキップ({reason}): {title}"))
        }
        DownloadEvent::ItemUnavailable { title, reason, .. } => {
            p.unavailable += 1;
            push_log(p, format!("取得待ち: {title}: {reason}"))
        }
        DownloadEvent::ItemFailed { title, error, .. } => {
            p.failed += 1;
            push_log(p, format!("失敗: {title}: {error}"))
        }
        DownloadEvent::Note { message } => push_note(p, message.clone()),
        DownloadEvent::Done => p.status = "完了しました".to_string(),
        DownloadEvent::Cancelled => p.status = "中断しました".to_string(),
        DownloadEvent::Error { message } => p.status = format!("失敗しました: {message}"),
    });
}

/// 作品`work_path`の外部リンクをダウンロード待ちに追加し、進捗ログに出す1行を返す
/// (何も追加しなかった場合は`None`)。以前に試したリンクは繰り返さない。
async fn enqueue_external_links(
    state: &AppState,
    work_path: &str,
    title: &str,
    debrid_warned: &mut bool,
) -> Option<String> {
    let path = std::path::PathBuf::from(work_path);
    let links = {
        let path = path.clone();
        tokio::task::spawn_blocking(move || fetchtrove::library::external_links(&path))
            .await
            .ok()?
            .ok()?
    };
    let mut queued = 0;
    for link in &links {
        match external_downloads::enqueue(state, &path, link, true).await {
            Ok(EnqueueOutcome::Queued) => queued += 1,
            Ok(_) => {}
            Err(e @ EnqueueError::NotConfigured) => {
                if *debrid_warned {
                    return None;
                }
                *debrid_warned = true;
                return Some(format!("外部リンクをダウンロードできません: {e}"));
            }
            Err(e) => return Some(format!("外部リンクのダウンロードを開始できません: {title}: {e}")),
        }
    }
    (queued > 0).then(|| format!("外部リンク{queued}件をダウンロード待ちに追加: {title}"))
}

/// 作品の処理件数に数えない、補足の1行を進捗ログに足す。
fn push_note(p: &mut TaskProgress, line: String) {
    p.log.push(line);
    if p.log.len() > MAX_PROGRESS_LOG_LINES {
        p.log.remove(0);
    }
}

fn push_log(p: &mut TaskProgress, line: String) {
    if let Some(current) = p.item_current {
        p.item_current = Some(current + 1);
    }
    p.page_current = None;
    p.page_total = None;
    p.log.push(line);
    if p.log.len() > MAX_PROGRESS_LOG_LINES {
        p.log.remove(0);
    }
}
