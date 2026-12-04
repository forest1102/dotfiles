use std::path::{Path, PathBuf};
use std::process::Command;

use agentctl::core::ports::git::Git;
use agentctl::infrastructure::RealGit;

use crate::common::contract::git::{git_contract, GitHarness};
use crate::common::real::{commit_in, git, write, RealRepo, RealWorld};
use agentctl::infrastructure::RealFiles;

struct RealGitHarness {
    world: RealWorld,
}

impl GitHarness for RealGitHarness {
    type G = RealGit;
    type F = RealFiles;
    fn git(&self) -> &RealGit {
        &RealGit
    }
    fn files(&self) -> &RealFiles {
        &RealFiles
    }
    fn root(&self) -> PathBuf {
        self.world.root.clone()
    }
    fn init_repo(&self, path: &Path) {
        self.init_empty_repo(path);
        write(&path.join("README.md"), "hello\n");
        self.commit_all(path);
    }
    fn init_empty_repo(&self, path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        git(path, &["init", "-b", "main"]);
    }
    fn commit_all(&self, dir: &Path) {
        git(dir, &["add", "-A"]);
        commit_in(dir, "commit");
    }
    fn add_origin(&self, main_root: &Path) {
        let bare = main_root.with_extension("origin.git");
        std::fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare", "-b", "main"]);
        git(main_root, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(main_root, &["push", "origin", "main"]);
        git(main_root, &["remote", "set-head", "origin", "main"]);
    }
    fn add_detached_worktree(&self, main_root: &Path, path: &Path) {
        git(main_root, &["worktree", "add", "--detach", path.to_str().unwrap()]);
    }
    fn delete_dir(&self, path: &Path) {
        std::fs::remove_dir_all(path).unwrap();
    }
}

#[test]
fn the_real_git_keeps_the_git_contract() {
    git_contract(|| RealGitHarness { world: RealWorld::new() });
}

fn add_worktree(world: &RealWorld, name: &str, base: &str) -> (RealRepo, PathBuf) {
    let repo = world.repo("repo");
    let path = repo.path.join(".claude/worktrees").join(name);
    RealGit.add_worktree(&repo.path, &path, name, base).unwrap();
    (repo, path)
}

#[test]
fn the_repositorys_init_script_runs_in_the_new_worktree_with_the_branch_and_the_paths() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    write(
        &repo.path.join(".worktree/init.sh"),
        "printf '%s|%s|%s|%s' \"$WORKTREE_BRANCH\" \"$WORKTREE_PATH\" \"$WORKTREE_MAIN_ROOT\" \"$(pwd -P)\" > init-ran.txt\n",
    );
    let wt = repo.path.join(".claude/worktrees/feat");

    RealGit.add_worktree(&repo.path, &wt, "feat", "HEAD").unwrap();

    let ran = std::fs::read_to_string(wt.join("init-ran.txt")).unwrap();
    assert_eq!(ran, format!("feat|{}|{}|{}", wt.display(), repo.path.display(), wt.display()));
}

#[test]
fn a_failing_init_script_does_not_stop_the_worktree_from_being_created() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    write(&repo.path.join(".worktree/init.sh"), "exit 3\n");
    let wt = repo.path.join(".claude/worktrees/feat");

    RealGit.add_worktree(&repo.path, &wt, "feat", "HEAD").unwrap();

    assert!(wt.is_dir());
}

#[test]
fn a_new_branch_based_on_a_remote_tracking_branch_does_not_keep_its_upstream() {
    let world = RealWorld::new();
    let repo = world.repo("repo").with_origin();
    git(&repo.path, &["checkout", "-q", "-b", "feature/x"]);
    repo.commit("x");
    git(&repo.path, &["push", "-q", "-u", "origin", "feature/x"]);
    git(&repo.path, &["checkout", "-q", "main"]);

    RealGit.add_worktree(&repo.path, &repo.path.join(".claude/worktrees/mine"), "mine", "origin/feature/x").unwrap();

    // upstream が残ると、あとの `git push` が元の枝に向かってしまう
    let upstream = Command::new("git").args(["rev-parse", "--abbrev-ref", "mine@{upstream}"]).current_dir(&repo.path).output().unwrap();
    assert!(!upstream.status.success());
}

#[test]
fn a_branch_checked_out_elsewhere_is_refused_with_the_message_of_git() {
    let world = RealWorld::new();
    let (repo, _) = add_worktree(&world, "feat", "HEAD");

    let error = RealGit.add_worktree(&repo.path, &repo.path.join("other"), "feat", "HEAD").unwrap_err();

    assert_eq!(error.kind, agentctl::core::error::Kind::Refused);
    assert!(error.message.contains("feat"), "{}", error.message);
}

#[test]
fn files_with_quoted_names_are_listed_without_the_quotes() {
    let world = RealWorld::new();
    let (_, wt) = add_worktree(&world, "feat", "HEAD");
    write(&wt.join("new file.txt"), "x");

    assert_eq!(RealGit.changed_files(&wt).unwrap(), ["new file.txt"]);
}

#[test]
fn a_renamed_file_is_listed_once_by_its_new_path() {
    let world = RealWorld::new();
    let (_, wt) = add_worktree(&world, "feat", "HEAD");
    write(&wt.join("a b.txt"), "x\n");
    git(&wt, &["add", "a b.txt"]);
    commit_in(&wt, "add");
    git(&wt, &["mv", "a b.txt", "c d.txt"]);

    assert_eq!(RealGit.changed_files(&wt).unwrap(), ["c d.txt"]);
}

#[test]
fn a_path_with_japanese_or_quote_characters_is_listed_as_it_is() {
    let world = RealWorld::new();
    let (_, wt) = add_worktree(&world, "feat", "HEAD");
    write(&wt.join("日本語のファイル.txt"), "x");
    write(&wt.join("say \"hi\" \\ there.txt"), "x");

    let mut changed = RealGit.changed_files(&wt).unwrap();
    changed.sort();

    assert_eq!(changed, ["say \"hi\" \\ there.txt", "日本語のファイル.txt"]);
}

#[test]
fn an_untracked_directory_is_still_one_entry() {
    let world = RealWorld::new();
    let (_, wt) = add_worktree(&world, "feat", "HEAD");
    write(&wt.join("dd/a.txt"), "x");
    write(&wt.join("dd/b.txt"), "x");

    assert_eq!(RealGit.changed_files(&wt).unwrap(), ["dd/"]);
}
