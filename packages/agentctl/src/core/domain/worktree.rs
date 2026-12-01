use std::path::{Path, PathBuf};

use anodized::spec;

use super::config::expand_home;

/// worktree を置く場所。`template` の `{repo}` `{repoName}` `{branch}` `{name}` と先頭の `~` を展開し、
/// 相対パスはメインのルートからの相対にする。`branch` は有効なブランチ名（`..` を含まない）であること。
#[spec(
    requires: main_root.is_absolute(),
    ensures: |ref out| [
        // 波括弧を含まないブランチ名とルートなら、置き換えるものは残らない
        branch.contains(['{', '}'])
            || main_root.to_string_lossy().contains(['{', '}'])
            || !["{repo}", "{repoName}", "{branch}", "{name}"].iter().any(|placeholder| out.to_string_lossy().contains(placeholder)),
        // 相対パスはメインのルートから、`~` はホームから始まるので、いつも絶対パスになる
        out.is_absolute() || !home.is_absolute(),
        // `{name}` で終わるテンプレートの末尾は、`/` を含まない 1 つの名前
        !template.ends_with("{name}") || out.file_name().is_some_and(|leaf| *leaf == *branch.replace('/', "-")),
    ],
)]
pub fn path(template: &str, main_root: &Path, branch: &str, home: &Path) -> PathBuf {
    let repo_name = main_root.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let expanded = template
        .replace("{repo}", &main_root.to_string_lossy())
        .replace("{repoName}", &repo_name)
        .replace("{branch}", branch)
        .replace("{name}", &branch.replace('/', "-"));
    main_root.join(expand_home(Path::new(&expanded), home))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listed {
    pub path: PathBuf,
    pub branch: Option<String>,
}

/// `git worktree list --porcelain` の出力。空行で区切られ、`worktree <path>` と（あれば）`branch refs/heads/<name>` を持つ。
#[spec(
    ensures: |ref out| out.len() <= porcelain.lines().filter(|line| line.starts_with("worktree ")).count(),
)]
pub fn parse_list(porcelain: &str) -> Vec<Listed> {
    porcelain
        .split("\n\n")
        .filter_map(|entry| {
            let field = |name: &str| entry.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
            let path = PathBuf::from(field("worktree")?);
            let branch = field("branch").and_then(|reference| reference.strip_prefix("refs/heads/")).map(str::to_string);
            Some(Listed { path, branch })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_worktree_template_expands_the_repository_the_branch_and_the_home_directory() {
        let expand = |template: &str| path(template, Path::new("/work/app"), "feat/x", Path::new("/home/u"));

        assert_eq!(expand("{repo}/.claude/worktrees/{name}"), Path::new("/work/app/.claude/worktrees/feat-x"));
        assert_eq!(expand("~/trees/{repoName}/{branch}"), Path::new("/home/u/trees/app/feat/x"));
        assert_eq!(expand(".wt/{branch}"), Path::new("/work/app/.wt/feat/x"), "a relative template starts from the repository");
        assert_eq!(expand("/abs/{name}"), Path::new("/abs/feat-x"));
    }

    #[test]
    fn a_worktree_registered_in_git_is_read_from_the_porcelain_listing() {
        let text = "worktree /r\nHEAD aaa\nbranch refs/heads/main\n\nworktree /r/.claude/worktrees/a b\nHEAD bbb\nbranch refs/heads/feat/x\n\nworktree /r/d\nHEAD ccc\ndetached\nprunable gitdir file points to non-existent location\n";

        let shown: Vec<(String, Option<String>)> =
            parse_list(text).into_iter().map(|w| (w.path.to_str().unwrap().to_string(), w.branch)).collect();

        assert_eq!(
            shown,
            [
                ("/r".to_string(), Some("main".to_string())),
                ("/r/.claude/worktrees/a b".to_string(), Some("feat/x".to_string())),
                ("/r/d".to_string(), None)
            ]
        );
        assert!(parse_list("").is_empty());
    }
}
