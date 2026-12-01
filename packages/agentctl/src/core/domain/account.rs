use std::path::{Path, PathBuf};

use anodized::spec;

use super::config::{expand_home, Config, Project};

fn depth(project: &Project, home: &Path) -> usize {
    expand_home(&project.path, home).components().count()
}

/// アカウントを持つ登録のうち `keep` を満たすいちばん深いもの。同じ深さ（同じパス）では、先に並んだ Nix の設定が勝つ。
fn deepest<'a>(config: &'a Config, home: &Path, keep: impl Fn(&Path) -> bool) -> Option<&'a Project> {
    config.projects.iter().filter(|project| project.claude_config_dir.is_some() && keep(&expand_home(&project.path, home))).fold(
        None,
        |best: Option<&Project>, project| match best {
            Some(best) if depth(best, home) >= depth(project, home) => Some(best),
            _ => Some(project),
        },
    )
}

/// `place` と同じか、その上にある登録のうち、いちばん深いもの。
#[spec(
    ensures: |ref out| match out {
        Some(found) => {
            found.claude_config_dir.is_some()
                && place.starts_with(expand_home(&found.path, home))
                && config.projects.iter().filter(|other| other.claude_config_dir.is_some() && place.starts_with(expand_home(&other.path, home))).all(|other| depth(other, home) <= depth(found, home))
        }
        None => !config.projects.iter().any(|project| project.claude_config_dir.is_some() && place.starts_with(expand_home(&project.path, home))),
    },
)]
fn enclosing<'a>(config: &'a Config, place: &Path, home: &Path) -> Option<&'a Project> {
    deepest(config, home, |path| place.starts_with(path))
}

/// `cwd` を含み、`root`（worktree のルート）と同じかその下にある登録のうち、いちばん深いもの。
#[spec(
    ensures: |ref out| match out {
        Some(found) => {
            let path = expand_home(&found.path, home);
            found.claude_config_dir.is_some() && cwd.starts_with(&path) && path.starts_with(root)
        }
        None => true,
    },
)]
fn within_worktree<'a>(config: &'a Config, cwd: &Path, root: &Path, home: &Path) -> Option<&'a Project> {
    deepest(config, home, |path| cwd.starts_with(path) && path.starts_with(root))
}

/// 起動した場所（`cwd`）に対応する `CLAUDE_CONFIG_DIR`。`None` のときは変数を設定しない。
/// `repo` は、リポジトリの中なら（今の worktree のルート, メインのルート）。
///
/// リポジトリの中では、そのリポジトリの登録を、外の祖先（`~/.worktrees` や `~` など）の登録より優先する。
/// worktree はリポジトリの外に置けるので、外の祖先の登録がリポジトリのアカウントを隠してはならない。
/// 順は、(1) 今の worktree の中に登録したもの、(2) メインのルートで当たるもの、(3) `cwd` で当たるもの。
/// リポジトリの外では (3) だけ。
///
/// 既定の `~/.claude` でも、設定すると Claude Code は Keychain の項目名とグローバル設定の
/// 場所を変えてしまう。そのため、明示した既定が `~/.claude` と同じなら設定しない。
#[spec(
    ensures: |ref out| match out {
        // 返したアカウントは、cwd かリポジトリのルートで当たる登録のものか、明示した既定のもの
        Some(dir) => {
            let account = |project: &Project| project.claude_config_dir.as_deref().map(|account| expand_home(account, home));
            let from_project = config.projects.iter().any(|project| {
                account(project).as_ref() == Some(dir) && {
                    let path = expand_home(&project.path, home);
                    cwd.starts_with(&path) || repo.is_some_and(|(_, main_root)| main_root.starts_with(&path))
                }
            });
            from_project || (config.claude.default_config_dir.as_deref().map(|account| expand_home(account, home)).as_ref() == Some(dir) && *dir != home.join(".claude"))
        }
        None => true,
    },
)]
pub fn resolve(config: &Config, cwd: &Path, repo: Option<(&Path, &Path)>, home: &Path) -> Option<PathBuf> {
    let matched = match repo {
        Some((toplevel, main_root)) => within_worktree(config, cwd, toplevel, home)
            .or_else(|| enclosing(config, main_root, home))
            .or_else(|| enclosing(config, cwd, home)),
        None => enclosing(config, cwd, home),
    };
    if let Some(dir) = matched.and_then(|project| project.claude_config_dir.as_deref()) {
        return Some(expand_home(dir, home));
    }
    config.claude.default_config_dir.as_deref().map(|dir| expand_home(dir, home)).filter(|dir| *dir != home.join(".claude"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::domain::config::{Claude, Source};

    fn project(path: &str, account: Option<&str>, source: Source) -> Project {
        Project { path: path.into(), claude_config_dir: account.map(PathBuf::from), source }
    }

    fn nix(path: &str, account: &str) -> Project {
        project(path, Some(account), Source::Nix)
    }

    /// `repo` は（今の worktree のルート, メインのルート）。
    fn account(projects: Vec<Project>, cwd: &str, repo: Option<(&str, &str)>) -> Option<PathBuf> {
        let config = Config { projects, ..Config::default() };
        resolve(&config, Path::new(cwd), repo.map(|(top, main)| (Path::new(top), Path::new(main))), Path::new("/home/u"))
    }

    #[test]
    fn a_subdirectory_of_a_registered_directory_gets_its_account() {
        assert_eq!(account(vec![nix("/w/app", "/a")], "/w/app/src/deep", None), Some("/a".into()));
        assert_eq!(account(vec![nix("/w/app", "/a")], "/w/app/src", Some(("/w/app", "/w/app"))), Some("/a".into()));
    }

    #[test]
    fn a_directory_registered_inside_a_repository_covers_only_itself_and_what_is_under_it() {
        let projects = || vec![nix("/w/app/pkg", "/a")];

        assert_eq!(account(projects(), "/w/app/pkg/src", Some(("/w/app", "/w/app"))), Some("/a".into()));
        assert_eq!(account(projects(), "/w/app/other", Some(("/w/app", "/w/app"))), None);
    }

    #[test]
    fn a_parent_directory_registered_for_many_repositories_covers_the_repositories_under_it() {
        assert_eq!(account(vec![nix("/w/all", "/a")], "/w/all/repo/src", Some(("/w/all/repo", "/w/all/repo"))), Some("/a".into()));
    }

    #[test]
    fn a_directory_outside_git_matches_by_its_own_path() {
        assert_eq!(account(vec![nix("/w/notes", "/a")], "/w/notes/sub", None), Some("/a".into()));
        assert_eq!(account(vec![nix("/w/notes", "/a")], "/elsewhere", None), None);
    }

    #[test]
    fn a_worktree_outside_the_repository_gets_the_account_of_the_main_repository() {
        assert_eq!(account(vec![nix("/w/app", "/a")], "/trees/feat", Some(("/trees/feat", "/w/app"))), Some("/a".into()));
    }

    #[test]
    fn the_repository_wins_over_an_outer_directory_that_holds_its_worktrees() {
        let projects = vec![nix("/home/u/.worktrees", "/wt"), nix("/home/u/dotfiles", "/df")];

        let repo = Some(("/home/u/.worktrees/dotfiles/feat", "/home/u/dotfiles"));

        assert_eq!(account(projects, "/home/u/.worktrees/dotfiles/feat/src", repo), Some("/df".into()));
    }

    #[test]
    fn when_the_repository_is_not_registered_the_deepest_outer_directory_is_used() {
        let projects = || vec![nix("/home/u", "/home-acc"), nix("/home/u/.worktrees", "/wt-acc")];

        let outside = |cwd: &str| account(projects(), cwd, Some((cwd, "/w/app")));

        assert_eq!(outside("/home/u/.worktrees/x"), Some("/wt-acc".into()));
        assert_eq!(outside("/home/u/other/x"), Some("/home-acc".into()));
    }

    #[test]
    fn an_outer_directory_that_contains_the_main_repository_wins_over_a_deeper_one_that_only_holds_worktrees() {
        let projects = vec![nix("/home/u", "/home-acc"), nix("/home/u/.worktrees", "/wt-acc")];

        let repo = Some(("/home/u/.worktrees/x", "/home/u/dotfiles"));

        assert_eq!(account(projects, "/home/u/.worktrees/x", repo), Some("/home-acc".into()));
    }

    #[test]
    fn something_registered_inside_the_current_worktree_wins_over_the_main_repository() {
        let projects = vec![nix("/w/app", "/main"), nix("/trees/feat/pkg", "/pkg")];

        assert_eq!(account(projects, "/trees/feat/pkg/x", Some(("/trees/feat", "/w/app"))), Some("/pkg".into()));
    }

    #[test]
    fn an_outer_directory_is_used_when_the_repository_itself_is_not_registered() {
        assert_eq!(
            account(vec![nix("/home/u", "/home-acc")], "/home/u/.worktrees/x", Some(("/home/u/.worktrees/x", "/w/app"))),
            Some("/home-acc".into())
        );
    }

    #[test]
    fn names_are_compared_by_path_components_so_app_does_not_match_apple() {
        assert_eq!(account(vec![nix("/w/app", "/a")], "/w/apple", None), None);
        assert_eq!(account(vec![nix("/w/app", "/a")], "/w/apple/src", Some(("/w/apple", "/w/apple"))), None);
    }

    #[test]
    fn the_deepest_matching_registration_wins() {
        let projects = || vec![nix("/w", "/outer"), nix("/w/app", "/inner")];

        assert_eq!(account(projects(), "/w/app/src", None), Some("/inner".into()));
        assert_eq!(account(projects(), "/w/other", None), Some("/outer".into()));
    }

    #[test]
    fn when_nix_and_the_user_registered_the_same_path_nix_wins() {
        let projects = vec![nix("/w/app", "/nix"), project("/w/app", Some("/user"), Source::User)];

        assert_eq!(account(projects, "/w/app", None), Some("/nix".into()));
    }

    #[test]
    fn a_registration_without_an_account_is_not_counted_even_when_it_is_deeper() {
        let projects = vec![nix("/w", "/outer"), project("/w/app", None, Source::Nix)];

        assert_eq!(account(projects, "/w/app/src", None), Some("/outer".into()));
    }

    #[test]
    fn a_tilde_in_the_registered_path_and_the_account_means_the_home_directory() {
        assert_eq!(account(vec![nix("~/work/app", "~/.claude-app")], "/home/u/work/app/src", None), Some("/home/u/.claude-app".into()));
    }

    #[test]
    fn the_default_account_applies_when_nothing_matches_except_the_standard_one_which_is_never_set() {
        let with_default = |dir: &str| Config { claude: Claude { default_config_dir: Some(dir.into()) }, ..Config::default() };
        let home = Path::new("/home/u");

        assert_eq!(resolve(&with_default("/shared"), Path::new("/x"), None, home), Some("/shared".into()));
        assert_eq!(resolve(&with_default("~/.claude"), Path::new("/x"), None, home), None);
    }
}
