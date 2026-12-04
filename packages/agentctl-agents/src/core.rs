pub mod badges;
pub mod cmd;
pub mod keys;
pub mod menu;
pub mod model;
pub mod path;
pub mod roles;
pub mod shep;

use std::path::PathBuf;

use agentctl_types::Split;
use zellij_plugin_kit::core::event::{Effect, Event};

use self::cmd::Cmd;
use self::model::Order;

#[derive(Debug, Clone, PartialEq)]
pub enum Incoming {
    Highlight {
        matched: String,
        cwd: PathBuf,
    },
    Cwd {
        pane_id: u32,
        cwd: Option<PathBuf>,
    },
    /// 自分のセッションに繋がっているクライアントの数。0 は、誰も見ていない背景のセッション。
    Attached {
        clients: usize,
    },
    Order(Option<Order>),
    /// キーバインドからの、新しいペイン。Claude が今いる worktree で開く。
    NewPane(Split),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Outgoing {
    LoadOrder,
    SaveOrder(Order),
    QueryCwd { pane_id: u32 },
    SetHighlights { pane_id: u32, cwd: PathBuf },
    Push { to: Vec<u32>, name: &'static str, json: String },
}

pub type Ev = Event<Cmd, Incoming>;
pub type Fx = Effect<Cmd, Outgoing>;

pub const WORKSPACES_WASM: &str = "zellij-workspaces.wasm";
