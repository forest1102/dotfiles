use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use agentctl::core::error::{Error, Result};
use agentctl::core::ports::files::Files;

#[derive(Default)]
struct State {
    dirs: BTreeSet<PathBuf>,
    files: BTreeMap<PathBuf, String>,
    private: BTreeSet<PathBuf>,
    symlinks: BTreeMap<PathBuf, PathBuf>,
    foreign: BTreeSet<PathBuf>,
    /// 今のディレクトリ（`absolute` の基準）。既定は `/`。
    cwd: Option<PathBuf>,
    /// パスごとの `read` と `resolve` の回数（同じものを何度も読んでいないかを確かめる）。
    reads: BTreeMap<PathBuf, usize>,
    resolves: BTreeMap<PathBuf, usize>,
}

#[derive(Clone, Default)]
pub struct FakeFiles(Rc<RefCell<State>>);

fn failure(action: &str, path: &Path, why: &str) -> Error {
    Error::process(format!("failed to {action} {}: {why}", path.display()))
}

impl FakeFiles {
    pub fn mkdir_p(&self, path: &Path) -> Result<()> {
        let mut state = self.0.borrow_mut();
        for dir in path.ancestors().collect::<Vec<_>>().into_iter().rev() {
            if state.files.contains_key(dir) {
                return Err(failure("create", dir, "Not a directory"));
            }
            state.dirs.insert(dir.to_path_buf());
        }
        Ok(())
    }

    pub fn put(&self, path: &Path, text: &str) {
        self.write(path, text).expect("the file can be put");
    }

    pub fn text(&self, path: &Path) -> Option<String> {
        self.0.borrow().files.get(path).cloned()
    }

    pub fn remove_all(&self, path: &Path) {
        let mut state = self.0.borrow_mut();
        state.dirs.retain(|dir| !dir.starts_with(path));
        state.files.retain(|file, _| !file.starts_with(path));
    }

    pub fn files_under(&self, dir: &Path) -> Vec<(PathBuf, String)> {
        let state = self.0.borrow();
        state.files.iter().filter_map(|(file, text)| Some((file.strip_prefix(dir).ok()?.to_path_buf(), text.clone()))).collect()
    }

    pub fn symlink(&self, link: &Path, target: &Path) {
        self.0.borrow_mut().symlinks.insert(link.to_path_buf(), target.to_path_buf());
    }

    pub fn owned_by_someone_else(&self, dir: &Path) {
        self.mkdir_p(dir).unwrap();
        self.0.borrow_mut().foreign.insert(dir.to_path_buf());
    }

    fn followed(&self, path: &Path) -> PathBuf {
        let state = self.0.borrow();
        let mut resolved = PathBuf::new();
        for part in path.components() {
            match part {
                std::path::Component::CurDir => continue,
                std::path::Component::ParentDir => {
                    resolved.pop();
                    continue;
                }
                _ => resolved.push(part),
            }
            for _ in 0..16 {
                match state.symlinks.get(&resolved) {
                    Some(target) => resolved = target.clone(),
                    None => break,
                }
            }
        }
        resolved
    }

    pub fn set_cwd(&self, dir: &Path) {
        self.0.borrow_mut().cwd = Some(dir.to_path_buf());
    }

    pub fn is_private(&self, dir: &Path) -> bool {
        self.0.borrow().private.contains(dir)
    }

    pub fn reads_of(&self, path: &Path) -> usize {
        self.0.borrow().reads.get(path).copied().unwrap_or(0)
    }

    pub fn resolves_of(&self, path: &Path) -> usize {
        self.0.borrow().resolves.get(path).copied().unwrap_or(0)
    }
}

impl Files for FakeFiles {
    fn read(&self, path: &Path) -> Result<Option<String>> {
        *self.0.borrow_mut().reads.entry(path.to_path_buf()).or_default() += 1;
        let state = self.0.borrow();
        match state.files.get(path) {
            Some(text) => Ok(Some(text.clone())),
            None if state.dirs.contains(path) => Err(failure("read", path, "Is a directory")),
            None => Ok(None),
        }
    }

    fn write(&self, path: &Path, text: &str) -> Result<()> {
        if let Some(parent) = path.parent() {
            self.mkdir_p(parent)?;
        }
        let mut state = self.0.borrow_mut();
        if state.dirs.contains(path) {
            return Err(failure("replace", path, "Is a directory"));
        }
        state.files.insert(path.to_path_buf(), text.to_string());
        Ok(())
    }

    fn resolve(&self, path: &Path) -> Result<PathBuf> {
        *self.0.borrow_mut().resolves.entry(path.to_path_buf()).or_default() += 1;
        let resolved = self.followed(path);
        if self.exists(&resolved) {
            Ok(resolved)
        } else {
            Err(failure("resolve", path, "No such file or directory"))
        }
    }

    fn absolute(&self, path: &Path) -> Result<PathBuf> {
        let cwd = self.0.borrow().cwd.clone().unwrap_or_else(|| PathBuf::from("/"));
        Ok(cwd.join(path))
    }

    fn is_dir(&self, path: &Path) -> bool {
        let path = self.followed(path);
        path == Path::new("/") || self.0.borrow().dirs.contains(&path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.is_dir(path) || self.0.borrow().files.contains_key(&self.followed(path))
    }

    fn remove_file(&self, path: &Path) {
        self.0.borrow_mut().files.remove(path);
    }

    fn private_dir(&self, dir: &Path, _like: &Path) -> Result<()> {
        if self.0.borrow().foreign.contains(dir) {
            return Err(Error::invalid(format!("{} is not owned by you; refusing to use it", dir.display())));
        }
        self.mkdir_p(dir)?;
        self.0.borrow_mut().private.insert(dir.to_path_buf());
        Ok(())
    }
}

impl FakeFiles {
    pub fn has_children(&self, dir: &Path) -> bool {
        let state = self.0.borrow();
        state.files.keys().any(|file| file.starts_with(dir)) || state.dirs.iter().any(|other| other != dir && other.starts_with(dir))
    }
}
