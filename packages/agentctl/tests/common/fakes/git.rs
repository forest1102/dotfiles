//! リポジトリの形（メインのルートと worktree、枝）だけを持つ。コミットや作業ツリーの変更は持たない。

use std::cell::RefCell;
use std::path::{Path, PathBuf};

use agentctl::core::ports::files::Files;
use agentctl::core::ports::git::{Git, Repo};

use super::files::FakeFiles;

struct Worktree {
    path: PathBuf,
    /// 枝に乗っていない（detached）ときは `None`。
    branch: Option<String>,
}

struct Repository {
    /// コミットが 1 つも無いリポジトリでは、HEAD の枝は決まらない。
    has_commit: bool,
    worktrees: Vec<Worktree>,
}

pub struct FakeGit {
    files: FakeFiles,
    repos: RefCell<Vec<Repository>>,
}

impl Repository {
    fn main(&self) -> &Worktree {
        &self.worktrees[0]
    }

    fn containing(&self, path: &Path) -> Option<&Worktree> {
        self.worktrees.iter().filter(|worktree| path.starts_with(&worktree.path)).max_by_key(|worktree| worktree.path.components().count())
    }
}

impl FakeGit {
    pub fn new(files: &FakeFiles) -> Self {
        Self { files: files.clone(), repos: RefCell::new(Vec::new()) }
    }

    pub fn init(&self, path: &Path, with_commit: bool) {
        self.files.mkdir_p(path).unwrap();
        if with_commit {
            self.files.put(&path.join("README.md"), "hello\n");
        }
        let main = Worktree { path: path.to_path_buf(), branch: with_commit.then(|| "main".to_string()) };
        self.repos.borrow_mut().push(Repository { has_commit: with_commit, worktrees: vec![main] });
    }

    pub fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str) {
        self.check_out(main_root, path, Some(branch.to_string()));
    }

    pub fn add_detached_worktree(&self, main_root: &Path, path: &Path) {
        self.check_out(main_root, path, None);
    }

    fn check_out(&self, main_root: &Path, path: &Path, branch: Option<String>) {
        let mut repos = self.repos.borrow_mut();
        let repo = repos.iter_mut().find(|repo| repo.main().path == main_root).expect("a repository");
        assert!(repo.has_commit, "a worktree needs a commit");
        repo.worktrees.push(Worktree { path: path.to_path_buf(), branch });
        self.files.mkdir_p(path).unwrap();
        self.files.put(&path.join("README.md"), "hello\n");
    }
}

impl Git for FakeGit {
    fn repo(&self, cwd: &Path) -> Option<Repo> {
        if !self.files.is_dir(cwd) {
            return None;
        }
        let repos = self.repos.borrow();
        let repo = repos.iter().find(|repo| repo.worktrees.iter().any(|worktree| cwd.starts_with(&worktree.path)))?;
        let worktree = repo.containing(cwd)?;
        Some(Repo { toplevel: worktree.path.clone(), main_root: repo.main().path.clone(), branch: worktree.branch.clone() })
    }
}
