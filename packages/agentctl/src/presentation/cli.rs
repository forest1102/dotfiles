use std::ffi::OsString;
use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};

use crate::core::commands::{self as usecases, Request};

/// 引数を解釈する。使い方の誤りも、呼び出し側が機械的に読める `Error`（`invalid`）にする。
/// `--help` / `--version` は、そのまま表示して終了する。
pub fn parse<I, T>(args: I) -> std::result::Result<Cli, crate::core::error::Error>
where
    I: IntoIterator<Item = T>,
    T: Into<OsString> + Clone,
{
    Cli::try_parse_from(args).map_err(|error| {
        if error.use_stderr() {
            crate::core::error::Error::invalid(error.to_string().trim().to_string())
        } else {
            error.exit()
        }
    })
}

#[derive(Debug, Parser)]
#[command(name = "agentctl", version, about = "Per-project settings for Claude Code")]
pub struct Cli {
    /// Print results (and errors) as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Run Claude with the account of the directory's project.
    RunClaude(RunClaudeArgs),
    /// List known repositories.
    Projects,
    /// Print the configuration.
    Config,
    /// Manage the projects you added yourself.
    #[command(subcommand)]
    Project(ProjectCommand),
}

#[derive(Debug, Args)]
pub struct RunClaudeArgs {
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
    /// Arguments passed to claude.
    #[arg(last = true, allow_hyphen_values = true)]
    pub args: Vec<OsString>,
}

#[derive(Debug, Subcommand)]
pub enum ProjectCommand {
    /// Add a project (a directory); `--config-dir` also assigns it a Claude account.
    Add(ProjectAddArgs),
    /// Remove a project you added (Nix-provided ones cannot be removed).
    Remove(ProjectRemoveArgs),
    /// List the configured projects (Nix and yours).
    List,
}

#[derive(Debug, Args)]
pub struct ProjectAddArgs {
    #[arg(allow_hyphen_values = true)]
    pub path: PathBuf,
    #[arg(long, allow_hyphen_values = true)]
    pub config_dir: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct ProjectRemoveArgs {
    #[arg(allow_hyphen_values = true)]
    pub path: PathBuf,
}

impl From<Command> for Request {
    fn from(command: Command) -> Self {
        match command {
            Command::RunClaude(a) => Request::RunClaude(usecases::run_claude::Input { cwd: a.cwd, args: a.args }),
            Command::Projects => Request::Projects,
            Command::Config => Request::Config,
            Command::Project(ProjectCommand::Add(a)) => {
                Request::ProjectAdd(usecases::project::AddInput { path: a.path, config_dir: a.config_dir })
            }
            Command::Project(ProjectCommand::Remove(a)) => Request::ProjectRemove(usecases::project::RemoveInput { path: a.path }),
            Command::Project(ProjectCommand::List) => Request::ProjectList,
        }
    }
}
