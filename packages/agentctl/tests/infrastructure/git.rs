use std::path::{Path, PathBuf};

use agentctl::core::ports::git::Git;
use agentctl::infrastructure::RealGit;

use crate::common::contract::git::{git_contract, GitHarness};
use crate::common::p;
use crate::common::real::{commit_in, git, write, RealWorld};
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
        git(path, &["add", "-A"]);
        commit_in(path, "commit");
    }
    fn init_empty_repo(&self, path: &Path) {
        std::fs::create_dir_all(path).unwrap();
        git(path, &["init", "-b", "main"]);
    }
    fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str) {
        git(main_root, &["worktree", "add", "-b", branch, path.to_str().unwrap()]);
    }
    fn add_detached_worktree(&self, main_root: &Path, path: &Path) {
        git(main_root, &["worktree", "add", "--detach", path.to_str().unwrap()]);
    }
}

#[test]
fn the_real_git_keeps_the_git_contract() {
    git_contract(|| RealGitHarness { world: RealWorld::new() });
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
