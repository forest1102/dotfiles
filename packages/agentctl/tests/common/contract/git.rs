use std::path::{Path, PathBuf};

use agentctl::core::ports::files::Files;
use agentctl::core::ports::git::{Git, Repo};

pub trait GitHarness {
    type G: Git;
    type F: Files;
    fn git(&self) -> &Self::G;
    fn files(&self) -> &Self::F;
    fn root(&self) -> PathBuf;
    fn init_repo(&self, path: &Path);
    fn init_empty_repo(&self, path: &Path);
    fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str);
    fn add_detached_worktree(&self, main_root: &Path, path: &Path);
}

pub fn git_contract<H: GitHarness>(make: impl Fn() -> H) {
    finds_the_repository(&make());
}

fn finds_the_repository<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = h.root().join("r");
    h.init_repo(&main);
    files.write(&main.join("sub/x"), "x").unwrap();
    let branch = Some("main".to_string());

    let expected = Repo { toplevel: main.clone(), main_root: main.clone(), branch: branch.clone() };
    assert_eq!(git.repo(&main), Some(expected.clone()));
    assert_eq!(git.repo(&main.join("sub")), Some(expected));

    let plain = h.root().join("plain");
    files.write(&plain.join("x"), "x").unwrap();
    assert_eq!(git.repo(&plain), None);
    assert_eq!(git.repo(&h.root().join("missing")), None);

    let wt = main.join(".claude/worktrees/feat");
    h.add_worktree(&main, &wt, "feat");
    files.write(&wt.join("deep/x"), "x").unwrap();
    let in_wt = Repo { toplevel: wt.clone(), main_root: main.clone(), branch: Some("feat".into()) };
    assert_eq!(git.repo(&wt), Some(in_wt.clone()));
    assert_eq!(git.repo(&wt.join("deep")), Some(in_wt));

    let detached = main.join(".claude/worktrees/detached");
    h.add_detached_worktree(&main, &detached);
    assert_eq!(git.repo(&detached).map(|repo| (repo.toplevel, repo.branch)), Some((detached, None)));

    let empty = h.root().join("empty");
    h.init_empty_repo(&empty);
    assert_eq!(git.repo(&empty).map(|repo| (repo.main_root, repo.branch)), Some((empty.clone(), None)));
}
