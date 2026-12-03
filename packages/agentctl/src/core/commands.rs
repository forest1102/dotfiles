pub mod config;
pub mod group;
pub mod launch;
mod layout;
pub mod list;
pub mod new_pane;
pub mod open;
pub mod pane_cwd;
pub mod project;
pub mod projects;
pub mod remove;
pub mod run_claude;
pub mod status_check;
pub mod workspace;

use std::path::Path;

use agentctl_types::Observation;
use serde::Serialize;
use serde_json::Value;

use crate::core::domain::layout::{self as kdl, Plugins};
use crate::core::error::{Error, Kind, Result};
use crate::core::ports::claude::Claude;
use crate::core::ports::clock::Clock;
use crate::core::ports::editor::Editor;
use crate::core::ports::files::Files;
use crate::core::ports::git::Git;
use crate::core::ports::jobs::Jobs;
use crate::core::ports::stdin::Stdin;
use crate::core::ports::zellij::Zellij;

pub struct Ctx<'a> {
    pub git: &'a dyn Git,
    pub zellij: &'a dyn Zellij,
    pub clock: &'a dyn Clock,
    pub claude: &'a dyn Claude,
    pub editor: &'a dyn Editor,
    pub files: &'a dyn Files,
    pub home: &'a Path,
    pub socket_dir: &'a Path,
    pub config_file: &'a Path,
    pub workspaces_wasm: &'a Path,
    pub agents_wasm: &'a Path,
    /// レイアウトのペインのコマンド。PATH から探す名前（テストでは差し替える）。
    pub self_cmd: &'a str,
    /// 環境変数 `CLAUDE_CONFIG_DIR`。設定済みなら、プロジェクトの設定より優先する。
    pub claude_config_dir: Option<&'a Path>,
    /// 環境変数 `ZELLIJ_SESSION_NAME`、`ZELLIJ_PANE_ID`（Zellij のペインの中にいるときだけ）。
    pub zellij_session: Option<&'a str>,
    pub zellij_pane: Option<&'a str>,
    /// Claude の今いるディレクトリの記録などを置く場所（`$XDG_STATE_HOME/agentctl`）。
    pub state_dir: &'a Path,
    pub stdin: &'a dyn Stdin,
    pub jobs: &'a dyn Jobs,
    /// 環境に pane-cwd の目印がある（外側の `claude` が、すでに hooks を付けている）。
    pub hooked_pane: Option<&'a str>,
    /// Claude のペインのシェル（Claude が終わったらこれに戻る）。Zellij の `default_shell` と同じ文字列にする（`AGENTCTL_SHELL`）。
    /// 保存したセッションの再開で、このコマンドは素のシェルのペインとして復元される。
    pub shell: &'a str,
}

/// 1 回の呼び出しが頼む操作。コマンドラインの形（フラグの名前、`--json`）は、presentation が受け持つ。
pub enum Request {
    Launch(launch::Input),
    Workspace(workspace::Input),
    RunClaude(run_claude::Input),
    Remove(remove::Input),
    StatusCheck(status_check::Input),
    Open(open::Input),
    NewPane(new_pane::Input),
    PaneCwd(pane_cwd::Input),
    List,
    Projects,
    Config(config::Input),
    Layout,
    GroupNew(group::NewInput),
    GroupList,
    GroupRemove(group::RemoveInput),
    ProjectAdd(project::AddInput),
    ProjectRemove(project::RemoveInput),
    ProjectList,
}

#[derive(Debug)]
pub enum Output {
    Json(Value),
    Text(String),
    Observations(Vec<Observation>),
}

impl Output {
    pub fn of<T: Serialize>(value: &T) -> Result<Self> {
        serde_json::to_value(value).map(Self::Json).map_err(|error| Error::invalid(format!("failed to serialize output: {error}")))
    }
}

pub fn run(ctx: &Ctx, request: Request) -> Result<Output> {
    match request {
        Request::Launch(input) => launch::run(ctx, &input),
        Request::Workspace(input) => workspace::run(ctx, &input),
        Request::RunClaude(input) => run_claude::run(ctx, input),
        Request::Remove(input) => remove::run(ctx, &input),
        Request::StatusCheck(input) => status_check::run(ctx, &input),
        Request::Open(input) => open::run(ctx, &input),
        Request::NewPane(input) => new_pane::run(ctx, &input),
        Request::PaneCwd(input) => Ok(pane_cwd::run(ctx, input)),
        Request::List => list::run(ctx),
        Request::Projects => projects::run(ctx),
        Request::Config(input) => config::run(ctx, &input),
        Request::Layout => layout::run(ctx),
        Request::GroupNew(input) => group::new(ctx, &input),
        Request::GroupList => group::list(ctx),
        Request::GroupRemove(input) => group::remove(ctx, &input),
        Request::ProjectAdd(input) => project::add(ctx, &input),
        Request::ProjectRemove(input) => project::remove(ctx, &input),
        Request::ProjectList => project::list(ctx),
    }
}

impl Ctx<'_> {
    pub fn plugins(&self) -> Plugins<'_> {
        Plugins { workspaces: self.workspaces_wasm.to_str().unwrap_or_default(), agents: self.agents_wasm.to_str().unwrap_or_default() }
    }
}

fn open_tab(ctx: &Ctx, name: &str, dir: &Path, nvim_socket: Option<&Path>, focus: bool) -> Result<Option<u64>> {
    let dir_arg = dir.to_string_lossy();
    let socket = nvim_socket.map(|socket| socket.to_string_lossy());
    let layout = kdl::tab(&ctx.plugins(), ctx.self_cmd, &["run-claude", "--cwd", &dir_arg, "--then-shell"], &dir_arg, socket.as_deref());
    ctx.zellij.new_tab(name, dir, &layout, focus)
}

fn require_zellij(ctx: &Ctx) -> Result<()> {
    if ctx.zellij.active() {
        Ok(())
    } else {
        Err(Error::new(Kind::NotInZellij, "this command must run inside a Zellij session (ZELLIJ is not set)"))
    }
}
