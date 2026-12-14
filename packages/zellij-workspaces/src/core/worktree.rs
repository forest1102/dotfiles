//! worktree を作る・消す手順のうち、git の出力を読むところと、置き場所を決めるところ。
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anodized::spec;
use serde::{Deserialize, Serialize};

/// worktree の置き場所（固定）。設定では変えられない。
pub const DEFAULT_PATH: &str = "~/.worktrees/{repoName}/{name}";

/// 作る worktree の元とブランチ。手順の各 `Cmd` がこれを持ち回る。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    /// 元のチェックアウト（git を走らせる場所）。
    pub src: PathBuf,
    /// メインのリポジトリのルート（置き場所の `{repo}` と `{repoName}`）。
    pub repo: PathBuf,
    pub branch: String,
}

/// 新しい worktree のブランチ名。git がオプションと取り違えるもの（`-` 始まり）と、空白・制御文字を含むものを断る。
/// それ以外の規則（`..` や `~` など）は git に任せる。
#[spec(
    ensures: |ref result| [
        result.is_err() || (!name.is_empty() && !name.starts_with('-') && !name.contains(|c: char| c.is_whitespace() || c.is_control())),
        result.as_ref().err().is_none_or(|reason| reason.starts_with("invalid branch name: ")),
    ],
)]
pub fn validate_branch(name: &str) -> Result<(), String> {
    let invalid = |reason: &str| Err(format!("invalid branch name: {reason}"));
    if name.trim().is_empty() {
        return invalid("empty");
    }
    if name != name.trim() {
        return invalid("leading or trailing spaces");
    }
    if name.starts_with('-') {
        return invalid("starts with `-`");
    }
    if name.contains(|c: char| c.is_whitespace() || c.is_control()) {
        return invalid("contains a space or a control character");
    }
    Ok(())
}

/// worktree を置く場所。`template`（今は `DEFAULT_PATH` だけ）の `{repo}` `{repoName}` `{branch}`
/// `{name}`（ブランチ名の `/` を `-` にしたもの）と先頭の `~` を展開し、相対パスはメインのルート（`repo`）からの相対にする。
/// `branch` は `validate_branch` を通った名前であること。
#[spec(
    requires: repo.is_absolute(),
    ensures: |ref out| [
        out.is_absolute() || !home.is_absolute(),
        // `{name}` で終わるテンプレートの末尾は、`/` を含まない 1 つの名前（`.` と `..` は git が断るので除く）
        !template.ends_with("{name}")
            || matches!(branch, "." | "..")
            || out.file_name().is_some_and(|leaf| *leaf == *branch.replace('/', "-")),
    ],
)]
pub fn place(template: &str, repo: &Path, branch: &str, home: &Path) -> PathBuf {
    let repo_name = repo.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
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

/// `git worktree list --porcelain` の出力で、`branch` を取り出している worktree。detached や別のブランチは数えない。
pub fn checked_out_at(porcelain: &str, branch: &str) -> Option<PathBuf> {
    let wanted = format!("refs/heads/{branch}");
    porcelain.split("\n\n").find_map(|entry| {
        let field = |name: &str| entry.lines().find_map(|line| line.strip_prefix(name)?.strip_prefix(' '));
        if field("branch")? != wanted {
            return None;
        }
        field("worktree").map(PathBuf::from)
    })
}

/// `git worktree list --porcelain` の 1 項目（Open worktree の選択肢）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkout {
    pub path: PathBuf,
    /// 取り出しているブランチ。detached HEAD なら `None`。
    pub branch: Option<String>,
}

/// `git worktree list --porcelain` の、開けるチェックアウト（並びは git のまま。先頭がメインのチェックアウト）。
/// bare の項目（作業ツリーがない）と、prunable の項目（ディレクトリが消えた）は除く。
pub fn checkouts(porcelain: &str) -> Vec<Checkout> {
    porcelain
        .split("\n\n")
        .filter_map(|entry| {
            let mut path = None;
            let mut branch = None;
            for line in entry.lines() {
                let (key, value) = line.split_once(' ').unwrap_or((line, ""));
                match key {
                    "worktree" => path = Some(PathBuf::from(value)),
                    "branch" => branch = Some(value.strip_prefix("refs/heads/").unwrap_or(value).to_string()),
                    "bare" | "prunable" => return None,
                    _ => {}
                }
            }
            Some(Checkout { path: path?, branch })
        })
        .collect()
}

/// `git for-each-ref --format=%(refname) refs/heads/<b> refs/remotes/origin/<b>` の出力に、ちょうどそのブランチがあるか。
/// `for-each-ref` は `/` の区切りまでの前方一致でも並べる（`refs/heads/feat` で `refs/heads/feat/login` も出る）ので、行ごとに比べる。
pub fn known_branch(refs: &str, branch: &str) -> bool {
    let (local, remote) = (format!("refs/heads/{branch}"), format!("refs/remotes/origin/{branch}"));
    refs.lines().map(str::trim).any(|line| line == local || line == remote)
}

/// git が断った理由。`fatal:` で始まる部分があればそこから行末まで、なければ全体。
/// kit は失敗を `exit <code>: <stderr の最初の行>` の形で渡す。
#[spec(ensures: |ref out| !error.contains("fatal:") || out.starts_with("fatal:"))]
pub fn refusal(error: &str) -> String {
    error.lines().find_map(|line| line.find("fatal:").map(|at| line[at..].trim_end().to_string())).unwrap_or_else(|| error.to_string())
}

/// `git worktree remove` が、変更か untracked のファイルがあるので断ったか（`--force` で消せる断り方か）。
/// git は C ロケールで走らせるので、英語の固定の文で見分ける。
pub fn refused_for_changes(error: &str) -> bool {
    error.contains("contains modified or untracked files")
}

/// `cwds`（ペインごとの cwd）のうち、`root` そのものか、その下にいるペイン。パスは成分ごとに比べる（`/t/xy` は `/t/x` の中ではない）。
#[spec(ensures: |ref ids| ids.iter().all(|id| cwds.get(id).is_some_and(|cwd| cwd.starts_with(root))))]
pub fn panes_inside(root: &Path, cwds: &BTreeMap<u32, PathBuf>) -> Vec<u32> {
    cwds.iter().filter(|(_, cwd)| cwd.starts_with(root)).map(|(id, _)| *id).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_template_expands_the_repository_the_branch_and_the_home_directory() {
        let expand = |template: &str| place(template, Path::new("/work/app"), "feat/x", Path::new("/home/u"));

        assert_eq!(expand("{repo}/.claude/worktrees/{name}"), Path::new("/work/app/.claude/worktrees/feat-x"));
        assert_eq!(expand("~/trees/{repoName}/{branch}"), Path::new("/home/u/trees/app/feat/x"));
        assert_eq!(expand(".wt/{branch}"), Path::new("/work/app/.wt/feat/x"), "a relative template starts from the repository");
        assert_eq!(expand("/abs/{name}"), Path::new("/abs/feat-x"));
    }

    #[test]
    fn a_dot_name_that_git_will_refuse_is_still_placed_without_a_panic() {
        // `validate_branch` は `.` と `..` を git に任せるので、置き場所は git が断る前に決まる
        for branch in [".", ".."] {
            assert!(place(DEFAULT_PATH, Path::new("/w/app"), branch, Path::new("/h")).is_absolute(), "{branch:?}");
        }
    }

    #[test]
    fn a_branch_with_a_slash_is_placed_under_a_dashed_name() {
        assert_eq!(place(DEFAULT_PATH, Path::new("/w/app"), "feat/login", Path::new("/h")), Path::new("/h/.worktrees/app/feat-login"));
    }

    #[test]
    fn a_branch_name_that_git_could_take_for_an_option_or_that_has_spaces_is_refused() {
        for name in ["feat/x", "a-b", "fix.1", "日本語"] {
            assert_eq!(validate_branch(name), Ok(()), "{name:?}");
        }
        for name in ["", " ", "-x", "--force", "a b", " a", "a ", "a\tb", "a\u{7}b"] {
            let refused = validate_branch(name);
            assert!(refused.as_ref().is_err_and(|reason| reason.starts_with("invalid branch name: ")), "{name:?}: {refused:?}");
        }
    }

    #[test]
    fn the_listing_gives_every_checkout_with_its_branch_but_not_a_bare_or_prunable_entry() {
        let text = "worktree /r\nHEAD a\nbranch refs/heads/main\n\nworktree /t/a b\nHEAD b\nbranch refs/heads/feat/x\n\n\
worktree /t/d\nHEAD c\ndetached\n\nworktree /t/gone\nHEAD d\nbranch refs/heads/g\nprunable gitdir file points to non-existent location\n\n\
worktree /srv/x.git\nbare\n";
        let found: Vec<(PathBuf, Option<String>)> = checkouts(text).into_iter().map(|c| (c.path, c.branch)).collect();
        assert_eq!(
            found,
            [
                (PathBuf::from("/r"), Some("main".to_string())),
                (PathBuf::from("/t/a b"), Some("feat/x".to_string())),
                (PathBuf::from("/t/d"), None),
            ]
        );
        assert!(checkouts("").is_empty());
    }

    #[test]
    fn the_worktree_that_has_the_branch_checked_out_is_found_in_the_porcelain_listing() {
        let text = "worktree /r\nHEAD aaa\nbranch refs/heads/main\n\nworktree /t/a b\nHEAD bbb\nbranch refs/heads/feat/x\n\nworktree /t/d\nHEAD ccc\ndetached\n";
        assert_eq!(checked_out_at(text, "feat/x"), Some(PathBuf::from("/t/a b")));
        assert_eq!(checked_out_at(text, "main"), Some(PathBuf::from("/r")));
        assert_eq!(checked_out_at(text, "feat"), None, "another branch, even one that starts the same");
        assert_eq!(checked_out_at(text, "ccc"), None, "a detached worktree has no branch");
        assert_eq!(checked_out_at("", "main"), None);
    }

    #[test]
    fn a_branch_is_known_only_when_its_own_ref_is_listed_not_one_below_it() {
        assert!(known_branch("refs/heads/feat\n", "feat"));
        assert!(known_branch("refs/remotes/origin/feat\n", "feat"));
        // `for-each-ref` は、`/` の区切りまでの前方一致でも並べる
        assert!(!known_branch("refs/heads/feat/login\nrefs/remotes/origin/feat/x\n", "feat"));
        assert!(!known_branch("refs/remotes/upstream/feat\n", "feat"), "only origin");
        assert!(!known_branch("", "feat"));
    }

    #[test]
    fn a_pane_is_inside_the_worktree_at_its_root_and_below_it_but_not_in_a_sibling_with_a_longer_name() {
        let cwds: BTreeMap<u32, PathBuf> =
            [(1, "/t/x"), (2, "/t/x/sub"), (3, "/t/xy"), (4, "/t"), (5, "/r/a")].map(|(id, cwd)| (id, PathBuf::from(cwd))).into();
        assert_eq!(panes_inside(Path::new("/t/x"), &cwds), [1, 2]);
        assert_eq!(panes_inside(Path::new("/t/x"), &BTreeMap::new()), Vec::<u32>::new());
    }

    #[test]
    fn only_a_refusal_for_modified_or_untracked_files_can_be_forced() {
        let changes = "fatal: '/t/x' contains modified or untracked files, use --force to delete it";
        assert!(refused_for_changes(changes));
        assert!(refused_for_changes(&format!("exit 128: {changes}")), "as the kit reports a failure");
        let others = ["exit 128: fatal: '/r/a' is a main working tree", "exit 128: fatal: '/t/x' is not a working tree", "failed (exit 1)"];
        for other in others {
            assert!(!refused_for_changes(other), "{other}");
        }
    }

    #[test]
    fn the_reason_git_refused_is_its_fatal_line() {
        assert_eq!(refusal("fatal: '/h/x' already exists"), "fatal: '/h/x' already exists");
        assert_eq!(refusal("exit 128: fatal: '/h/x' already exists"), "fatal: '/h/x' already exists", "as the kit reports a failure");
        assert_eq!(refusal("failed (exit 1)"), "failed (exit 1)", "without a fatal line, the whole error");
    }
}
