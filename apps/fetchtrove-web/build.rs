//! ビルド時にgitのコミットハッシュを`FETCHTROVE_GIT_HASH`環境変数として
//! 埋め込む(`env!("FETCHTROVE_GIT_HASH")`でsrc側から参照する)。
//! `vergen`等の専用クレートを増やすほどの要件ではないため、`git`コマンドを
//! 直接呼ぶだけの最小実装にしている。`.git`が無い(ソース配布物からの
//! ビルド等)場合やコマンド自体が無い場合は"unknown"にフォールバックする。
fn main() {
    let hash = std::process::Command::new("git")
        .args(["rev-parse", "--short", "HEAD"])
        .output()
        .ok()
        .filter(|output| output.status.success())
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "unknown".to_string());
    println!("cargo:rustc-env=FETCHTROVE_GIT_HASH={hash}");

    // .gitのHEADが指す参照(ブランチ切り替え/コミット)が変わった時だけ
    // 再実行する。無条件で毎回実行してもgit呼び出し自体は軽いが、明示的に
    // しておく。
    println!("cargo:rerun-if-changed=../../.git/HEAD");
}
