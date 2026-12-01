use std::path::{Path, PathBuf};

use crate::core::domain::worktree::Listed;
use crate::core::error::Result;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Repo {
    pub toplevel: PathBuf,
    pub main_root: PathBuf,
    pub branch: Option<String>,
}

pub trait Git {
    /// `cwd` を含むリポジトリ。worktree の中からでもメインのルートを返す。
    fn repo(&self, cwd: &Path) -> Option<Repo>;
    fn commit_exists(&self, main_root: &Path, reference: &str) -> bool;
    /// `origin/HEAD` の指す先（例: `origin/main`）。解決できなければ `None`。
    fn default_ref(&self, main_root: &Path) -> Option<String>;
    fn head(&self, cwd: &Path) -> Result<String>;
    fn branch_exists(&self, main_root: &Path, branch: &str) -> bool;
    /// `path` に worktree を作る（`.worktree/init.sh` があれば実行する）。枝がなければ `base` から作る。
    /// 別の worktree が使っている枝は `Refused`（git のメッセージつき）。
    fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str, base: &str) -> Result<()>;
    /// 変更のある、または追跡されていないファイル（`.gitignore` されたものは除く）。
    fn changed_files(&self, worktree: &Path) -> Result<Vec<String>>;
    fn ignored_count(&self, worktree: &Path) -> usize;
    /// `git branch -d` が通る（メインの HEAD に取り込み済み）か。枝が無ければ `None`。
    fn branch_merged(&self, main_root: &Path, branch: &str) -> Option<bool>;
    fn remove_worktree(&self, main_root: &Path, path: &Path, force: bool) -> Result<()>;
    /// メインに取り出している枝は消さず、`false` を返す。
    fn delete_branch(&self, main_root: &Path, branch: &str, force: bool) -> Result<bool>;
    /// git が一覧する worktree（ディレクトリが消えたものも含む）。
    fn worktrees(&self, main_root: &Path) -> Result<Vec<Listed>>;
}
