//! 外部ツール(yt-dlp・ffmpeg)の自動導入ジョブの実行時状態と、バージョン
//! 確認結果のキャッシュ。[`crate::library_rescan::LibraryRescanRuntime`]と
//! 同じくプロセス内メモリのみで保持する(導入処理自体もプロセスと一緒に
//! 終わるため、永続化する必要が無い)。
//!
//! 導入ジョブは同時に1つだけ実行する(yt-dlpとffmpegを並行して入れる必要は
//! 無く、同じ`tools/`フォルダへの書き込みを1本にしておく方が単純なため)。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::SystemTime;

use fetchtrove::tools::{self, Tool, ToolLocation};
use serde::Serialize;
use utoipa::ToSchema;

/// 直近の導入ジョブの状態。完了後も次のジョブで上書きされるまで残し、
/// ポーリング側が`running`を見て追跡をやめられるようにする。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct ToolJob {
    /// 対象ツールの識別子(`yt-dlp`/`ffmpeg`)。
    pub tool: String,
    /// 現在の工程(「ダウンロード中」など)。
    pub message: String,
    /// ダウンロード済みのバイト数。
    pub done_bytes: u64,
    /// 配布物全体のバイト数(分かる場合)。
    pub total_bytes: Option<u64>,
    pub running: bool,
    /// 失敗時のエラーメッセージ。
    pub error: Option<String>,
    /// 成功時、導入したバージョン。
    pub version: Option<String>,
}

/// バージョン確認結果のキャッシュの1件。実行ファイルの更新時刻・サイズが
/// 変わらない限り(=入れ替えられていない限り)使い回す。
struct CachedVersion {
    path: PathBuf,
    modified: Option<SystemTime>,
    len: u64,
    result: Result<String, String>,
}

pub struct ToolsRuntime {
    /// 自動導入先(データフォルダ直下の`tools/`)。
    dir: PathBuf,
    job: Mutex<Option<ToolJob>>,
    versions: Mutex<HashMap<Tool, CachedVersion>>,
}

impl ToolsRuntime {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            job: Mutex::new(None),
            versions: Mutex::new(HashMap::new()),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn job(&self) -> Option<ToolJob> {
        self.job.lock().expect("job mutex poisoned").clone()
    }

    /// ジョブの開始を試みる。他のジョブが実行中なら`false`。
    pub fn try_start(&self, tool: Tool) -> bool {
        let mut job = self.job.lock().expect("job mutex poisoned");
        if job.as_ref().is_some_and(|j| j.running) {
            return false;
        }
        *job = Some(ToolJob {
            tool: tool.id().to_string(),
            message: "開始しています".into(),
            done_bytes: 0,
            total_bytes: None,
            running: true,
            error: None,
            version: None,
        });
        true
    }

    pub fn is_running(&self) -> bool {
        self.job().is_some_and(|j| j.running)
    }

    /// 実行中のジョブの進捗を更新する。
    pub fn update(&self, progress: tools::InstallProgress) {
        let mut job = self.job.lock().expect("job mutex poisoned");
        let Some(job) = job.as_mut() else { return };
        match progress {
            tools::InstallProgress::Step(message) => job.message = message,
            tools::InstallProgress::Downloading { done, total } => {
                job.message = "ダウンロード中".into();
                job.done_bytes = done;
                job.total_bytes = total;
            }
        }
    }

    /// ジョブを終える(成功なら導入したバージョン、失敗ならエラー)。
    pub fn finish(&self, result: Result<String, String>) {
        let mut job = self.job.lock().expect("job mutex poisoned");
        let Some(job) = job.as_mut() else { return };
        job.running = false;
        match result {
            Ok(version) => {
                job.message = format!("{} を導入しました", version);
                job.version = Some(version);
            }
            Err(e) => {
                job.message = "失敗しました".into();
                job.error = Some(e);
            }
        }
    }

    /// `location`の実行ファイルのバージョン。実行ファイルが入れ替わっていなければ
    /// 前回の結果を返す(起動を伴うため、ブロッキングスレッドから呼ぶこと)。
    pub fn version(&self, tool: Tool, location: &ToolLocation) -> Result<String, String> {
        let metadata = std::fs::metadata(&location.path)
            .map_err(|e| format!("{}が見つかりません: {e}", location.path.display()))?;
        let modified = metadata.modified().ok();
        let len = metadata.len();
        if let Some(cached) = self.versions.lock().expect("versions mutex poisoned").get(&tool)
            && cached.path == location.path
            && cached.modified == modified
            && cached.len == len
        {
            return cached.result.clone();
        }
        let result = tools::version(&location.path, tool).map_err(|e| format!("{e:#}"));
        self.versions.lock().expect("versions mutex poisoned").insert(
            tool,
            CachedVersion {
                path: location.path.clone(),
                modified,
                len,
                result: result.clone(),
            },
        );
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_one_job_runs_at_a_time_and_the_last_result_is_kept() {
        let runtime = ToolsRuntime::new(std::env::temp_dir());
        assert!(runtime.job().is_none());
        assert!(runtime.try_start(Tool::YtDlp));
        assert!(!runtime.try_start(Tool::Ffmpeg), "実行中は次のジョブを始めない");

        runtime.update(tools::InstallProgress::Downloading {
            done: 10,
            total: Some(100),
        });
        let job = runtime.job().unwrap();
        assert_eq!((job.done_bytes, job.total_bytes), (10, Some(100)));

        runtime.finish(Err("ネットワークエラー".into()));
        let job = runtime.job().unwrap();
        assert!(!job.running);
        assert_eq!(job.error.as_deref(), Some("ネットワークエラー"));
        assert!(runtime.try_start(Tool::Ffmpeg), "終わったら次のジョブを始められる");
    }
}
