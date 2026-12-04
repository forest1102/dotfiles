use std::path::PathBuf;

use agentctl_types::Observation;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct RowKey {
    pub session: String,
    pub pane_id: u32,
}

impl RowKey {
    pub fn of(agent: &Observation) -> Self {
        Self { session: agent.zellij_session.clone(), pane_id: agent.pane_id }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Row {
    Order,
    Agent(RowKey),
    /// shep の節の見出し。押すと shep の TUI を開く。
    ShepTitle,
    /// shep が動かしているもの（pid で区別する）。
    Shep(u32),
}

/// メニューの対象。メニューは別のプラグインのペインで開くので、JSON にして渡す。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum MenuTarget {
    Agent { session: String, pane_id: u32, cwd: PathBuf },
}
