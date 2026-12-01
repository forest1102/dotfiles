use anodized::spec;

pub const MAX_BRANCH_LEN: usize = 80;

/// `git check-ref-format --branch` が受け付ける名前か（`@` 単体や `-` 始まりも除く）。
pub fn is_valid_branch(name: &str) -> bool {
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
