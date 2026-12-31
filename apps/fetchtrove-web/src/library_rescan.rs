//! ライブラリ「一覧のDB更新(rescan)」の実行時状態(実行中ガード・進捗
//! スナップショット)。[`crate::task_runtime::TaskRuntime`]と同じ理由で
//! プロセス内メモリのみで保持する(DB非永続、サーバー再起動で消えるが
//! 実行中の走査自体もプロセスと一緒に終了するため実害はない)。
//!
//! `TaskRuntime`をそのまま使わないのは、あちらの[`crate::task_runtime::TaskProgress`]
//! がダウンロード専用のフィールド構成であることに加え、「完了したら
//! `None`(=DB永続の`tasks`テーブルの実行結果を見る)」という設計だから。
//! ライブラリ再走査にはDB永続の実行結果が無いため、ここでは完了後も
//! 次回実行で上書きされるまで最終状態(成功/失敗)を保持し、ポーリング側が
//! `done`フラグを見て追跡をやめられるようにしている。

use std::collections::{HashMap, HashSet};
use std::sync::Mutex;

use serde::Serialize;
use utoipa::ToSchema;

/// 直近の走査の進捗スナップショット。ディレクトリ単位で1件保持する。
#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryRescanProgress {
    pub status: String,
    pub current: u64,
    pub total: u64,
    /// 成功/失敗を問わず処理が終わっていれば`true`。ポーリング側はこれが
    /// `true`になった時点で追跡をやめてよい。
    pub done: bool,
    /// 失敗時のエラーメッセージ。成功時・実行中は`None`。
    pub error: Option<String>,
}

#[derive(Default)]
pub struct LibraryRescanRuntime {
    /// 実行中のディレクトリ(`resolve`済み絶対パス文字列)の集合。
    /// 同じフォルダへの二重実行を防ぐガード。
    running: Mutex<HashSet<String>>,
    /// ディレクトリごとの直近の進捗スナップショット。完了後も次回実行で
    /// 上書きされるまで残す。
    progress: Mutex<HashMap<String, LibraryRescanProgress>>,
}

impl LibraryRescanRuntime {
    pub fn new() -> Self {
        Self::default()
    }

    /// 実行開始を試みる。既に実行中なら`false`(呼び出し側は開始しない)。
    pub fn try_start(&self, key: &str) -> bool {
        self.running
            .lock()
            .expect("running mutex poisoned")
            .insert(key.to_string())
    }

    pub fn finish(&self, key: &str) {
        self.running.lock().expect("running mutex poisoned").remove(key);
    }

    pub fn start_progress(&self, key: &str) {
        self.progress.lock().expect("progress mutex poisoned").insert(
            key.to_string(),
            LibraryRescanProgress {
                status: "走査を開始しました".to_string(),
                current: 0,
                total: 0,
                done: false,
                error: None,
            },
        );
    }

    pub fn update_progress(&self, key: &str, f: impl FnOnce(&mut LibraryRescanProgress)) {
        if let Some(p) = self.progress.lock().expect("progress mutex poisoned").get_mut(key) {
            f(p);
        }
    }

    pub fn get_progress(&self, key: &str) -> Option<LibraryRescanProgress> {
        self.progress.lock().expect("progress mutex poisoned").get(key).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn try_start_rejects_double_start_and_finish_frees_the_slot() {
        let runtime = LibraryRescanRuntime::new();
        assert!(runtime.try_start("/lib"));
        assert!(!runtime.try_start("/lib"), "既に実行中なら二重に開始できない");

        runtime.finish("/lib");
        assert!(runtime.try_start("/lib"), "finish後は再度開始できる");
    }

    #[test]
    fn progress_survives_after_done_until_next_start() {
        let runtime = LibraryRescanRuntime::new();
        assert!(runtime.get_progress("/lib").is_none());

        runtime.start_progress("/lib");
        runtime.update_progress("/lib", |p| {
            p.current = 3;
            p.total = 10;
        });
        assert_eq!(runtime.get_progress("/lib").unwrap().current, 3);

        runtime.update_progress("/lib", |p| {
            p.done = true;
            p.current = 10;
            p.total = 10;
        });
        let snapshot = runtime.get_progress("/lib").unwrap();
        assert!(
            snapshot.done,
            "完了後もスナップショットが残ること(TaskRuntimeと異なる点)"
        );
        assert_eq!(snapshot.current, 10);

        runtime.start_progress("/lib");
        assert!(
            !runtime.get_progress("/lib").unwrap().done,
            "次回実行開始で上書きされること"
        );
    }
}
