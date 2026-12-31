//! 秘密を含みうるファイルを、所有者だけが読み書きできる状態(Unixの`0600`)にする。
//!
//! DB(`fetchtrove-web.db`とWAL/SHM)にはセッショントークンやプロキシのパスワード
//! などが、初回セットアップURLのファイルにはURLのトークンが入る。何もしないとumask次第で
//! `0644`(同じマシンの他ユーザーも読める)になるため、アプリが作るこれらのファイルは
//! 自分で権限を絞る。
//!
//! - ディレクトリは、**アプリが新規に作った場合だけ**`0700`にする。既存のディレクトリ
//!   (データディレクトリの既定は実行ファイルのディレクトリで、インストール先や、
//!   他のユーザーが使うディレクトリでありうる)の権限は変えない。
//! - 権限を変えられない環境(権限の無いファイルシステム等)でも、起動は止めず警告だけ出す。
//! - Windowsでは何もしない(ファイルの権限は親ディレクトリのACLを引き継ぐ)。

use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[cfg(unix)]
fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))
}

#[cfg(not(unix))]
fn set_mode(_path: &Path, _mode: u32) -> io::Result<()> {
    Ok(())
}

/// 新規作成時に`0600`になるようにした`OpenOptions`(Unix以外では何もしない)。
fn private_options() -> OpenOptions {
    // Unix以外では`mode`を設定しないため、`mut`が不要になる(Windowsでの警告を抑える)。
    #[cfg_attr(not(unix), allow(unused_mut))]
    let mut options = OpenOptions::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options
}

/// `path`が存在すれば、所有者だけが読み書きできるようにする(無ければ何もしない)。
pub fn restrict_to_owner(path: &Path) -> io::Result<()> {
    match set_mode(path, 0o600) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// 空のファイルを`0600`で作る。既にあれば、内容はそのままで権限だけ絞る。
pub fn create_private(path: &Path) -> io::Result<()> {
    private_options().write(true).create(true).truncate(false).open(path)?;
    restrict_to_owner(path)
}

/// `contents`を`0600`のファイルへ書く(既にあれば上書きし、権限も絞る)。
pub fn write_private(path: &Path, contents: impl AsRef<[u8]>) -> io::Result<()> {
    let mut file = private_options().write(true).create(true).truncate(true).open(path)?;
    file.write_all(contents.as_ref())?;
    restrict_to_owner(path)
}

/// 追記用に開く(無ければ`0600`で作り、既にあれば権限を絞る)。
pub fn open_private_append(path: &Path) -> io::Result<File> {
    let file = private_options().create(true).append(true).open(path)?;
    restrict_to_owner(path)?;
    Ok(file)
}

/// ディレクトリを作る。**この呼び出しで新規に作った末端のディレクトリだけ**`0700`にする
/// (既存のディレクトリの権限は変えない)。
pub fn create_private_dir_all(path: &Path) -> io::Result<()> {
    let existed = path.is_dir();
    std::fs::create_dir_all(path)?;
    if !existed {
        set_mode(path, 0o700)?;
    }
    Ok(())
}

/// SQLiteのDBファイルと、WAL/SHM(`-wal`/`-shm`)。
fn sqlite_files(db_path: &Path) -> [PathBuf; 3] {
    let with_suffix = |suffix: &str| {
        let mut name = db_path.as_os_str().to_owned();
        name.push(suffix);
        PathBuf::from(name)
    };
    [db_path.to_path_buf(), with_suffix("-wal"), with_suffix("-shm")]
}

/// SQLiteのDBファイルとWAL/SHMのうち、存在するものを所有者専用にする。失敗しても
/// 起動は止めず、警告を出す。WAL/SHMはSQLiteが必要になった時点で作るため、DBを開いた
/// 後にも呼ぶこと(新しく作られるWAL/SHMは、SQLiteがDBファイルの権限を引き継ぐ)。
pub fn restrict_sqlite_files(db_path: &Path) {
    for path in sqlite_files(db_path) {
        if let Err(e) = restrict_to_owner(&path) {
            crate::logging::log(&format!(
                "警告: {} の権限を所有者専用にできませんでした(他のユーザーが読める可能性があります): {e}",
                path.display()
            ));
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    /// 一意な一時ディレクトリ(破棄時に削除する)。
    struct TempDir(PathBuf);

    impl TempDir {
        fn new() -> Self {
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos();
            let dir = std::env::temp_dir().join(format!("fetchtrove-secure-fs-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }

        fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn mode(path: &Path) -> u32 {
        std::fs::metadata(path).unwrap().permissions().mode() & 0o777
    }

    fn make_world_readable(path: &Path) {
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
    }

    #[test]
    fn create_private_makes_a_new_file_owner_only_and_tightens_an_existing_one_keeping_its_content() {
        let dir = TempDir::new();
        let path = dir.path("a.db");
        create_private(&path).unwrap();
        assert_eq!(mode(&path), 0o600);

        std::fs::write(&path, b"data").unwrap();
        make_world_readable(&path);
        create_private(&path).unwrap();
        assert_eq!(mode(&path), 0o600, "既存のファイルも絞る");
        assert_eq!(std::fs::read(&path).unwrap(), b"data", "内容は消さない");
    }

    #[test]
    fn write_private_creates_owner_only_files_and_overwrites_and_tightens_existing_ones() {
        let dir = TempDir::new();
        let path = dir.path("INITIAL_SETUP_URL.txt");
        write_private(&path, "first").unwrap();
        assert_eq!(
            (mode(&path), std::fs::read_to_string(&path).unwrap()),
            (0o600, "first".to_string())
        );

        make_world_readable(&path);
        write_private(&path, "second").unwrap();
        assert_eq!(
            (mode(&path), std::fs::read_to_string(&path).unwrap()),
            (0o600, "second".to_string())
        );
    }

    #[test]
    fn open_private_append_appends_and_keeps_the_file_owner_only() {
        let dir = TempDir::new();
        let path = dir.path("x.log");
        std::fs::write(&path, "old\n").unwrap();
        make_world_readable(&path);

        let mut file = open_private_append(&path).unwrap();
        writeln!(file, "new").unwrap();
        assert_eq!(mode(&path), 0o600);
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "old\nnew\n");
    }

    #[test]
    fn only_a_directory_created_by_the_call_is_restricted() {
        let dir = TempDir::new();
        let created = dir.path("new-data-dir");
        create_private_dir_all(&created).unwrap();
        assert_eq!(mode(&created), 0o700);

        // 既存のディレクトリ(インストール先など)の権限は変えない。
        let existing = dir.path("existing");
        std::fs::create_dir(&existing).unwrap();
        std::fs::set_permissions(&existing, std::fs::Permissions::from_mode(0o755)).unwrap();
        create_private_dir_all(&existing).unwrap();
        assert_eq!(mode(&existing), 0o755);
    }

    #[test]
    fn restrict_sqlite_files_covers_the_db_and_its_wal_and_shm_and_skips_missing_ones() {
        let dir = TempDir::new();
        let db = dir.path("fetchtrove-web.db");
        for name in ["fetchtrove-web.db", "fetchtrove-web.db-wal"] {
            std::fs::write(dir.path(name), b"x").unwrap();
            make_world_readable(&dir.path(name));
        }
        // `-shm`は存在しない(WAL/SHMは必要になった時点でSQLiteが作る)。
        restrict_sqlite_files(&db);
        assert_eq!(mode(&db), 0o600);
        assert_eq!(mode(&dir.path("fetchtrove-web.db-wal")), 0o600);
        assert!(!dir.path("fetchtrove-web.db-shm").exists(), "無いファイルは作らない");
    }
}
