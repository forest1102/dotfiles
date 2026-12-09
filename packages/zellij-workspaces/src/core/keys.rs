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
    /// 一覧の Claude の行。木の行と同じ選択に並ぶ。メニューの対象にもなる（別のプラグインのペインで開くので、JSON にして渡す）。
    Agent { session: String, pane_id: u32 },
}

impl RowKey {
    pub fn of_agent(agent: &crate::core::agents::Observation) -> Self {
        RowKey::Agent { session: agent.zellij_session.clone(), pane_id: agent.pane_id }
    }
}
