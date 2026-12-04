//! シェルに渡す文字列。

/// シェルの 1 語にする（hooks の `command` は、Claude Code がシェルで実行する）。
pub fn shell_word(word: &str) -> String {
    // 先頭の `=` は、zsh が `=cmd` をコマンドのパスに展開するので、クォートする
    let plain =
        !word.is_empty() && !word.starts_with('=') && word.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"/._-+=:@%".contains(&byte));
    if plain {
        word.to_string()
    } else {
        format!("'{}'", word.replace('\'', "'\\''"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_word_is_left_as_it_is_and_anything_else_is_one_single_quoted_word() {
        assert_eq!(shell_word("/nix/store/x-agentctl/bin/agentctl"), "/nix/store/x-agentctl/bin/agentctl");
        assert_eq!(shell_word("my dir"), "'my dir'");
        assert_eq!(shell_word("it's"), "'it'\\''s'");
        assert_eq!(shell_word(""), "''");
        assert_eq!(shell_word("a;b $(x)"), "'a;b $(x)'");
        // zsh の `=cmd`（EQUALS 展開）は、コマンドのパスになってしまう。途中の `=` は、そのまま
        assert_eq!(shell_word("=ls"), "'=ls'");
        assert_eq!(shell_word("a=b"), "a=b");
    }
}
