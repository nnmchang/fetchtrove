//! `dir`/`path`/`output_dir` としてリクエストから渡されるパスが、
//! サーバー管理者が許可したルートディレクトリの配下に収まっているかを
//! 検証する。
//!
//! このサーバーは認証を持たず `0.0.0.0` で待ち受けるため(main.rs参照)、
//! LAN上の誰でもAPIを直接叩ける。フロントエンドはユーザーが好きな
//! フォルダをライブラリとして複数登録できる(検索条件のお気に入りごとに
//! `dir` を保存する)ため、単一のルートに固定することはできないが、
//! 「サーバー管理者が事前に許可した範囲」には限定する。

use std::path::{Component, Path, PathBuf};

use fetchtrove::trash::TRASH_DIR_NAME;

const ENV_VAR: &str = "FETCHTROVE_LIBRARY_ROOTS";

#[derive(Clone, Debug)]
pub struct LibraryRoots(Vec<PathBuf>);

impl LibraryRoots {
    /// 許可ルートを直接指定する(テスト用。環境変数を書き換えると並行して
    /// 走る他のテストに影響するため)。
    #[cfg(test)]
    pub fn new(roots: &[&Path]) -> Self {
        Self(roots.iter().map(|p| normalize_lexical(p)).collect())
    }

    /// `FETCHTROVE_LIBRARY_ROOTS` 環境変数(OS標準のPATH区切り文字
    /// (Windowsは`;`, それ以外は`:`)で複数指定可)から読み込む。未設定時は
    /// フロントエンドの既定値と合わせて `output` のみを許可する。
    pub fn from_env() -> Self {
        let roots: Vec<PathBuf> = match std::env::var_os(ENV_VAR) {
            Some(value) => std::env::split_paths(&value).collect(),
            None => vec![PathBuf::from("output")],
        };
        Self(roots.iter().map(|p| normalize_lexical(p)).collect())
    }

    /// 許可ルート一覧を正規化済み絶対パスのまま返す。フロントエンドの
    /// フォルダ選択セレクトボックス向け(以前は手打ちテキスト入力しか
    /// 無く、有効なパスを知る手段がタイポで空振りするだけだった)。
    pub fn roots(&self) -> &[PathBuf] {
        &self.0
    }

    /// `candidate` が許可ルートのいずれかと同じか、その配下にある場合に
    /// 正規化済みの絶対パスを返す。範囲外の場合は`Err`。
    ///
    /// ゴミ箱の中([`TRASH_DIR_NAME`])も`Err`にし、削除した作品をどのAPIからも読み書き
    /// できないようにする。
    ///
    /// シンボリックリンクの解決はしない(実在確認をしないので、まだ
    /// 存在しないディレクトリや削除済みファイルの参照にも使える)。
    pub fn resolve(&self, candidate: &str) -> Result<PathBuf, String> {
        let normalized = normalize_lexical(Path::new(candidate));
        // 大文字と小文字を区別しないファイルシステムもある。
        if normalized
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(TRASH_DIR_NAME))
        {
            return Err(format!("ゴミ箱の中のパスは指定できません: {candidate}"));
        }
        if self.0.iter().any(|root| normalized.starts_with(root)) {
            Ok(normalized)
        } else {
            Err(format!(
                "許可されていないパスです(サーバー側で {} 環境変数を設定して許可ルートを追加してください): {candidate}",
                ENV_VAR
            ))
        }
    }

    /// `path`([`Self::resolve`]が返したもの)を含む許可ルート。複数あれば最も深いもの。
    pub fn root_of(&self, path: &Path) -> Option<&Path> {
        self.0
            .iter()
            .filter(|root| path.starts_with(root))
            .max_by_key(|root| root.components().count())
            .map(PathBuf::as_path)
    }
}

/// `..`/`.` を解決し、相対パスはカレントディレクトリ基準の絶対パスに
/// する。`std::fs::canonicalize` と違い実在確認をしないため、まだ存在
/// しないパスにも安全に使える。
fn normalize_lexical(path: &Path) -> PathBuf {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir().unwrap_or_default().join(path)
    };

    let mut out = PathBuf::new();
    for component in absolute.components() {
        match component {
            Component::ParentDir => {
                out.pop();
            }
            Component::CurDir => {}
            other => out.push(other.as_os_str()),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn roots(paths: &[&str]) -> LibraryRoots {
        LibraryRoots(paths.iter().map(|p| normalize_lexical(Path::new(p))).collect())
    }

    #[test]
    fn allows_root_itself_and_children() {
        let roots = roots(&["output"]);
        let cwd = std::env::current_dir().unwrap();
        assert_eq!(roots.resolve("output").unwrap(), cwd.join("output"));
        assert_eq!(
            roots.resolve("output/foo.cbz").unwrap(),
            cwd.join("output").join("foo.cbz")
        );
    }

    #[test]
    fn rejects_dot_dot_escape() {
        let roots = roots(&["output"]);
        assert!(roots.resolve("output/../secret").is_err());
        assert!(roots.resolve("output/../../etc/passwd").is_err());
    }

    #[test]
    fn rejects_unrelated_absolute_path() {
        let roots = roots(&["output"]);
        let outside = if cfg!(windows) { "C:/Windows/System32" } else { "/etc" };
        assert!(roots.resolve(outside).is_err());
    }

    #[test]
    fn allows_sibling_named_with_shared_prefix_is_rejected() {
        // "output" を許可していても "output-backup" のような別ディレクトリまで
        // 誤って許可しない(単純な文字列prefix比較ではなくPath::starts_with
        // でコンポーネント単位比較していることの確認)。
        let roots = roots(&["output"]);
        assert!(roots.resolve("output-backup/x.cbz").is_err());
    }

    #[test]
    fn multiple_roots_from_env_are_all_checked() {
        let roots = roots(&["output", "archive"]);
        assert!(roots.resolve("output/a.cbz").is_ok());
        assert!(roots.resolve("archive/b.cbz").is_ok());
        assert!(roots.resolve("other/c.cbz").is_err());
    }

    #[test]
    fn rejects_the_trash_folder() {
        let roots = roots(&["output"]);
        for path in [
            "output/.fetchtrove-trash",
            "output/.fetchtrove-trash/1/work/a.cbz",
            "output/x/../.Fetchtrove-Trash/1/work/a.cbz",
            "output/sub/.fetchtrove-trash/1",
        ] {
            assert!(roots.resolve(path).is_err(), "{path}");
        }
        assert!(roots.resolve("output/.fetchtrove-trash.cbz").is_ok());
    }

    #[test]
    fn root_of_returns_the_deepest_root() {
        let roots = roots(&["/a", "/a/b"]);
        let expected = normalize_lexical(Path::new("/a/b"));
        assert_eq!(
            roots.root_of(&normalize_lexical(Path::new("/a/b/x.cbz"))),
            Some(expected.as_path())
        );
        assert_eq!(roots.root_of(&normalize_lexical(Path::new("/c"))), None);
    }
}
