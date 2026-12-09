use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub toplevel: PathBuf,
    pub main_root: PathBuf,
    pub branch: Option<String>,
}

pub trait Git {
    /// `cwd` を含むリポジトリ。worktree の中からでもメインのルートを返す。
    fn repo(&self, cwd: &Path) -> Option<Repo>;
}
