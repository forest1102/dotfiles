//! agentctl とサイドバーが共有する型と規則。serde のみに依存し、wasm32-wasip1 でもビルドできる。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Working,
    Blocked,
    Idle,
    /// 画面から状態を決められなかった（規則に当たらない、読めない画面など）。
    #[default]
    Unknown,
}

impl AgentState {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Working => "●",
            Self::Blocked => "!",
            Self::Idle => "○",
            Self::Unknown => "?",
        }
    }
}

/// Zellij の中で動いている Claude のペイン 1 つ分。`agentctl list --json` の 1 件。
/// ペインとタブの ID は、その Zellij のセッションの中でだけ有効。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Observation {
    pub zellij_session: String,
    pub tab_id: u64,
    pub tab_name: String,
    pub pane_id: u32,
    pub cwd: PathBuf,
    pub branch: Option<String>,
    pub state: AgentState,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct StatusCheck {
    pub dirty: bool,
    /// 変更されたファイルのパス（先頭の数件だけ）。
    pub files: Vec<String>,
    /// .gitignore されたファイルの数。remove は worktree ごと消すため、件数だけ伝える。0 のときは出さない。
    #[serde(skip_serializing_if = "is_zero")]
    pub ignored: usize,
    /// ブランチが無い、または対象外のときは `None`。
    pub branch_merged: Option<bool>,
}

fn is_zero(count: &usize) -> bool {
    *count == 0
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
    pub path: PathBuf,
    pub name: String,
    pub config_dir: Option<PathBuf>,
    pub exists: bool,
}

mod call;
pub use call::{Call, Split};

pub mod worktree;

#[cfg(feature = "contract")]
pub mod contract;
