use std::path::{Path, PathBuf};

use agentctl::core::error::Kind;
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
    fn commit_all(&self, dir: &Path);
    fn add_origin(&self, main_root: &Path);
    fn add_detached_worktree(&self, main_root: &Path, path: &Path);
    fn delete_dir(&self, path: &Path);
}

fn repo_at<H: GitHarness>(h: &H, name: &str) -> PathBuf {
    let path = h.root().join(name);
    h.init_repo(&path);
    path
}

fn branches(h: &impl GitHarness, main: &Path) -> Vec<String> {
    let mut names: Vec<String> = h.git().worktrees(main).unwrap().into_iter().filter_map(|listed| listed.branch).collect();
    names.sort();
    names
}

pub fn git_contract<H: GitHarness>(make: impl Fn() -> H) {
    finds_the_repository(&make());
    resolves_references(&make());
    adds_worktrees(&make());
    reports_changes(&make());
    reports_merge_state(&make());
    removes_worktrees(&make());
    deletes_branches(&make());
    lists_worktrees(&make());
}

fn finds_the_repository<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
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
    git.add_worktree(&main, &wt, "feat", "HEAD").unwrap();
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
    assert!(git.head(&empty).is_err());
    assert!(!git.commit_exists(&empty, "HEAD"));
    assert_eq!(git.default_ref(&empty), None);
}

fn resolves_references<H: GitHarness>(h: &H) {
    let git = h.git();
    let main = repo_at(h, "r");
    let first = git.head(&main).unwrap();

    assert!(git.commit_exists(&main, "HEAD") && git.commit_exists(&main, "main") && git.commit_exists(&main, &first));
    assert!(!git.commit_exists(&main, "no-such-ref") && !git.commit_exists(&main, "-x"));

    assert_eq!(git.default_ref(&main), None);
    assert!(!git.commit_exists(&main, "origin/main"));
    h.add_origin(&main);
    assert_eq!(git.default_ref(&main).as_deref(), Some("origin/main"));
    assert!(git.commit_exists(&main, "origin/main"));

    h.files().write(&main.join("more"), "x").unwrap();
    h.commit_all(&main);
    assert_ne!(git.head(&main).unwrap(), first);
    assert!(git.commit_exists(&main, &first), "an older commit is still there");
    assert!(git.branch_exists(&main, "main"));
    assert!(!git.branch_exists(&main, "feat"));
}

fn adds_worktrees<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
    let first = git.head(&main).unwrap();
    files.write(&main.join("more"), "x").unwrap();
    h.commit_all(&main);
    let wt = main.join(".claude/worktrees/feat");

    git.add_worktree(&main, &wt, "feat", &first).unwrap();
    assert!(files.is_dir(&wt) && git.branch_exists(&main, "feat"));
    assert_eq!(git.head(&wt).unwrap(), first);
    assert_eq!(branches(h, &main), ["feat", "main"]);

    let other = main.join(".claude/worktrees/other");
    assert_eq!(git.add_worktree(&main, &other, "feat", "HEAD").unwrap_err().kind, Kind::Refused);
    assert_eq!(git.add_worktree(&main, &other, "main", "HEAD").unwrap_err().kind, Kind::Refused);
    assert!(!files.exists(&other));

    git.remove_worktree(&main, &wt, true).unwrap();
    git.add_worktree(&main, &wt, "feat", "HEAD").unwrap();
    assert_eq!(git.head(&wt).unwrap(), first);

    for name in ["a..b", "x.lock", "@{-1}", "bad name~1", "ctl\u{7}x", "-x", "a b", "tail.", "/lead", "a//b", "HEAD", "w~1", ".dot"] {
        let path = main.join(".claude/worktrees/bad");
        assert!(git.add_worktree(&main, &path, name, "HEAD").is_err(), "{name:?} is refused");
        assert!(!files.exists(&path) && !git.branch_exists(&main, name), "{name:?} left nothing");
    }
    assert!(git.add_worktree(&main, &other, "new", "no-such-ref").is_err());
    assert!(!git.branch_exists(&main, "new") && !files.exists(&other));
    files.write(&other.join("keep"), "x").unwrap();
    // （本物の git は、枝を先に作ってから失敗するので、枝が残るかどうかは決めない）
    assert!(git.add_worktree(&main, &other, "new", "HEAD").is_err());
    assert_eq!(files.read(&other.join("keep")).unwrap().as_deref(), Some("x"));
}

fn reports_changes<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
    let wt = main.join(".claude/worktrees/feat");
    git.add_worktree(&main, &wt, "feat", "HEAD").unwrap();

    assert_eq!(git.changed_files(&wt).unwrap(), Vec::<String>::new());
    assert_eq!(git.ignored_count(&wt), 0);
    assert_eq!(git.changed_files(&h.root().join("missing")).unwrap(), Vec::<String>::new());

    files.write(&wt.join("README.md"), "changed\n").unwrap();
    files.write(&wt.join("new.txt"), "x").unwrap();
    files.write(&wt.join("fresh/a.rs"), "x").unwrap();
    files.write(&wt.join("fresh/deeper/b.rs"), "x").unwrap();
    let mut changed = git.changed_files(&wt).unwrap();
    changed.sort();
    assert_eq!(changed, ["README.md", "fresh/", "new.txt"]);

    h.commit_all(&wt);
    assert_eq!(git.changed_files(&wt).unwrap(), Vec::<String>::new());

    files.write(&wt.join(".gitignore"), "target/\n").unwrap();
    h.commit_all(&wt);
    files.write(&wt.join("target/a.o"), "x").unwrap();
    files.write(&wt.join("target/b.o"), "x").unwrap();
    assert_eq!(git.changed_files(&wt).unwrap(), Vec::<String>::new());
    assert_eq!(git.ignored_count(&wt), 2);
    files.write(&wt.join("new2.txt"), "x").unwrap();
    assert_eq!(git.changed_files(&wt).unwrap(), ["new2.txt"]);
}

fn reports_merge_state<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
    let wt = main.join(".claude/worktrees/feat");
    git.add_worktree(&main, &wt, "feat", "HEAD").unwrap();

    assert_eq!(git.branch_merged(&main, "no-such-branch"), None);
    assert_eq!(git.branch_merged(&main, "feat"), Some(true));
    files.write(&wt.join("work"), "x").unwrap();
    h.commit_all(&wt);
    assert_eq!(git.branch_merged(&main, "feat"), Some(false));
    assert_eq!(git.branch_merged(&main, "main"), Some(true));
}

fn removes_worktrees<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
    let make = |name: &str| {
        let wt = main.join(".claude/worktrees").join(name);
        git.add_worktree(&main, &wt, name, "HEAD").unwrap();
        wt
    };
    let listed = || git.worktrees(&main).unwrap().into_iter().map(|listed| listed.path).collect::<Vec<_>>();

    let clean = make("clean");
    files.write(&clean.join(".gitignore"), "target/\n").unwrap();
    h.commit_all(&clean);
    files.write(&clean.join("target/a.o"), "x").unwrap();
    git.remove_worktree(&main, &clean, false).unwrap();
    assert!(!files.exists(&clean) && !listed().contains(&clean));

    let dirty = make("dirty");
    files.write(&dirty.join("scratch.txt"), "x").unwrap();
    assert!(git.remove_worktree(&main, &dirty, false).is_err());
    assert!(files.exists(&dirty.join("scratch.txt")) && listed().contains(&dirty));
    git.remove_worktree(&main, &dirty, true).unwrap();
    assert!(!files.exists(&dirty) && !listed().contains(&dirty));

    let gone = make("gone");
    h.delete_dir(&gone);
    git.remove_worktree(&main, &gone, false).unwrap();
    assert!(!listed().contains(&gone));

    assert!(git.remove_worktree(&main, &main, true).is_err());
    assert!(git.remove_worktree(&main, &h.root().join("elsewhere"), true).is_err());
    assert!(files.is_dir(&main));
}

fn deletes_branches<H: GitHarness>(h: &H) {
    let (git, files) = (h.git(), h.files());
    let main = repo_at(h, "r");
    let wt = main.join(".claude/worktrees/feat");
    git.add_worktree(&main, &wt, "feat", "HEAD").unwrap();

    assert!(git.delete_branch(&main, "feat", true).is_err());
    assert!(git.branch_exists(&main, "feat"));

    git.remove_worktree(&main, &wt, false).unwrap();
    assert!(git.delete_branch(&main, "feat", false).unwrap());
    assert!(!git.branch_exists(&main, "feat"));

    git.add_worktree(&main, &wt, "work", "HEAD").unwrap();
    files.write(&wt.join("w"), "x").unwrap();
    h.commit_all(&wt);
    git.remove_worktree(&main, &wt, false).unwrap();
    assert!(git.delete_branch(&main, "work", false).is_err());
    assert!(git.branch_exists(&main, "work"));
    assert!(git.delete_branch(&main, "work", true).unwrap());

    assert!(!git.delete_branch(&main, "main", true).unwrap());
    assert!(git.branch_exists(&main, "main"));
    assert!(!git.delete_branch(&main, "no-such-branch", true).unwrap());
}

fn lists_worktrees<H: GitHarness>(h: &H) {
    let git = h.git();
    let main = repo_at(h, "r");
    let feat = main.join(".claude/worktrees/feat");
    let detached = main.join(".claude/worktrees/detached");
    git.add_worktree(&main, &feat, "feat", "HEAD").unwrap();
    h.add_detached_worktree(&main, &detached);

    h.delete_dir(&feat);
    let listed = git.worktrees(&main).unwrap();
    assert_eq!((listed[0].path.clone(), listed[0].branch.clone()), (main.clone(), Some("main".to_string())));
    let mut rest: Vec<_> = listed[1..].iter().map(|entry| (entry.path.clone(), entry.branch.clone())).collect();
    rest.sort();
    assert_eq!(rest, [(detached, None), (feat, Some("feat".to_string()))]);
}
