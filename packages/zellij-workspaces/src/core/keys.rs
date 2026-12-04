use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum RowKey {
    GroupsHeader,
    Group(String),
    Repo(PathBuf),
    /// リンクした worktree の行。値は worktree のルート。
    Worktree(PathBuf),
    Tab { session: Option<String>, id: u64 },
}
