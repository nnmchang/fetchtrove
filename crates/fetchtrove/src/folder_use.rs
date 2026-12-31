//! 作品の書き出しと、その保存先を含むフォルダの改名が重ならないようにする。重なると、
//! 書き出し先が無くなったり、改名する前の場所が履歴に残ったりするため。

use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex, MutexGuard, PoisonError};

struct Uses {
    /// 作品を書き出しているフォルダ(同時に書き出している数だけ並ぶ)。
    writing: Vec<PathBuf>,
    renaming: Vec<PathBuf>,
}

static USES: Mutex<Uses> = Mutex::new(Uses {
    writing: Vec::new(),
    renaming: Vec::new(),
});
static RENAMED: Condvar = Condvar::new();

fn uses() -> MutexGuard<'static, Uses> {
    USES.lock().unwrap_or_else(PoisonError::into_inner)
}

fn remove(paths: &mut Vec<PathBuf>, path: &Path) {
    if let Some(i) = paths.iter().position(|p| p == path) {
        paths.swap_remove(i);
    }
}

/// 作品をフォルダへ書き出している間、持っておくもの。
pub(crate) struct Writing(PathBuf);

impl Writing {
    /// `dir`(まだ無くてもよい)へ書き出し始める。`dir`を含むフォルダの改名中なら、終わるまで
    /// 待つ。改名は最後に[`BatchDownloader`](crate::download::BatchDownloader)のロックを
    /// 取るので、そのロックを取ったまま呼ぶと止まる。
    pub(crate) fn begin(dir: &Path) -> Self {
        let dir = canonical(dir);
        let mut uses = RENAMED
            .wait_while(uses(), |uses| {
                uses.renaming.iter().any(|folder| dir.starts_with(folder))
            })
            .unwrap_or_else(PoisonError::into_inner);
        uses.writing.push(dir.clone());
        Self(dir)
    }
}

impl Drop for Writing {
    fn drop(&mut self) {
        remove(&mut uses().writing, &self.0);
    }
}

/// フォルダを改名し、紐づく記録を直し終えるまで、持っておくもの。
pub struct Renaming(PathBuf);

impl Renaming {
    /// `folder`の改名を始める。中へ作品を書き出している間は`None`。
    pub fn begin(folder: &Path) -> Option<Self> {
        let folder = canonical(folder);
        let mut uses = uses();
        if uses.writing.iter().any(|dir| dir.starts_with(&folder)) {
            return None;
        }
        uses.renaming.push(folder.clone());
        Some(Self(folder))
    }
}

impl Drop for Renaming {
    fn drop(&mut self) {
        remove(&mut uses().renaming, &self.0);
        RENAMED.notify_all();
    }
}

/// 正規化したパス。まだ無い部分はそのまま残す。
fn canonical(path: &Path) -> PathBuf {
    let absolute = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    absolute
        .ancestors()
        .find_map(|dir| {
            let rest = absolute.strip_prefix(dir).ok()?;
            Some(std::fs::canonicalize(dir).ok()?.join(rest))
        })
        .unwrap_or(absolute)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn a_folder_being_written_to_is_not_renamed() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("F");
        let writing = Writing::begin(&folder.join("作者"));
        assert!(Renaming::begin(&folder).is_none());
        // 名前が同じ文字で始まるだけのフォルダは関係ない。
        assert!(Renaming::begin(&root.path().join("F2")).is_some());
        drop(writing);
        assert!(Renaming::begin(&folder).is_some());
    }

    #[test]
    fn writing_waits_for_the_rename() {
        let root = tempfile::tempdir().unwrap();
        let folder = root.path().join("F");
        let renaming = Renaming::begin(&folder).unwrap();
        drop(Writing::begin(&root.path().join("G")));
        let (tx, rx) = channel();
        let writer = std::thread::spawn(move || {
            let _writing = Writing::begin(&folder);
            tx.send(()).unwrap();
        });
        assert!(rx.recv_timeout(Duration::from_millis(100)).is_err());
        drop(renaming);
        rx.recv_timeout(Duration::from_secs(10)).unwrap();
        writer.join().unwrap();
    }
}
