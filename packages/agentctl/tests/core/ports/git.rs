use std::path::{Path, PathBuf};

use crate::common::contract::git::{git_contract, GitHarness};
use crate::common::{FakeFiles, FakeGit};

struct FakeGitHarness {
    files: FakeFiles,
    git: FakeGit,
}

impl FakeGitHarness {
    fn new() -> Self {
        let files = FakeFiles::default();
        files.mkdir_p(Path::new("/t")).unwrap();
        Self { git: FakeGit::new(&files), files }
    }
}

impl GitHarness for FakeGitHarness {
    type G = FakeGit;
    type F = FakeFiles;
    fn git(&self) -> &FakeGit {
        &self.git
    }
    fn files(&self) -> &FakeFiles {
        &self.files
    }
    fn root(&self) -> PathBuf {
        PathBuf::from("/t")
    }
    fn init_repo(&self, path: &Path) {
        self.git.init(path, true);
    }
    fn init_empty_repo(&self, path: &Path) {
        self.git.init(path, false);
    }
    fn commit_all(&self, dir: &Path) {
        self.git.commit_all(dir);
    }
    fn add_origin(&self, main_root: &Path) {
        self.git.add_origin(main_root);
    }
    fn add_detached_worktree(&self, main_root: &Path, path: &Path) {
        self.git.add_detached_worktree(main_root, path);
    }
    fn delete_dir(&self, path: &Path) {
        self.files.remove_all(path);
    }
}

#[test]
fn the_fake_git_keeps_the_git_contract() {
    git_contract(FakeGitHarness::new);
}
