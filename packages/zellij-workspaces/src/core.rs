pub mod badges;
pub mod cmd;
pub mod keys;
pub mod model;
pub mod roles;
pub mod tree;

use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Effect, Event};

use self::cmd::Cmd;

#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Badges(Badges),
    Repos(std::collections::BTreeMap<u64, std::path::PathBuf>),
    Cwd { pane_id: u32, cwd: std::path::PathBuf },
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outgoing {
    QueryCwd { pane_id: u32 },
    PushRepos { to: Vec<u32>, json: String },
    SwitchSessionWithLayout { name: String, cwd: Option<std::path::PathBuf>, layout: String },
}

pub type Ev = Event<Cmd, Incoming>;
pub type Fx = Effect<Cmd, Outgoing>;

pub mod pipes {
    pub const REPOS: &str = "workspaces-repos";
}

pub const WASM: &str = "zellij-workspaces.wasm";
