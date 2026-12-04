//! worktree を置く場所の規則。agentctl とサイドバー（zellij-workspaces）が同じ規則で場所を決める。
//! 既定のテンプレートは呼ぶ側が持つ（agentctl とサイドバーで違う）。契約（`#[spec]`）も、呼ぶ側の関数に付ける。

use std::path::{Path, PathBuf};

/// パスの最後の要素の名前（UTF-8 でないバイトは置き換える）。`/` や `..` で終わり、名前が無ければ `None`。
pub fn leaf_name(path: &Path) -> Option<String> {
    path.file_name().map(|name| name.to_string_lossy().into_owned())
}

/// worktree を置く場所。`template` の `{repo}`（メインのルート）、`{repoName}`（その名前）、`{branch}`、
/// `{name}`（ブランチ名の `/` を `-` にしたもの）と先頭の `~`（`home`）を展開し、相対パスはメインのルート（`repo`）からの相対にする。
pub fn place(template: &str, repo: &Path, branch: &str, home: &Path) -> PathBuf {
    let repo_name = leaf_name(repo).unwrap_or_default();
    let expanded = template
        .replace("{repo}", &repo.to_string_lossy())
        .replace("{repoName}", &repo_name)
        .replace("{branch}", branch)
        .replace("{name}", &branch.replace('/', "-"));
    let expanded = Path::new(&expanded);
    match expanded.strip_prefix("~") {
        Ok(rest) => repo.join(home.join(rest)),
        Err(_) => repo.join(expanded),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn expand(template: &str) -> PathBuf {
        place(template, Path::new("/work/app"), "feat/x", Path::new("/home/u"))
    }

    #[test]
    fn the_repository_its_name_the_branch_and_the_branch_as_one_name_are_expanded() {
        assert_eq!(expand("{repo}/.claude/worktrees/{name}"), Path::new("/work/app/.claude/worktrees/feat-x"));
        assert_eq!(expand("/w/{repoName}/{branch}"), Path::new("/w/app/feat/x"));
        assert_eq!(expand("/abs/{name}"), Path::new("/abs/feat-x"));
    }

    #[test]
    fn a_leading_tilde_is_the_home_directory_and_only_a_whole_leading_component() {
        assert_eq!(expand("~/.worktrees/{repoName}/{name}"), Path::new("/home/u/.worktrees/app/feat-x"));
        assert_eq!(expand("~"), Path::new("/home/u"));
        assert_eq!(expand("~x/{name}"), Path::new("/work/app/~x/feat-x"));
    }

    #[test]
    fn a_relative_template_starts_from_the_main_root() {
        assert_eq!(expand(".wt/{branch}"), Path::new("/work/app/.wt/feat/x"));
        assert_eq!(expand("{name}"), Path::new("/work/app/feat-x"));
    }

    #[test]
    fn a_root_without_a_name_expands_its_name_to_nothing() {
        assert_eq!(leaf_name(Path::new("/")), None);
        assert_eq!(place("/w/{repoName}/{name}", Path::new("/"), "b", Path::new("/h")), Path::new("/w/b"));
    }
}
