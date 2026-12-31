//! 旧名(comic-scraper)のころの環境変数`COMIC_SCRAPER_*`を、今の`FETCHTROVE_*`として読む。
//! 改名前から使っている環境が、設定を書き換えなくても更新後にそのまま動くようにするため。

use std::ffi::OsString;

const LEGACY_PREFIX: &str = "COMIC_SCRAPER_";
const PREFIX: &str = "FETCHTROVE_";

/// 環境変数`COMIC_SCRAPER_X`があり`FETCHTROVE_X`が無ければ、同じ値の`FETCHTROVE_X`を設定する。
/// 両方あれば新しい名前を優先する。
///
/// # Safety
///
/// 環境変数を書き換えるため、他のスレッドが動き出す前(`main`の先頭)で呼ぶこと。
pub unsafe fn adopt() {
    for (name, value) in renamed(std::env::vars_os()) {
        // SAFETY: 他のスレッドが無いことは、呼び出し側が保証する。
        unsafe { std::env::set_var(name, value) };
    }
}

/// 新しい名前で足すべき環境変数の一覧。
fn renamed(vars: impl Iterator<Item = (OsString, OsString)>) -> Vec<(String, OsString)> {
    let vars: Vec<_> = vars.collect();
    vars.iter()
        .filter_map(|(name, value)| {
            let new_name = format!("{PREFIX}{}", name.to_str()?.strip_prefix(LEGACY_PREFIX)?);
            let already_set = vars.iter().any(|(name, _)| name == new_name.as_str());
            (!already_set).then(|| (new_name, value.clone()))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn renamed_from(vars: &[(&str, &str)]) -> Vec<(String, OsString)> {
        renamed(vars.iter().map(|(k, v)| (k.into(), v.into())))
    }

    #[test]
    fn legacy_variables_are_read_under_the_new_name() {
        assert_eq!(
            renamed_from(&[
                ("COMIC_SCRAPER_DATA_DIR", "/data"),
                ("PORT", "8787"),
                ("SCRAPER_THROTTLE_MS", "1")
            ]),
            [("FETCHTROVE_DATA_DIR".to_string(), OsString::from("/data"))]
        );
    }

    #[test]
    fn the_new_name_wins_when_both_are_set_even_if_it_is_empty() {
        assert_eq!(
            renamed_from(&[("COMIC_SCRAPER_PROXY", "http://old"), ("FETCHTROVE_PROXY", "")]),
            []
        );
    }
}
