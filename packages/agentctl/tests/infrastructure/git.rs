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

/// submodule、--separate-git-dir、bare のリポジトリと、それぞれの linked worktree。
struct Layouts {
    world: RealWorld,
}

impl Layouts {
    fn new() -> Self {
        let world = RealWorld::new();
        let root = world.root.clone();
        let sub = world.repo("sub");
        let sup = world.repo("super");
        git(&sup.path, &["-c", "protocol.file.allow=always", "submodule", "add", p(&sub.path), "s"]);
        git(&sup.path.join("s"), &["worktree", "add", "-b", "w", p(&root.join("swt"))]);
        git(&root, &["init", "-b", "main", "--separate-git-dir", p(&root.join("store.git")), "sep"]);
        commit_in(&root.join("sep"), "initial");
        git(&root.join("sep"), &["worktree", "add", "-b", "w", p(&root.join("sepwt"))]);
        git(&root, &["clone", "--bare", p(&sub.path), "proj/.bare"]);
        git(&root.join("proj/.bare"), &["worktree", "add", p(&root.join("proj/feat"))]);
        Self { world }
    }

    fn at(&self, path: &str) -> PathBuf {
        self.world.root.join(path)
    }
}

fn p(path: &Path) -> &str {
    path.to_str().unwrap()
}

#[test]
fn the_main_root_of_a_submodule_is_the_submodules_working_tree_from_its_main_and_its_linked_worktrees() {
    let layouts = Layouts::new();

    for place in ["super/s", "swt"] {
        let repo = RealGit.repo(&layouts.at(place)).unwrap();
        assert_eq!(repo.main_root, layouts.at("super/s"), "{place}");
        assert_eq!(repo.toplevel, layouts.at(place), "{place}");
    }
}

#[test]
fn a_repository_with_a_separate_git_dir_has_its_main_root_only_from_inside_the_main_worktree() {
    let layouts = Layouts::new();

    assert_eq!(RealGit.repo(&layouts.at("sep")).unwrap().main_root, layouts.at("sep"));
    // git dir にはメインの worktree の場所が残らないので、linked worktree からは誤ったパスを返さずに断る
    assert_eq!(RealGit.repo(&layouts.at("sepwt")), None);
}

#[test]
fn a_worktree_of_a_bare_repository_keeps_the_directory_holding_the_bare_repository_as_its_main_root() {
    let layouts = Layouts::new();

    assert_eq!(RealGit.repo(&layouts.at("proj/feat")).unwrap().main_root, layouts.at("proj"));
}

#[test]
fn the_main_worktree_of_a_submodule_is_not_removed() {
    let layouts = Layouts::new();
    let submodule = layouts.at("super/s");

    let output = layouts.world.binary(&["remove", "--json", "--path", p(&submodule)]).output().unwrap();

    let error: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["error"]["kind"], "invalid", "{error}");
    assert!(error["error"]["message"].as_str().unwrap().contains("main worktree"), "{error}");
    assert!(submodule.join(".git").exists());
}

/// `agentctl list` は 2 秒ごとに cwd ごとの `repo()` を呼ぶので、ふつうのリポジトリでは git の起動を増やさない。
#[test]
fn finding_the_repository_of_an_ordinary_repository_runs_git_once() {
    let world = RealWorld::new();
    let (repo, wt) = add_worktree(&world, "feat", "HEAD");
    let real_git = Command::new("sh").args(["-c", "command -v git"]).output().unwrap();
    let real_git = String::from_utf8_lossy(&real_git.stdout).trim().to_string();
    let log = world.root.join("git.log");
    let bin = world.root.join("counting-bin");
    std::fs::create_dir_all(&bin).unwrap();
    crate::common::real::script_in(&bin, "git", &format!("printf '%s\\n' \"$*\" >> '{}'\nexec '{real_git}' \"$@\"", log.display()));
    let path = format!("{}:{}", bin.display(), std::env::var("PATH").unwrap());

    for (place, refused) in [(&repo.path, true), (&wt, false)] {
        std::fs::remove_file(&log).ok();
        let output = world.binary(&["status-check", "--json", "--path", p(place)]).env("PATH", &path).output().unwrap();
        assert_eq!(!output.status.success(), refused, "{}", String::from_utf8_lossy(&output.stdout));

        let calls = std::fs::read_to_string(&log).unwrap();
        let finding: Vec<&str> =
            calls.lines().filter(|call| call.contains("--git-common-dir") || call.contains("--show-toplevel")).collect();
        assert_eq!(finding.len(), 1, "{}: {calls}", place.display());
    }
}
