//! 作業ツリーのファイルは `FakeFiles` にある。「変更」は、HEAD のコミットのファイルと作業ツリーの差から求める
//! （インデックスは持たない）。ほかの worktree の中にあるファイルは、親の作業ツリーの変更に数えない。

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use agentctl::core::domain::worktree::Listed;
use agentctl::core::error::{Error, Kind, Result};
use agentctl::core::ports::files::Files;
use agentctl::core::ports::git::{Git, Repo};

use super::files::FakeFiles;

type Snapshot = BTreeMap<PathBuf, String>;

struct Commit {
    parent: Option<String>,
    snapshot: Snapshot,
}

#[derive(Clone)]
enum Head {
    Branch(String),
    Detached(String),
}

struct Worktree {
    path: PathBuf,
    head: Head,
}

struct Repository {
    commits: BTreeMap<String, Commit>,
    branches: BTreeMap<String, String>,
    remote_branches: BTreeMap<String, String>,
    origin_head: Option<String>,
    worktrees: Vec<Worktree>,
}

pub struct FakeGit {
    files: FakeFiles,
    repos: RefCell<Vec<Repository>>,
}

fn valid_branch_name(name: &str) -> bool {
    let forbidden = |c: char| c.is_control() || " ~^:?*[\\".contains(c);
    !(name.is_empty()
        || name == "HEAD"
        || name.starts_with('-')
        || name.ends_with('/')
        || name.ends_with('.')
        || name.contains("..")
        || name.contains("@{")
        || name.contains(forbidden)
        || name.split('/').any(|part| part.is_empty() || part.starts_with('.') || part.ends_with(".lock")))
}

fn ignores(patterns: &str, path: &Path) -> bool {
    let parts: Vec<String> = path.iter().map(|part| part.to_string_lossy().into_owned()).collect();
    patterns.lines().map(str::trim).filter(|line| !line.is_empty() && !line.starts_with('#')).any(|pattern| {
        match (pattern.strip_suffix('/'), pattern.strip_prefix("*.")) {
            (Some(dir), _) => parts[..parts.len() - 1].iter().any(|part| part == dir),
            (None, Some(extension)) => parts.last().is_some_and(|name| name.ends_with(&format!(".{extension}"))),
            (None, None) => parts.iter().any(|part| part == pattern),
        }
    })
}

impl Repository {
    fn main(&self) -> &Worktree {
        &self.worktrees[0]
    }

    fn head_sha(&self, worktree: &Worktree) -> Option<String> {
        match &worktree.head {
            Head::Branch(name) => self.branches.get(name).cloned(),
            Head::Detached(sha) => Some(sha.clone()),
        }
    }

    fn resolve(&self, reference: &str) -> Option<String> {
        if reference == "HEAD" {
            return self.head_sha(self.main());
        }
        [&self.branches, &self.remote_branches]
            .iter()
            .find_map(|refs| refs.get(reference))
            .cloned()
            .or_else(|| self.commits.contains_key(reference).then(|| reference.to_string()))
    }

    fn is_ancestor(&self, ancestor: &str, descendant: &str) -> bool {
        let mut at = Some(descendant.to_string());
        while let Some(sha) = at {
            if sha == ancestor {
                return true;
            }
            at = self.commits[&sha].parent.clone();
        }
        false
    }

    fn containing(&self, path: &Path) -> Option<&Worktree> {
        self.worktrees.iter().filter(|worktree| path.starts_with(&worktree.path)).max_by_key(|worktree| worktree.path.components().count())
    }

    fn checked_out_in(&self, branch: &str) -> bool {
        self.worktrees.iter().any(|worktree| matches!(&worktree.head, Head::Branch(name) if name == branch))
    }
}

impl FakeGit {
    pub fn new(files: &FakeFiles) -> Self {
        Self { files: files.clone(), repos: RefCell::new(Vec::new()) }
    }

    fn with_repo<T>(&self, dir: &Path, f: impl FnOnce(&mut Repository) -> T) -> Option<T> {
        let mut repos = self.repos.borrow_mut();
        repos.iter_mut().find(|repo| repo.worktrees.iter().any(|worktree| dir.starts_with(&worktree.path))).map(f)
    }

    fn with_main<T>(&self, main_root: &Path, f: impl FnOnce(&mut Repository) -> T) -> Result<T> {
        let mut repos = self.repos.borrow_mut();
        repos
            .iter_mut()
            .find(|repo| repo.main().path == main_root)
            .map(f)
            .ok_or_else(|| Error::process(format!("{} is not a git repository", main_root.display())))
    }

    fn tree(&self, repo: &Repository, worktree: &Worktree) -> (Snapshot, Vec<PathBuf>) {
        let patterns = self.files.text(&worktree.path.join(".gitignore")).unwrap_or_default();
        let (mut kept, mut ignored) = (Snapshot::new(), Vec::new());
        for (relative, text) in self.files.files_under(&worktree.path) {
            let owner = repo.containing(&worktree.path.join(&relative)).map(|owner| &owner.path);
            if owner != Some(&worktree.path) {
                continue;
            }
            if ignores(&patterns, &relative) {
                ignored.push(relative);
            } else {
                kept.insert(relative, text);
            }
        }
        (kept, ignored)
    }

    fn head_snapshot(repo: &Repository, worktree: &Worktree) -> Snapshot {
        repo.head_sha(worktree).map(|sha| repo.commits[&sha].snapshot.clone()).unwrap_or_default()
    }
}

impl FakeGit {
    pub fn init(&self, path: &Path, with_commit: bool) {
        self.files.mkdir_p(path).unwrap();
        let mut repo = Repository {
            commits: BTreeMap::new(),
            branches: BTreeMap::new(),
            remote_branches: BTreeMap::new(),
            origin_head: None,
            worktrees: vec![Worktree { path: path.to_path_buf(), head: Head::Branch("main".into()) }],
        };
        if with_commit {
            let snapshot: Snapshot = [(PathBuf::from("README.md"), "hello\n".to_string())].into();
            self.files.put(&path.join("README.md"), "hello\n");
            repo.commits.insert(Self::sha(0), Commit { parent: None, snapshot });
            repo.branches.insert("main".into(), Self::sha(0));
        }
        self.repos.borrow_mut().push(repo);
    }

    fn sha(n: usize) -> String {
        format!("{n:040x}")
    }

    pub fn add_origin(&self, main_root: &Path) {
        self.with_main(main_root, |repo| {
            let tip = repo.branches["main"].clone();
            repo.remote_branches.insert("origin/main".into(), tip);
            repo.origin_head = Some("origin/main".into());
        })
        .unwrap();
    }

    pub fn add_branch(&self, main_root: &Path, name: &str) {
        self.with_main(main_root, |repo| {
            let tip = repo.head_sha(repo.main()).expect("a commit");
            repo.branches.insert(name.to_string(), tip);
        })
        .unwrap();
    }

    pub fn commit_all(&self, dir: &Path) -> String {
        let (snapshot, parent, name) = {
            let repos = self.repos.borrow();
            let repo = repos.iter().find(|repo| repo.containing(dir).is_some()).expect("inside a repository");
            let worktree = repo.containing(dir).unwrap();
            (
                self.tree(repo, worktree).0,
                repo.head_sha(worktree),
                match &worktree.head {
                    Head::Branch(name) => Some(name.clone()),
                    Head::Detached(_) => None,
                },
            )
        };
        self.with_repo(dir, |repo| {
            let sha = Self::sha(repo.commits.len());
            repo.commits.insert(sha.clone(), Commit { parent, snapshot });
            let worktree = repo
                .worktrees
                .iter_mut()
                .filter(|worktree| dir.starts_with(&worktree.path))
                .max_by_key(|worktree| worktree.path.components().count())
                .unwrap();
            match name {
                Some(name) => {
                    repo.branches.insert(name, sha.clone());
                }
                None => worktree.head = Head::Detached(sha.clone()),
            }
            sha
        })
        .expect("inside a repository")
    }

    pub fn add_detached_worktree(&self, main_root: &Path, path: &Path) {
        let sha = self.with_main(main_root, |repo| repo.head_sha(repo.main()).expect("a commit")).unwrap();
        self.check_out(main_root, path, Head::Detached(sha));
    }

    fn check_out(&self, main_root: &Path, path: &Path, head: Head) {
        let snapshot = self
            .with_main(main_root, |repo| {
                let sha = match &head {
                    Head::Branch(name) => repo.branches[name].clone(),
                    Head::Detached(sha) => sha.clone(),
                };
                let snapshot = repo.commits[&sha].snapshot.clone();
                repo.worktrees.push(Worktree { path: path.to_path_buf(), head });
                snapshot
            })
            .unwrap();
        self.files.mkdir_p(path).unwrap();
        for (relative, text) in snapshot {
            self.files.put(&path.join(relative), &text);
        }
    }

    pub fn remote_tip(&self, main_root: &Path, name: &str) -> String {
        self.with_main(main_root, |repo| repo.remote_branches[name].clone()).unwrap()
    }

    pub fn branch_names(&self, main_root: &Path) -> Vec<String> {
        self.with_main(main_root, |repo| repo.branches.keys().cloned().collect()).unwrap()
    }
}

impl Git for FakeGit {
    fn repo(&self, cwd: &Path) -> Option<Repo> {
        if !self.files.is_dir(cwd) {
            return None;
        }
        self.with_repo(cwd, |repo| {
            let worktree = repo.containing(cwd)?;
            let branch = match &worktree.head {
                Head::Branch(name) => repo.branches.contains_key(name).then(|| name.clone()),
                Head::Detached(_) => None,
            };
            Some(Repo { toplevel: worktree.path.clone(), main_root: repo.main().path.clone(), branch })
        })
        .flatten()
    }

    fn commit_exists(&self, main_root: &Path, reference: &str) -> bool {
        !reference.starts_with('-') && self.with_main(main_root, |repo| repo.resolve(reference).is_some()).unwrap_or(false)
    }

    fn default_ref(&self, main_root: &Path) -> Option<String> {
        self.with_main(main_root, |repo| repo.origin_head.clone().filter(|reference| repo.resolve(reference).is_some())).ok().flatten()
    }

    fn head(&self, cwd: &Path) -> Result<String> {
        self.with_repo(cwd, |repo| repo.containing(cwd).and_then(|worktree| repo.head_sha(worktree)))
            .flatten()
            .ok_or_else(|| Error::process(format!("no HEAD commit in {}", cwd.display())))
    }

    fn branch_exists(&self, main_root: &Path, branch: &str) -> bool {
        self.with_main(main_root, |repo| repo.branches.contains_key(branch)).unwrap_or(false)
    }

    fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str, base: &str) -> Result<()> {
        if self.files.has_children(path) || self.files.text(path).is_some() {
            return Err(Error::process(format!("'{}' already exists", path.display())));
        }
        let created = self.with_main(main_root, |repo| {
            if repo.branches.contains_key(branch) {
                if repo.checked_out_in(branch) {
                    return Err(Error::new(Kind::Refused, format!("'{branch}' is already checked out")));
                }
                return Ok(());
            }
            if !valid_branch_name(branch) {
                return Err(Error::process(format!("'{branch}' is not a valid branch name")));
            }
            let tip = repo.resolve(base).ok_or_else(|| Error::process(format!("invalid reference: {base}")))?;
            repo.branches.insert(branch.to_string(), tip);
            Ok(())
        })?;
        created?;
        self.check_out(main_root, path, Head::Branch(branch.to_string()));
        Ok(())
    }

    fn changed_files(&self, worktree: &Path) -> Result<Vec<String>> {
        if !self.files.is_dir(worktree) {
            return Ok(Vec::new());
        }
        let repos = self.repos.borrow();
        let repo = repos
            .iter()
            .find(|repo| repo.worktrees.iter().any(|candidate| candidate.path == worktree))
            .ok_or_else(|| Error::process("not a worktree"))?;
        let target = repo.worktrees.iter().find(|candidate| candidate.path == worktree).unwrap();
        let (now, _) = self.tree(repo, target);
        let tracked = Self::head_snapshot(repo, target);
        let mut changed = BTreeSet::new();
        for (relative, text) in &now {
            if tracked.get(relative) == Some(text) {
                continue;
            }
            // 追跡しているファイルが 1 つもない最上位のディレクトリは、中身を並べず `dir/` と 1 行で出す
            let components: Vec<_> = relative.iter().collect();
            let untracked_dir = (1..components.len())
                .map(|depth| components[..depth].iter().collect::<PathBuf>())
                .find(|dir| !tracked.keys().any(|file| file.starts_with(dir)));
            changed.insert(match (tracked.contains_key(relative), untracked_dir) {
                (false, Some(dir)) => format!("{}/", dir.display()),
                _ => relative.display().to_string(),
            });
        }
        changed.extend(tracked.keys().filter(|relative| !now.contains_key(*relative)).map(|relative| relative.display().to_string()));
        Ok(changed.into_iter().collect())
    }

    fn ignored_count(&self, worktree: &Path) -> usize {
        let repos = self.repos.borrow();
        let Some(repo) = repos.iter().find(|repo| repo.worktrees.iter().any(|candidate| candidate.path == worktree)) else { return 0 };
        let target = repo.worktrees.iter().find(|candidate| candidate.path == worktree).unwrap();
        let tracked = Self::head_snapshot(repo, target);
        self.tree(repo, target).1.iter().filter(|relative| !tracked.contains_key(*relative)).count()
    }

    fn branch_merged(&self, main_root: &Path, branch: &str) -> Option<bool> {
        self.with_main(main_root, |repo| {
            let tip = repo.branches.get(branch)?;
            Some(repo.head_sha(repo.main()).is_some_and(|head| repo.is_ancestor(tip, &head)))
        })
        .ok()
        .flatten()
    }

    fn remove_worktree(&self, main_root: &Path, path: &Path, force: bool) -> Result<()> {
        let listed = self.worktrees(main_root)?;
        if listed.first().is_some_and(|main| main.path == path) {
            return Err(Error::process("cannot remove the main working tree"));
        }
        if listed.iter().all(|worktree| worktree.path != path) {
            return Err(Error::process(format!("'{}' is not a working tree", path.display())));
        }
        // ディレクトリが既に無いときは、登録だけを消す
        if self.files.is_dir(path) && !force && !self.changed_files(path)?.is_empty() {
            return Err(Error::process("contains modified or untracked files, use --force to delete it"));
        }
        self.files.remove_all(path);
        self.with_main(main_root, |repo| repo.worktrees.retain(|worktree| worktree.path != path))
    }

    fn delete_branch(&self, main_root: &Path, branch: &str, force: bool) -> Result<bool> {
        let merged = self.branch_merged(main_root, branch);
        self.with_main(main_root, |repo| {
            let current = matches!(&repo.main().head, Head::Branch(name) if name == branch);
            if current || !repo.branches.contains_key(branch) {
                return Ok(false);
            }
            if repo.checked_out_in(branch) {
                return Err(Error::process(format!("cannot delete branch '{branch}' used by a worktree")));
            }
            if !force && merged != Some(true) {
                return Err(Error::process(format!("the branch '{branch}' is not fully merged")));
            }
            repo.branches.remove(branch);
            Ok(true)
        })?
    }

    fn worktrees(&self, main_root: &Path) -> Result<Vec<Listed>> {
        self.with_main(main_root, |repo| {
            repo.worktrees
                .iter()
                .map(|worktree| Listed {
                    path: worktree.path.clone(),
                    branch: match &worktree.head {
                        Head::Branch(name) => Some(name.clone()),
                        Head::Detached(_) => None,
                    },
                })
                .collect()
        })
    }
}
