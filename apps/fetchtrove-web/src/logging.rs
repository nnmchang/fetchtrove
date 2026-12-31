//! 全ログはこのモジュール経由で、コンソール(標準エラー出力)と
//! ファイル(`fetchtrove-web.log`、永続データディレクトリ内。
//! `FETCHTROVE_DATA_DIR`参照)の両方に出す。コンソール側はその場で
//! 動作を確認するため、ファイル側は後から履歴を追えるようにするため。

use std::fs::File;
use std::io::Write;
use std::path::Path;
use std::sync::Mutex;

use time::OffsetDateTime;

static LOG_FILE: Mutex<Option<File>> = Mutex::new(None);

/// 起動直後、他のどのスレッド/タスクがログを出す前に一度だけ呼ぶ。
/// ファイルを開けなくても(権限不足等)致命的にはせず、以降のログは
/// コンソールへの出力だけになる。
pub fn init(data_dir: &Path) {
    // ログにはURLなどが残るため、所有者だけが読めるようにする(`secure_fs`参照)。
    let file = crate::secure_fs::open_private_append(&data_dir.join("fetchtrove-web.log")).ok();
    *LOG_FILE.lock().expect("log file mutex poisoned") = file;
}

pub fn log(line: &str) {
    let formatted = format!("[{}] {line}", OffsetDateTime::now_utc());
    eprintln!("{formatted}");
    let mut guard = LOG_FILE.lock().expect("log file mutex poisoned");
    if let Some(file) = guard.as_mut() {
        let _ = writeln!(file, "{formatted}");
    }
}
