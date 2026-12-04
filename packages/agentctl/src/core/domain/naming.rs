use std::path::Path;

use anodized::spec;

const MAX_BRANCH_LEN: usize = 80;

/// パスの最後の要素の名前（UTF-8 でないバイトは置き換える）。`/` や `..` で終わり、名前が無ければ `None`。
#[spec(
    ensures: |ref out| out.is_some() == path.file_name().is_some() && out.as_deref().is_none_or(|name| !name.contains('/')),
)]
pub fn leaf_name(path: &Path) -> Option<String> {
    // worktree の置き場所の `{repoName}` と同じ名前にするため、規則と同じ関数を使う
    agentctl_types::worktree::leaf_name(path)
}

/// コマンドライン（argv を空白でつないだ文字列）の先頭の語の basename。空なら空。
#[spec(
    ensures: |out| !out.contains('/') && !out.contains(char::is_whitespace) && command.contains(out),
)]
pub fn program_name(command: &str) -> &str {
    let program = command.split_whitespace().next().unwrap_or("");
    program.rsplit('/').next().unwrap_or("")
}

/// `git check-ref-format --branch` が受け付ける名前か（`@` 単体や `-` 始まりも除く）。
fn is_valid_branch(name: &str) -> bool {
    let bad_char = |c: char| c.is_control() || matches!(c, ' ' | '~' | '^' | ':' | '?' | '*' | '[' | '\\');
    !name.is_empty()
        && name != "@"
        && !name.starts_with(['-', '/'])
        && !name.ends_with(['/', '.'])
        && !name.contains(bad_char)
        && !name.contains("..")
        && !name.contains("@{")
        && !name.contains("//")
        && name.split('/').all(|part| !part.starts_with('.') && !part.ends_with(".lock"))
}

/// `limit` 文字以内に切り、ref として不正になる末尾を落とす。
fn truncate(name: &str, limit: usize) -> &str {
    let cut = name.char_indices().nth(limit).map_or(name.len(), |(index, _)| index);
    let mut name = &name[..cut];
    loop {
        let trimmed = name.trim_end_matches(['/', '.']).trim_end_matches(".lock");
        if trimmed.len() == name.len() {
            return name;
        }
        name = trimmed;
    }
}

/// 依頼されたブランチ名から、使える名前を作る。
/// 不正なら整えた名前に、それも不正なら `worktree` にし、`taken` が真の間は `-2`, `-3`, … を付ける。
#[spec(
    ensures: |ref name| [
        is_valid_branch(name),
        name.chars().count() <= MAX_BRANCH_LEN,
        !taken(name),
        !(is_valid_branch(requested.trim()) && requested.trim().chars().count() <= MAX_BRANCH_LEN && !taken(requested.trim())) || name == requested.trim(),
    ],
)]
pub fn branch_name(requested: &str, taken: impl Fn(&str) -> bool) -> String {
    let requested = requested.trim();
    let sanitized = nvw::sanitize_worktree_name(requested);
    let base = [requested, sanitized.as_str()]
        .into_iter()
        .map(|name| truncate(name, MAX_BRANCH_LEN))
        .find(|name| is_valid_branch(name))
        .unwrap_or("worktree");
    if !taken(base) {
        return base.to_string();
    }
    (2..)
        .map(|n| {
            let suffix = format!("-{n}");
            let stem = truncate(base, MAX_BRANCH_LEN - suffix.len());
            format!("{stem}{suffix}")
        })
        .find(|candidate| !taken(candidate))
        .expect("an unbounded range always yields a free name")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_leaf_name_is_the_last_component_even_with_a_trailing_slash_or_bytes_that_are_not_utf8() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;

        assert_eq!(leaf_name(Path::new("/work/app")).as_deref(), Some("app"));
        assert_eq!(leaf_name(Path::new("/work/app/")).as_deref(), Some("app"));
        assert_eq!(leaf_name(Path::new("a b")).as_deref(), Some("a b"));
        assert_eq!(leaf_name(Path::new(OsStr::from_bytes(b"/w/x\xffy"))).as_deref(), Some("x\u{fffd}y"));
        for none in ["", "/", "/work/..", ".."] {
            assert_eq!(leaf_name(Path::new(none)), None, "{none:?}");
        }
    }

    #[test]
    fn the_program_name_is_the_basename_of_the_first_word() {
        assert_eq!(program_name("/a/b/claude --x"), "claude");
        assert_eq!(program_name("  nvim --listen /s"), "nvim");
        assert_eq!(program_name("vim claude.txt"), "vim");
        assert_eq!(program_name("/a/b/ x"), "");
        assert_eq!(program_name(""), "");
        assert_eq!(program_name("   "), "");
    }

    #[test]
    fn a_branch_name_git_would_reject_becomes_a_valid_one_within_the_length_limit() {
        let long = "long/".repeat(40);
        for requested in
            ["feat/x", "bad name~1", "@", "@{-1}", "-x", "a..b", "x.lock", "日本語", "", "   ", "a//b", "tail.", "/lead", &long]
        {
            let name = branch_name(requested, |_| false);
            assert!(!name.is_empty() && name.chars().count() <= MAX_BRANCH_LEN, "{requested:?} -> {name:?}");
        }
    }

    #[test]
    fn a_usable_branch_name_is_kept_and_a_taken_one_gets_the_next_free_number() {
        assert_eq!(branch_name("feat/x", |_| false), "feat/x");
        assert_eq!(branch_name("  feat  ", |_| false), "feat", "surrounding spaces are dropped");
        assert_eq!(branch_name("feat", |n| n == "feat"), "feat-2");
        assert_eq!(branch_name("feat", |n| ["feat", "feat-2", "feat-3"].contains(&n)), "feat-4");
    }

    #[test]
    fn the_number_added_to_a_taken_name_still_fits_the_length_limit() {
        let name = "a".repeat(MAX_BRANCH_LEN);

        let next = branch_name(&name, |n| n == name);

        assert_eq!(next.chars().count(), MAX_BRANCH_LEN);
        assert!(next.ends_with("-2"));
    }
}
