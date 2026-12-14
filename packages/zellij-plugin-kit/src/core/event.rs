use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::de::DeserializeOwned;
use serde::Serialize;

use super::layout::{PaneRef, TabRef};
use super::popup::{MenuResult, MenuSpec};

pub mod pipes {
    pub const KEYBIND: &str = "keybind";
    pub const MENU_RESULT: &str = "menu_result";
    pub const MENU_FAILED: &str = "menu_failed";
}

/// 外部コマンド。引数と、結果を受け取るときの識別（context）は `Serialize` で決める。
pub trait Command: Serialize + DeserializeOwned {
    fn argv(&self) -> Vec<String>;
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Enter,
    Esc,
    Backspace,
    CtrlC,
    Char(char),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mouse {
    LeftClick { line: usize, col: usize, at_ms: u64 },
    RightClick { line: usize },
    ScrollUp,
    ScrollDown,
    /// ポインタが動いた（押していない）。スクロールの知らせには位置がないので、スクロールがどの領域のものかは、最後のポインタの行で決める。
    Hover { line: usize },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SidebarCmd {
    Collapse,
    NewWorktree,
    /// 今のタブのリポジトリの、既にある worktree を選んで開く（herdr の open_worktree）。
    OpenWorktree,
    Focus,
}

/// `Binding::actions` での、keybind の `MessagePlugin` の名前。Zellij はこれを `Action::KeybindPipe` にするので、KDL の名前とは違う。
/// どの plugin へ、どの payload を送るかは読めない（キーで見分ける）。
pub const MESSAGE_PLUGIN_ACTION: &str = "KeybindPipe";

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Keymap {
    pub mode: String,
    pub bindings: Vec<Binding>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Binding {
    pub key: String,
    pub actions: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Event<C, I> {
    Granted,
    Timer,
    /// 描画の大きさ。クリックの当たり判定が、描画と同じ行の並びを使うために、host が描く前に渡す。
    Resize {
        rows: usize,
        cols: usize,
    },
    Tabs(Vec<TabRef>),
    Panes(BTreeMap<usize, Vec<PaneRef>>),
    Mode {
        session: Option<String>,
        keymap: Keymap,
    },
    CmdDone {
        cmd: C,
        result: Result<String, String>,
    },
    Key(Key),
    Mouse(Mouse),
    Sidebar(SidebarCmd),
    MenuResult(MenuResult),
    MenuFailed,
    Ext(I),
}

#[derive(Debug, Clone, PartialEq)]
pub enum Effect<C, O> {
    Run(C),
    SetTimeout(f64),
    FocusTab { position: usize },
    FocusPane { pane_id: u32 },
    RenameTab { tab_id: u64, name: String },
    CloseTab { tab_id: u64 },
    NewTab { cwd: Option<PathBuf> },
    SetSelectable(bool),
    SetCollapsed(bool),
    FocusSelf,
    OpenPopup { spec: MenuSpec, origin: u32, url: String, line: usize, column: usize, width: usize, height: usize },
    MenuResult { origin: u32, result: MenuResult },
    MenuFailed { origin: u32 },
    ClosePopup,
    Ext(O),
}
