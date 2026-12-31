//! 作品の保存先フォルダ(`output_dir`からの相対パス)のテンプレート。
//!
//! `<domain>/{author}`のように、`/`区切りの階層それぞれに変数([`VARIABLES`])と
//! 固定の文字を書ける。変数は`{author}`と`<author>`のどちらの書き方でもよい
//! (`<`・`>`はファイル名に使えない文字なので、固定の文字と紛れない)。
//! 変数の値が空(作者が取得できなかった作品など)の階層は丸ごと省くため、
//! その作品は1つ上の階層に置かれる。
//!
//! テンプレートは全体の既定値([`DEFAULT`]。設定で変更できる)と、プラグイン
//! ごとの上書きの2段で、`PluginManager::folder_template_for`が選ぶ。

use std::path::PathBuf;

use scraper_plugin_protocol::WorkMetadata;

use crate::download::sanitize_filename;

/// テンプレートに書ける変数の`(名前, 説明)`。
pub const VARIABLES: &[(&str, &str)] = &[
    ("domain", "取得元サイトのドメイン名"),
    ("author", "作者・投稿者の名前"),
    ("kind", "作品の種別(Manga/Illustration/Video)"),
];

/// 何も設定していないときのテンプレート。
pub const DEFAULT: &str = "<domain>/{author}";

/// テンプレートの階層数の上限。
pub const MAX_DEPTH: usize = 4;

/// テンプレートの長さ(文字数)の上限。
const MAX_TEMPLATE_CHARS: usize = 200;

/// 1階層分の構成要素。
enum Part<'a> {
    Literal(&'a str),
    Variable(&'a str),
}

fn segments(template: &str) -> impl Iterator<Item = &str> {
    template
        .split(['/', '\\'])
        .map(str::trim)
        .filter(|segment| !segment.is_empty())
}

fn parse_segment(segment: &str) -> Result<Vec<Part<'_>>, String> {
    const BRACKETS: [char; 4] = ['{', '}', '<', '>'];
    let mut parts = Vec::new();
    let mut rest = segment;
    while !rest.is_empty() {
        let Some(open) = rest.find(BRACKETS) else {
            parts.push(Part::Literal(rest));
            break;
        };
        let (literal, after) = rest.split_at(open);
        let close = match &after[..1] {
            "{" => '}',
            "<" => '>',
            stray => return Err(format!("`{stray}`に対応する開き括弧がありません: {segment}")),
        };
        if !literal.is_empty() {
            parts.push(Part::Literal(literal));
        }
        let Some(end) = after.find(close) else {
            return Err(format!("`{}`が閉じられていません: {segment}", &after[..1]));
        };
        let name = &after[1..end];
        if !VARIABLES.iter().any(|(variable, _)| *variable == name) {
            let known: Vec<String> = VARIABLES.iter().map(|(v, _)| format!("{{{v}}}")).collect();
            return Err(format!(
                "使えない変数です: {}(使える変数: {})",
                &after[..=end],
                known.join(" ")
            ));
        }
        parts.push(Part::Variable(name));
        rest = &after[end + 1..];
    }
    Ok(parts)
}

/// テンプレートとして正しいかを確かめる(設定の保存時に使う)。空文字は
/// 「`output_dir`直下に置く」を表し、常に正しい。
pub fn validate(template: &str) -> Result<(), String> {
    if template.chars().count() > MAX_TEMPLATE_CHARS {
        return Err(format!("テンプレートは{MAX_TEMPLATE_CHARS}文字以内にしてください"));
    }
    if template.chars().any(char::is_control) {
        return Err("テンプレートに制御文字は使えません".to_string());
    }
    let mut depth = 0;
    for segment in segments(template) {
        if segment.chars().all(|c| c == '.') {
            return Err(format!("`{segment}`は階層の名前に使えません"));
        }
        parse_segment(segment)?;
        depth += 1;
    }
    if depth > MAX_DEPTH {
        return Err(format!("階層は{MAX_DEPTH}つまでにしてください"));
    }
    Ok(())
}

fn value_of<'a>(variable: &str, domain: &'a str, metadata: &'a WorkMetadata) -> &'a str {
    match variable {
        "domain" => domain.trim(),
        "author" => metadata.author.as_deref().unwrap_or_default().trim(),
        "kind" => metadata.kind.as_format(),
        _ => "",
    }
}

/// `domain`(取得元のドメイン名)から取得した`metadata`の作品を置くフォルダ
/// (`output_dir`からの相対パス)。
///
/// 各階層の名前は[`sanitize_filename`]を通すため、変数の値に`/`や`..`が
/// 含まれていても階層が増えたり、`output_dir`の外へ出たりはしない。
/// 正しくないテンプレート(保存時に[`validate`]で弾いているので通常無い)は、
/// 誤った場所へ保存しないよう、ドメイン名のフォルダだけにする。
pub fn render(template: &str, domain: &str, metadata: &WorkMetadata) -> PathBuf {
    let fallback = || PathBuf::from(sanitize_filename(domain));
    if validate(template).is_err() {
        return fallback();
    }
    let mut path = PathBuf::new();
    for segment in segments(template) {
        let Ok(parts) = parse_segment(segment) else {
            return fallback();
        };
        let mut name = String::new();
        let mut missing = false;
        for part in parts {
            match part {
                Part::Literal(text) => name.push_str(text),
                Part::Variable(variable) => {
                    let value = value_of(variable, domain, metadata);
                    missing |= value.is_empty();
                    name.push_str(value);
                }
            }
        }
        if !missing {
            path.push(sanitize_filename(&name));
        }
    }
    path
}

#[cfg(test)]
mod tests {
    use super::*;
    use scraper_plugin_protocol::WorkKind;
    use std::path::Path;

    const DOMAIN: &str = "example.com";

    fn metadata(author: Option<&str>) -> WorkMetadata {
        WorkMetadata::new("タイトル", "https://example.com/1")
            .author(author.map(str::to_string))
            .kind(WorkKind::Illustration)
    }

    fn render_for(template: &str, author: Option<&str>) -> PathBuf {
        render(template, DOMAIN, &metadata(author))
    }

    #[test]
    fn render_expands_variables_into_nested_folders() {
        let author = Some("作者");
        assert_eq!(render_for(DEFAULT, author), Path::new(DOMAIN).join("作者"));
        assert_eq!(render_for("{author}", author), Path::new("作者"));
        assert_eq!(
            render_for("{kind}/{domain}/{author}", author),
            Path::new("Illustration").join(DOMAIN).join("作者")
        );
        assert_eq!(
            render_for("by {author}/固定", author),
            Path::new("by 作者").join("固定")
        );
        assert_eq!(render_for(" /{author}// ", author), Path::new("作者"));
        assert_eq!(render_for("", author), Path::new(""));
    }

    #[test]
    fn variables_can_be_written_with_either_kind_of_bracket() {
        let author = Some("作者");
        assert_eq!(render_for("<domain>/<author>", author), Path::new(DOMAIN).join("作者"));
        assert_eq!(render_for("{domain}/{author}", author), Path::new(DOMAIN).join("作者"));
        assert_eq!(
            render_for("<domain> - {kind}", author),
            Path::new("example.com - Illustration")
        );
    }

    #[test]
    fn render_skips_a_level_whose_variable_is_empty() {
        assert_eq!(render_for(DEFAULT, None), Path::new(DOMAIN));
        assert_eq!(render_for("{author}", None), Path::new(""));
        assert_eq!(render_for("{author}", Some("  ")), Path::new(""));
        assert_eq!(render_for("by {author}/{kind}", None), Path::new("Illustration"));
    }

    #[test]
    fn render_never_lets_a_value_add_levels_or_escape_the_folder() {
        assert_eq!(render_for("{author}", Some("a/b\\c")), Path::new("a_b_c"));
        assert_eq!(render_for("{author}", Some("../../etc")), Path::new("_.._etc"));
        assert_eq!(render_for("{author}", Some("..")), Path::new("untitled"));
        assert_eq!(render_for("{author}", Some("CON")), Path::new("_CON"));
        assert_eq!(render("{domain}", "../x", &metadata(None)), Path::new("_x"));
    }

    #[test]
    fn render_falls_back_to_the_domain_folder_for_an_invalid_template() {
        let author = Some("作者");
        assert_eq!(render_for("{author}/{unknown}", author), Path::new(DOMAIN));
        assert_eq!(render_for("../{author}", author), Path::new(DOMAIN));
    }

    #[test]
    fn validate_accepts_known_variables_and_literals() {
        for template in [
            "",
            DEFAULT,
            "{author}",
            "{kind}/{author}",
            "<domain>/{kind}/{author}/固定",
            "作者別/{author} ({kind})",
        ] {
            assert!(validate(template).is_ok(), "{template}");
        }
    }

    #[test]
    fn validate_rejects_malformed_templates() {
        for template in [
            "{title}",
            "<title>",
            "{author",
            "author}",
            "<domain",
            "domain>",
            "{domain>",
            "{}",
            "..",
            "{author}/../x",
            "a/b/c/d/e",
            "a\tb",
        ] {
            assert!(validate(template).is_err(), "{template}");
        }
        assert!(validate(&"a".repeat(MAX_TEMPLATE_CHARS + 1)).is_err());
    }
}
