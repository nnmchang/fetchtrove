//! 出力先フォルダ(`output_dir`)ごとに`BatchDownloader`を1つだけ保持し、
//! ワーカースレッドプール([`crate::worker`])上の複数の実行から使い回す。
//!
//! ワーカースレッドは複数本あり、スケジューラの自動実行・手動の「今すぐ
//! 実行」・「複数選択したタスクをまとめて実行」はいずれも同じコマンド
//! キューに投入されるため、同じ`output_dir`へ向かう`RunTask`が複数の
//! ワーカースレッドで同時に処理されることがある。以前は`RunTask`ごとに
//! 毎回`BatchDownloader::try_new`していたため、それぞれが「起動時点の
//! ダウンロード済み一覧」しか見えない独立したインスタンスになり、同じ
//! 作品URLを複数の実行が同時に「まだダウンロードしていない」と判定して
//! 二重にダウンロードしてしまうことがあった(チェックしてから書き込む
//! までの間に競合するTOCTOU。SQLite自体はWALモード+busy_timeoutで書き
//! 込みの競合はさばけるが、「ダウンロードすべきかどうか」の判定に使う
//! メモリ上の履歴キャッシュが実行ごとに分かれていたのが根本原因)。
//!
//! `output_dir`単位でインスタンスを共有し、その`Mutex`を介して履歴を
//! 確認・記録することで、同じフォルダへ向かう複数の実行が互いの最新状態を
//! 見られるようにする。ロックを握るのは確認・記録の間だけで、通信の間は
//! 外す(同じURLの同時ダウンロードの防ぎ方は`fetchtrove::download::download_shared`参照)。
//!
//! `BatchDownloader`の作成(`try_new`)はダウンロード履歴の読み込みに加えて
//! 出力先フォルダ全体を走査するため、作品数が多いと時間がかかる。そのため
//! 作成中に持つロックはフォルダ単位にしてあり(レジストリ全体のロックは
//! 表を引く一瞬しか持たない)、あるフォルダの作成中でも別のフォルダへ
//! 向かう実行は待たされない。サーバー起動直後には、タスクの出力先を
//! バックグラウンドで先に作っておく([`DownloaderRegistry::warm_up`])。
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Instant;

use fetchtrove::download::{BatchDownloader, LoadStep};
use serde::Serialize;
use utoipa::ToSchema;

pub type SharedDownloader = Arc<Mutex<BatchDownloader>>;

/// 1つの出力先フォルダの枠。作成が終わるまでは`None`で、作成中はこの
/// `Mutex`をロックしたままにすることで、同じフォルダへ向かう後続の呼び出しを
/// 作成完了まで待たせる(二重に作成しない)。
type Slot = Arc<Mutex<Option<SharedDownloader>>>;

/// 出力先フォルダの読み込み(`BatchDownloader`の作成)の状態。稼働状況画面で
/// 「読み込みが終わってスクレイピングを始められるか」を見せるためのもの。
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub enum LibraryLoadState {
    /// 起動時の事前読み込みの順番待ち。
    Waiting,
    Loading,
    Ready,
    /// 失敗した。次にそのフォルダへ向かうタスクの実行時に作り直す。
    Failed,
    /// まだ読み込んでいない(起動後に追加されたタスクの出力先など)。
    /// 最初にそのフォルダへ向かうタスクの実行時に読み込む。
    NotLoaded,
}

#[derive(Debug, Clone, Serialize, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct LibraryLoad {
    pub state: LibraryLoadState,
    /// 読み込み中の段階(`Loading`の間のみ)。
    pub step: Option<String>,
    /// 読み込みを始めた時刻(unix秒)。
    pub started_at: Option<u64>,
    /// 読み込みにかかった秒数(`Ready`のみ)。
    pub duration_secs: Option<f64>,
    /// 失敗の理由(`Failed`のみ)。
    pub error: Option<String>,
}

impl LibraryLoad {
    fn new(state: LibraryLoadState) -> Self {
        Self {
            state,
            step: None,
            started_at: None,
            duration_secs: None,
            error: None,
        }
    }
}

fn step_label(step: LoadStep) -> &'static str {
    match step {
        LoadStep::OpenHistory => "ダウンロード履歴を読み込み中",
        LoadStep::ReadLibraryIndex => "ライブラリの索引を読み込み中",
        LoadStep::ScanFiles => "ファイル一覧を走査中",
    }
}

#[derive(Default)]
pub struct DownloaderRegistry {
    inner: Mutex<HashMap<PathBuf, Slot>>,
    /// フォルダごとの読み込みの状態。一度も読み込もうとしていないフォルダは
    /// 含まない([`Self::load_status`]は`NotLoaded`を返す)。
    loads: Mutex<HashMap<PathBuf, LibraryLoad>>,
}

impl DownloaderRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    fn slot(&self, output_dir: &Path) -> Slot {
        let mut map = self.inner.lock().expect("DownloaderRegistryのMutexが破損しています");
        Arc::clone(map.entry(output_dir.to_path_buf()).or_default())
    }

    /// `output_dir`向けの共有`BatchDownloader`が作成済みで、[`Self::get_or_create`]が
    /// 待たずに返せるかどうか。未作成のほか、別の呼び出しが作成中の場合も`false`。
    pub fn is_ready(&self, output_dir: &Path) -> bool {
        let Some(slot) = self
            .inner
            .lock()
            .expect("DownloaderRegistryのMutexが破損しています")
            .get(output_dir)
            .cloned()
        else {
            return false;
        };
        slot.try_lock().is_ok_and(|downloader| downloader.is_some())
    }

    /// `output_dir`向けの共有`BatchDownloader`を返す。既に他の実行が
    /// 同じフォルダを使っていればそれをそのまま返し、無ければ新規に
    /// 作成してレジストリに登録する。別の呼び出しが同じフォルダを作成中なら、
    /// それが終わるのを待ってから同じインスタンスを返す。
    ///
    /// 一度作成したインスタンスはプロセスが動いている間ずっと保持し続ける
    /// (実務上、同時に扱う出力先フォルダの数はごく少数なので、SQLite
    /// 接続やTokioランタイムを都度破棄/再構築するコストを避ける方を選んで
    /// いる)。作成に失敗した場合は何も登録せず、次の呼び出しで作り直す。
    pub fn get_or_create(&self, output_dir: &Path) -> anyhow::Result<SharedDownloader> {
        let slot = self.slot(output_dir);
        let mut guard = slot.lock().expect("DownloaderRegistryのMutexが破損しています");
        if let Some(existing) = guard.as_ref() {
            return Ok(Arc::clone(existing));
        }
        let started = Instant::now();
        let mut load = LibraryLoad::new(LibraryLoadState::Loading);
        load.started_at = Some(crate::task_runtime::now_unix());
        self.set_load(output_dir, load.clone());
        let on_step = |step: LoadStep| {
            let mut load = load.clone();
            load.step = Some(step_label(step).to_string());
            self.set_load(output_dir, load);
        };
        match BatchDownloader::try_new_with_progress(output_dir.to_path_buf(), &on_step) {
            Ok(downloader) => {
                let downloader = Arc::new(Mutex::new(downloader));
                *guard = Some(Arc::clone(&downloader));
                let mut ready = LibraryLoad::new(LibraryLoadState::Ready);
                ready.started_at = load.started_at;
                ready.duration_secs = Some(started.elapsed().as_secs_f64());
                self.set_load(output_dir, ready);
                Ok(downloader)
            }
            Err(e) => {
                let mut failed = LibraryLoad::new(LibraryLoadState::Failed);
                failed.error = Some(format!("{e:#}"));
                self.set_load(output_dir, failed);
                Err(e)
            }
        }
    }

    /// 起動してから使った(使おうとした)出力先。
    pub fn output_dirs(&self) -> Vec<PathBuf> {
        let map = self.inner.lock().expect("DownloaderRegistryのMutexが破損しています");
        map.keys().cloned().collect()
    }

    /// 作成済みの共有`BatchDownloader`。未作成のものを作ると、出力先フォルダ全体の走査を
    /// 待つことになるため、作成中のものも含めない。
    pub fn loaded(&self) -> Vec<SharedDownloader> {
        let slots: Vec<(PathBuf, Slot)> = {
            let map = self.inner.lock().expect("DownloaderRegistryのMutexが破損しています");
            map.iter().map(|(dir, slot)| (dir.clone(), Arc::clone(slot))).collect()
        };
        slots
            .into_iter()
            .filter(|(dir, _)| self.load_status(dir).state == LibraryLoadState::Ready)
            .filter_map(|(_, slot)| {
                slot.lock()
                    .expect("DownloaderRegistryのMutexが破損しています")
                    .as_ref()
                    .map(Arc::clone)
            })
            .collect()
    }

    fn set_load(&self, output_dir: &Path, load: LibraryLoad) {
        self.loads
            .lock()
            .expect("DownloaderRegistryのMutexが破損しています")
            .insert(output_dir.to_path_buf(), load);
    }

    /// `output_dir`の読み込みの状態。
    pub fn load_status(&self, output_dir: &Path) -> LibraryLoad {
        self.loads
            .lock()
            .expect("DownloaderRegistryのMutexが破損しています")
            .get(output_dir)
            .cloned()
            .unwrap_or_else(|| LibraryLoad::new(LibraryLoadState::NotLoaded))
    }

    /// `output_dirs`それぞれの共有`BatchDownloader`を先に作っておく。サーバー
    /// 起動直後の最初のタスク実行が、出力先フォルダの走査を待たされないように
    /// するためのもの。時間がかかるので、ブロッキング用のスレッドから呼ぶこと。
    ///
    /// まだ存在しないフォルダは飛ばす(作成は実際にタスクを実行する時に任せ、
    /// ウォームアップのためだけにフォルダを作らない)。失敗してもタスクの
    /// 実行時に改めて作成を試みるので、ログに残すだけにする。
    pub fn warm_up(&self, output_dirs: impl IntoIterator<Item = PathBuf>) {
        let dirs: Vec<PathBuf> = output_dirs.into_iter().filter(|dir| dir.is_dir()).collect();
        // 順番待ちのフォルダも稼働状況画面に出せるよう、先にまとめて登録する
        // (既にタスクの実行で読み込み始めたものはそのままにする)。
        {
            let mut loads = self.loads.lock().expect("DownloaderRegistryのMutexが破損しています");
            for dir in &dirs {
                loads
                    .entry(dir.clone())
                    .or_insert_with(|| LibraryLoad::new(LibraryLoadState::Waiting));
            }
        }
        for dir in dirs {
            let started = Instant::now();
            match self.get_or_create(&dir) {
                Ok(_) => crate::logging::log(&format!(
                    "ライブラリを読み込みました: {} ({:.1}秒)",
                    dir.display(),
                    started.elapsed().as_secs_f64()
                )),
                Err(e) => crate::logging::log(&format!(
                    "警告: ライブラリの事前読み込みに失敗しました ({}): {e}",
                    dir.display()
                )),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_output_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-registry-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn get_or_create_shares_one_instance_per_folder_and_marks_it_ready() {
        let dir = temp_output_dir("shared");
        let registry = DownloaderRegistry::new();
        assert!(!registry.is_ready(&dir));

        let first = registry.get_or_create(&dir).unwrap();
        assert!(registry.is_ready(&dir));
        let second = registry.get_or_create(&dir).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        let loaded = registry.loaded();
        assert!(loaded.len() == 1 && Arc::ptr_eq(&loaded[0], &first));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn warm_up_creates_existing_folders_and_skips_missing_ones() {
        let dir = temp_output_dir("warm-up");
        let missing = dir.join("missing");
        let registry = DownloaderRegistry::new();
        assert!(registry.loaded().is_empty());

        registry.warm_up([dir.clone(), missing.clone()]);

        assert!(registry.is_ready(&dir));
        assert!(!registry.is_ready(&missing));
        assert!(!missing.exists(), "存在しないフォルダは作らない");

        let ready = registry.load_status(&dir);
        assert_eq!(ready.state, LibraryLoadState::Ready);
        assert!(ready.duration_secs.is_some());
        assert_eq!(registry.load_status(&missing).state, LibraryLoadState::NotLoaded);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
