//! ダウンロード中の一時ファイル(ページ画像・動画・書き出し途中のcbz/作品フォルダ)を
//! 置く作業フォルダ。
//!
//! 一時ファイルを出力先のあちこち(出力先直下や作品の保存先フォルダ)に作ると、
//! 異常終了などで後片付けされなかったものが散らばって残ってしまう。そこで
//! 出力先直下の隠しフォルダ([`STAGING_DIR_NAME`])の下に、プロセス(=
//! [`StagingDir`])ごとの作業フォルダを作ってそこへまとめる。出力先と同じ
//! ファイルシステム内なので、書き出し時は数GBの動画もコピーせず移動で済む。
//!
//! 作業フォルダには持ち主が生きている間ずっとロックを掛けたロックファイルを
//! 置く。新しく作るときに、ロックを取れる(=持ち主のプロセスが既に終わった)
//! 他の作業フォルダを削除することで、異常終了で残った一時ファイルを片付ける。

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 出力先直下に作る、作業フォルダをまとめる隠しフォルダ(`.`始まりなので
/// ライブラリの走査には拾われない)。
pub const STAGING_DIR_NAME: &str = ".comic-scraper-tmp";

/// 作業フォルダ内のロックファイル名。
const LOCK_FILE_NAME: &str = ".lock";

/// 作られた直後(ロックを掛ける前)の作業フォルダを、他のプロセスが残骸と
/// 取り違えて消さないよう、更新からこれだけ経っていないものは片付けない。
const SWEEP_GRACE: Duration = Duration::from_secs(60);

/// 1つのプロセス(またはダウンローダー)専用の作業フォルダ。破棄時に中身ごと
/// 削除する。
#[derive(Debug)]
pub struct StagingDir {
    path: PathBuf,
    /// 生きている間ロックを掛け続けるロックファイル(閉じるとロックが外れる)。
    _lock: File,
}

impl StagingDir {
    /// `output_dir`の下に作業フォルダを作る。その前に、持ち主のプロセスが既に
    /// 終わっている作業フォルダ(異常終了で残ったもの)を削除する。
    pub fn create_in(output_dir: &Path) -> std::io::Result<Self> {
        let root = output_dir.join(STAGING_DIR_NAME);
        std::fs::create_dir_all(&root)?;
        sweep_stale(&root);

        let path = create_unique_dir(&root)?;
        let lock = File::create_new(path.join(LOCK_FILE_NAME)).and_then(|lock| {
            lock.lock()?;
            Ok(lock)
        });
        match lock {
            Ok(lock) => Ok(Self { path, _lock: lock }),
            Err(e) => {
                let _ = std::fs::remove_dir_all(&path);
                Err(e)
            }
        }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for StagingDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
        // 他の作業フォルダが無ければ、まとめ用の隠しフォルダも消す(空でなければ失敗する)。
        if let Some(root) = self.path.parent() {
            let _ = std::fs::remove_dir(root);
        }
    }
}

/// `root`の下に、この呼び出し専用の作業フォルダを作る。
fn create_unique_dir(root: &Path) -> std::io::Result<PathBuf> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let pid = std::process::id();
    for n in 0u32.. {
        let path = root.join(format!("{pid}-{nanos}-{n}"));
        match std::fs::create_dir(&path) {
            Ok(()) => return Ok(path),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            // 他の作業フォルダの破棄で、空になったまとめ用のフォルダが消された。
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => std::fs::create_dir_all(root)?,
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

/// `root`の下の、持ち主のプロセスが既に終わっている作業フォルダを削除する。
/// 片付けは後回しにしても困らないため、失敗は無視する。
fn sweep_stale(root: &Path) {
    let Ok(entries) = std::fs::read_dir(root) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if is_stale(&path) {
            let _ = std::fs::remove_dir_all(&path);
        }
    }
}

/// `dir`が、持ち主のプロセスが既に終わっている作業フォルダか。
fn is_stale(dir: &Path) -> bool {
    let recently_modified = std::fs::metadata(dir)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|modified| modified.elapsed().ok())
        .is_none_or(|elapsed| elapsed < SWEEP_GRACE);
    if recently_modified {
        return false;
    }
    match File::open(dir.join(LOCK_FILE_NAME)) {
        // ロックを取れたら持ち主はもういない(取ったロックはすぐ閉じて外す)。
        Ok(lock) => lock.try_lock().is_ok(),
        // ロックファイルが無いのは、作った直後に異常終了したもの。
        Err(e) => e.kind() == std::io::ErrorKind::NotFound,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("fetchtrove-test-staging-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    /// `dir`の更新日時を、片付けの猶予より前にずらす。
    fn age(dir: &Path) {
        let past = SystemTime::now() - SWEEP_GRACE * 2;
        crate::cbz::set_dir_modified(dir, past).unwrap();
    }

    #[test]
    fn creates_a_private_dir_and_removes_it_on_drop() {
        let output = temp_dir("drop");
        let staging = StagingDir::create_in(&output).unwrap();
        let path = staging.path().to_path_buf();
        assert!(path.starts_with(output.join(STAGING_DIR_NAME)));
        std::fs::write(path.join("page.tmp"), b"x").unwrap();
        drop(staging);
        assert!(!path.exists());
        assert!(!output.join(STAGING_DIR_NAME).exists());
        std::fs::remove_dir_all(&output).unwrap();
    }

    #[test]
    fn sweeps_dirs_left_by_dead_processes_but_keeps_live_ones() {
        let output = temp_dir("sweep");
        let root = output.join(STAGING_DIR_NAME);

        // 異常終了で残った作業フォルダ(ロックファイルはあるがロックされていない)。
        let dead = root.join("dead");
        std::fs::create_dir_all(&dead).unwrap();
        File::create(dead.join(LOCK_FILE_NAME)).unwrap();
        std::fs::write(dead.join("video.mp4"), b"x").unwrap();
        age(&dead);
        // ロックファイルを作る前に落ちたもの。
        let no_lock = root.join("no-lock");
        std::fs::create_dir_all(&no_lock).unwrap();
        age(&no_lock);
        // 作られた直後(まだロックが無い)のもの。
        let fresh = root.join("fresh");
        std::fs::create_dir_all(&fresh).unwrap();
        // 生きているプロセスのもの。
        let live = StagingDir::create_in(&output).unwrap();
        age(live.path());

        let _new = StagingDir::create_in(&output).unwrap();
        assert!(!dead.exists());
        assert!(!no_lock.exists());
        assert!(fresh.exists());
        assert!(live.path().exists());

        drop(live);
        drop(_new);
        std::fs::remove_dir_all(&output).unwrap();
    }
}
