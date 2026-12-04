use std::ffi::OsString;
use std::path::PathBuf;

use agentctl_types::Split;
use clap::{Args, Parser, Subcommand, ValueEnum};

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
#[command(name = "agentctl", version, about = "Agent launcher backend: worktree + Zellij tab + Claude")]
pub struct Cli {
    /// Print results (and errors) as JSON.
    #[arg(long, global = true)]
    pub json: bool,
    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Create a worktree and open a Zellij tab running Claude in it.
    Launch(LaunchArgs),
    /// Open a plain workspace tab (sidebar + Claude) for a directory.
    Workspace(WorkspaceArgs),
    /// Run Claude with the account of the directory's project.
    RunClaude(RunClaudeArgs),
    /// Remove a worktree and, if asked, its branch.
    Remove(RemoveArgs),
    /// Report uncommitted files and merge state before `remove`.
    StatusCheck(PathArgs),
    /// Open PATH[:LINE[:COL]] in a Neovim running in a Zellij pane (started with `--listen`).
    Open(OpenArgs),
    /// Open a terminal pane (a split of --pane) in the directory Claude is working in.
    NewPane(NewPaneArgs),
    /// Hook entry points that keep track of the directory Claude is working in (used by `run-claude`).
    #[command(subcommand)]
    PaneCwd(PaneCwdCommand),
    /// List the Claude panes running in Zellij.
    List,
    /// List known repositories.
    Projects,
    /// Print the merged configuration for a directory.
    Config(ConfigArgs),
    /// Print a Zellij layout.
    Layout(LayoutArgs),
    /// Manage groups (Zellij sessions).
    #[command(subcommand)]
    Group(GroupCommand),
    /// Manage the projects you added yourself.
    #[command(subcommand)]
    Project(ProjectCommand),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Target {
    /// Branch off the default branch.
    New,
    /// Branch off the current HEAD of `--cwd`.
    Child,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, ValueEnum)]
pub enum Direction {
    Right,
    Down,
}

#[derive(Debug, Args)]
pub struct NewPaneArgs {
    #[arg(long, value_enum)]
    pub direction: Direction,
    /// The terminal pane to split; its recorded directory is used (none: no record).
    #[arg(long)]
    pub pane: Option<u32>,
    /// The Zellij session; defaults to `$ZELLIJ_SESSION_NAME`.
    #[arg(long, allow_hyphen_values = true)]
    pub session: Option<String>,
    /// The directory to use when Claude's is unknown.
    #[arg(long, allow_hyphen_values = true)]
    pub fallback_cwd: Option<PathBuf>,
}

#[derive(Debug, Subcommand)]
pub enum PaneCwdCommand {
    /// Record the `cwd` of the hook input (JSON on stdin) for this pane. Always exits 0.
    Record,
    /// Forget this pane's record. Always exits 0.
    Forget,
}

#[derive(Debug, Args)]
pub struct PathArgs {
    /// A directory inside the worktree.
    #[arg(long, allow_hyphen_values = true)]
    pub path: PathBuf,
}

#[derive(Debug, Args)]
pub struct LaunchArgs {
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
    #[arg(long, value_enum)]
    pub target: Target,
    #[arg(long, allow_hyphen_values = true)]
    pub branch: String,
    /// Base ref; overrides the default of `new` and `child`.
    #[arg(long, allow_hyphen_values = true)]
    pub base: Option<String>,
    #[arg(long)]
    pub focus: bool,
}

#[derive(Debug, Args)]
pub struct WorkspaceArgs {
    #[arg(long, allow_hyphen_values = true)]
    pub repo: PathBuf,
    #[arg(long)]
    pub focus: bool,
}

#[derive(Debug, Args)]
pub struct RunClaudeArgs {
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
    /// Run claude as the terminal's foreground job and, when it ends, become `$AGENTCTL_SHELL` (the pane then is a plain shell).
    #[arg(long)]
    pub then_shell: bool,
    /// Arguments passed to claude.
    #[arg(last = true, allow_hyphen_values = true)]
    pub args: Vec<OsString>,
}

#[derive(Debug, Args)]
pub struct RemoveArgs {
    /// A directory inside the worktree.
    #[arg(long, allow_hyphen_values = true)]
    pub path: PathBuf,
    /// Remove with uncommitted changes; delete an unmerged branch.
    #[arg(long)]
    pub force: bool,
    #[arg(long)]
    pub delete_branch: bool,
}

#[derive(Debug, Args)]
pub struct OpenArgs {
    #[arg(long, allow_hyphen_values = true)]
    pub path: String,
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
}

#[derive(Debug, Args)]
pub struct ConfigArgs {
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
}

#[derive(Debug, Subcommand)]
pub enum GroupCommand {
    /// Create a group (a Zellij session with the workspace layout) without attaching to it.
    New(GroupNewArgs),
    /// List the groups with the number of agents in each.
    List,
    /// Delete a group (kills the session).
    Remove(GroupRemoveArgs),
}

#[derive(Debug, Args)]
pub struct GroupNewArgs {
    pub name: String,
    /// The directory the group starts in.
    #[arg(long, default_value = ".")]
    pub cwd: PathBuf,
    /// Move the current Zellij client to the new group.
    #[arg(long)]
    pub switch: bool,
}

#[derive(Debug, Args)]
pub struct GroupRemoveArgs {
    pub name: String,
    /// Remove even if the group has running agents.
    #[arg(long)]
    pub force: bool,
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

/// 出せるレイアウトはセッションの既定の 1 つだけなので、`--default` は必須の指定として受け付けるだけで、値は読まない。
#[derive(Debug, Args)]
#[command(arg(
    clap::Arg::new("default")
        .long("default")
        .required(true)
        .action(clap::ArgAction::SetTrue)
        .help("The session's default layout (frame for every tab)")
))]
pub struct LayoutArgs {}

impl From<Target> for usecases::launch::Target {
    fn from(target: Target) -> Self {
        match target {
            Target::New => Self::New,
            Target::Child => Self::Child,
        }
    }
}

impl From<Direction> for Split {
    fn from(direction: Direction) -> Self {
        match direction {
            Direction::Right => Self::Right,
            Direction::Down => Self::Down,
        }
    }
}

impl From<Command> for Request {
    fn from(command: Command) -> Self {
        match command {
            Command::Launch(a) => Request::Launch(usecases::launch::Input {
                cwd: a.cwd,
                target: a.target.into(),
                branch: a.branch,
                base: a.base,
                focus: a.focus,
            }),
            Command::Workspace(a) => Request::Workspace(usecases::workspace::Input { repo: a.repo, focus: a.focus }),
            Command::RunClaude(a) => Request::RunClaude(usecases::run_claude::Input { cwd: a.cwd, args: a.args, then_shell: a.then_shell }),
            Command::Remove(a) => Request::Remove(usecases::remove::Input { path: a.path, force: a.force, delete_branch: a.delete_branch }),
            Command::StatusCheck(a) => Request::StatusCheck(usecases::status_check::Input { path: a.path }),
            Command::Open(a) => Request::Open(usecases::open::Input { path: a.path, cwd: a.cwd }),
            Command::NewPane(a) => Request::NewPane(usecases::new_pane::Input {
                split: a.direction.into(),
                pane: a.pane,
                session: a.session,
                fallback_cwd: a.fallback_cwd,
            }),
            Command::PaneCwd(command) => Request::PaneCwd(usecases::pane_cwd::Input {
                action: match command {
                    PaneCwdCommand::Record => usecases::pane_cwd::Action::Record,
                    PaneCwdCommand::Forget => usecases::pane_cwd::Action::Forget,
                },
            }),
            Command::List => Request::List,
            Command::Projects => Request::Projects,
            Command::Config(a) => Request::Config(usecases::config::Input { cwd: a.cwd }),
            Command::Layout(_) => Request::Layout,
            Command::Group(GroupCommand::New(a)) => {
                Request::GroupNew(usecases::group::NewInput { name: a.name, cwd: a.cwd, switch: a.switch })
            }
            Command::Group(GroupCommand::List) => Request::GroupList,
            Command::Group(GroupCommand::Remove(a)) => Request::GroupRemove(usecases::group::RemoveInput { name: a.name, force: a.force }),
            Command::Project(ProjectCommand::Add(a)) => {
                Request::ProjectAdd(usecases::project::AddInput { path: a.path, config_dir: a.config_dir })
            }
            Command::Project(ProjectCommand::Remove(a)) => Request::ProjectRemove(usecases::project::RemoveInput { path: a.path }),
            Command::Project(ProjectCommand::List) => Request::ProjectList,
        }
    }
}
