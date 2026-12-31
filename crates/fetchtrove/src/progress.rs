//! [`crate::reporter::ProgressReporter`] を [`indicatif`] のプログレスバーで
//! 描画する実装。ホストが行う収集処理からの進捗報告を実際にターミナルへ
//! 出力する役目を持つ。

use std::sync::{Arc, Mutex};

use indicatif::{ProgressBar, ProgressStyle};

use crate::reporter::ProgressReporter;

/// ダウンロード件数の進捗などに使うバースタイル(何件中何件、経過/残り時間つき)。
fn bar_style() -> ProgressStyle {
    ProgressStyle::with_template("{msg} [{elapsed_precise}] [{wide_bar:.cyan/blue}] {pos}/{len} (ETA {eta})")
        .expect("progress bar template is valid")
        .progress_chars("#>-")
}

/// バーの内側で `ProgressBar` を差し替えられるようにするラッパー。
///
/// `set_total` が呼ばれるたびに新しいフェーズが始まったとみなし、
/// バーを作り直す(件数が変わっても表示が壊れないようにするため)。
///
/// `Clone` は内部の `Arc<Mutex<ProgressBar>>` を共有する安価なハンドルの複製で、
/// 複製同士で同じバーの状態を参照する。
#[derive(Clone)]
pub struct IndicatifProgress {
    bar: Arc<Mutex<ProgressBar>>,
}

impl Default for IndicatifProgress {
    fn default() -> Self {
        Self::new()
    }
}

impl IndicatifProgress {
    pub fn new() -> Self {
        let bar = ProgressBar::new(0);
        bar.set_style(bar_style());
        Self {
            bar: Arc::new(Mutex::new(bar)),
        }
    }

    /// 全処理完了後にバーを消し、後続の出力と重ならないようにする。
    pub fn finish_and_clear(&self) {
        self.bar.lock().unwrap().finish_and_clear();
    }

    /// バーを表示したまま、その直前に1行出力する(バー自体の描画を
    /// 崩さずに進捗メッセージを残したい場合に使う)。
    pub fn println(&self, message: impl AsRef<str>) {
        self.bar.lock().unwrap().println(message.as_ref());
    }
}

impl ProgressReporter for IndicatifProgress {
    fn set_message(&self, message: &str) {
        self.bar.lock().unwrap().set_message(message.to_string());
    }

    fn set_total(&self, total: u64) {
        let bar = self.bar.lock().unwrap();
        bar.set_length(total);
        bar.set_position(0);
    }

    fn inc(&self, delta: u64) {
        self.bar.lock().unwrap().inc(delta);
    }

    // CLI版は件数ベースの進捗バーのみを表示しており、バイト単位の速度表示は
    // 今のところ持たない(fetchtrove-web側のNDJSON進捗表示でのみ使う)。
    fn report_bytes(&self, _bytes: u64) {}
}
