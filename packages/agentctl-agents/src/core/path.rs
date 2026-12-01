use anodized::spec;

/// ペイン出力中のパスを検出する正規表現。キャプチャ 1 がパス本体。
/// 直前が行頭・空白・括弧・引用符で、`/` を含み、英字で始まる拡張子を持つものだけを対象にする。
/// `https://...` は `:` の直後や `//` の途中から始まるため、`1.2.3` は `/` も英字の拡張子もないため一致しない。
pub const PATH_REGEX: &str = r#"(?:^|[\s(\["'`<])((?:~/|/)?(?:[\w.@-]+/)+[\w.@-]+\.[A-Za-z][A-Za-z0-9]{0,7}(?::\d+(?::\d+)?)?)"#;

const LEADING: &[char] = &['(', '[', '<', '"', '\'', '`', ':'];
const TRAILING: &[char] = &[')', ']', '>', '"', '\'', '`', ',', '.', ';', ':', '!', '?'];

/// Zellij が返すのはキャプチャ 1 だけだが、全体一致が来ても動くよう前後の区切りを落とす。
#[spec(
    ensures: |ref path| path.as_deref().is_none_or(|path| {
        let first = path.chars().next();
        let last = path.chars().next_back();
        first.is_some_and(|c| !c.is_whitespace() && !LEADING.contains(&c))
            && last.is_some_and(|c| !c.is_whitespace() && !TRAILING.contains(&c))
            && !path.contains("](")
    }),
)]
pub fn clean_path(matched: &str) -> Option<String> {
    let text = matched.rsplit_once("](").map_or(matched, |(_, rest)| rest);
    let text = text
        .trim_start_matches(|c: char| c.is_whitespace() || LEADING.contains(&c))
        .trim_end_matches(|c: char| c.is_whitespace() || TRAILING.contains(&c));
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use regex::Regex;

    use super::*;

    fn captures(text: &str) -> Vec<String> {
        let re = Regex::new(PATH_REGEX).expect("compiles");
        re.captures_iter(text).filter_map(|c| c.get(1).map(|m| m.as_str().to_string())).collect()
    }

    #[test]
    fn the_pattern_finds_paths_with_line_numbers() {
        assert_eq!(captures("error at src/a.rs:12 here"), ["src/a.rs:12"]);
        assert_eq!(captures("edit ./b/c.ts now"), ["./b/c.ts"]);
        assert_eq!(captures("packages/x/y.nix:3:5"), ["packages/x/y.nix:3:5"]);
        assert_eq!(captures("see [x](src/a.rs) for more"), ["src/a.rs"]);
        assert_eq!(captures("`modules/home/zellij.nix`"), ["modules/home/zellij.nix"]);
        assert_eq!(captures("../up/one.md"), ["../up/one.md"]);
        assert_eq!(captures("~/dotfiles/a.nix and /etc/hosts.d/x.conf"), ["~/dotfiles/a.nix", "/etc/hosts.d/x.conf"]);
    }

    #[test]
    fn the_pattern_ignores_urls_versions_and_bare_words() {
        for text in [
            "https://example.com/a/b.html",
            "see (https://example.com/docs/index.html) ok",
            "[x](https://github.com/o/r/blob/main/src/a.rs)",
            "version 1.2.3 released",
            "hello world e.g. this",
            "v10.0.1-beta",
            "file.rs",
            "a/b",
        ] {
            assert!(captures(text).is_empty(), "{text}");
        }
    }

    #[test]
    fn clean_path_trims_delimiters_and_gives_nothing_for_an_empty_result() {
        for (matched, expected) in [
            ("(src/a.rs:12),", "src/a.rs:12"),
            (" ./b/c.ts", "./b/c.ts"),
            ("[x](src/a.rs)", "src/a.rs"),
            ("\"packages/x/y.nix:3:5\".", "packages/x/y.nix:3:5"),
            ("`modules/home/zellij.nix`:", "modules/home/zellij.nix"),
            ("src/a.rs", "src/a.rs"),
        ] {
            assert_eq!(clean_path(matched).as_deref(), Some(expected), "{matched}");
        }
        for matched in ["()", "", "  ", "[]("] {
            assert_eq!(clean_path(matched), None, "{matched:?}");
        }
    }
}
