pub mod config;
pub mod project;
pub mod projects;
pub mod run_claude;

use std::path::Path;

use serde::Serialize;
use serde_json::Value;

use crate::core::error::{Error, Result};
use crate::core::ports::claude::Claude;
use crate::core::ports::files::Files;
use crate::core::ports::git::Git;

pub struct Ctx<'a> {
    pub git: &'a dyn Git,
    pub claude: &'a dyn Claude,
    pub files: &'a dyn Files,
    pub home: &'a Path,
    pub config_file: &'a Path,
    /// 環境変数 `CLAUDE_CONFIG_DIR`。設定済みなら、プロジェクトの設定より優先する。
    pub claude_config_dir: Option<&'a Path>,
}

/// 1 回の呼び出しが頼む操作。コマンドラインの形（フラグの名前、`--json`）は、presentation が受け持つ。
pub enum Request {
    RunClaude(run_claude::Input),
    Projects,
    Config,
    ProjectAdd(project::AddInput),
    ProjectRemove(project::RemoveInput),
    ProjectList,
}

#[derive(Debug)]
pub enum Output {
    Json(Value),
}

impl Output {
    pub fn of<T: Serialize>(value: &T) -> Result<Self> {
        serde_json::to_value(value).map(Self::Json).map_err(|error| Error::invalid(format!("failed to serialize output: {error}")))
    }
}

pub fn run(ctx: &Ctx, request: Request) -> Result<Output> {
    match request {
        Request::RunClaude(input) => run_claude::run(ctx, input),
        Request::Projects => projects::run(ctx),
        Request::Config => config::run(ctx),
        Request::ProjectAdd(input) => project::add(ctx, &input),
        Request::ProjectRemove(input) => project::remove(ctx, &input),
        Request::ProjectList => project::list(ctx),
    }
}
