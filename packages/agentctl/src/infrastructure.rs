mod claude;
mod clock;
mod editor;
mod files;
mod git;
mod jobs;
mod process;
mod stdin;
mod zellij;

pub use claude::RealClaude;
pub use clock::RealClock;
pub use editor::RealEditor;
pub use files::RealFiles;
pub use git::RealGit;
pub use jobs::RealJobs;
pub use process::run_with_timeout;
pub use stdin::RealStdin;
pub use zellij::RealZellij;

use std::ffi::OsString;
use std::path::PathBuf;

use crate::core::commands::Ctx;
use crate::core::domain::{nvim, pane_cwd};
use crate::core::error::{Error, Result};

pub struct RealPorts {
    git: RealGit,
    zellij: RealZellij,
    clock: RealClock,
    claude: RealClaude,
    editor: RealEditor,
    files: RealFiles,
    home: PathBuf,
    socket_dir: PathBuf,
    config_file: PathBuf,
    workspaces_wasm: PathBuf,
    agents_wasm: PathBuf,
    self_cmd: String,
    claude_config_dir: Option<PathBuf>,
    zellij_session: Option<String>,
    zellij_pane: Option<String>,
    state_dir: PathBuf,
    stdin: RealStdin,
    hooked_pane: Option<String>,
    shell: String,
    jobs: RealJobs,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn env_string(name: &str) -> Option<String> {
    std::env::var(name).ok().filter(|value| !value.is_empty())
}

fn env_or(name: &str, default: &str) -> OsString {
    std::env::var_os(name).filter(|value| !value.is_empty()).unwrap_or_else(|| default.into())
}

impl RealPorts {
    pub fn from_env() -> Result<Self> {
        let home = env_path("HOME").ok_or_else(|| Error::invalid("HOME is not set"))?;
        let config_home = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        let plugin = |var: &str, file: &str| env_path(var).unwrap_or_else(|| config_home.join("zellij/plugins").join(file));
        let workspaces_wasm = plugin("AGENTCTL_WORKSPACES_WASM", "zellij-workspaces.wasm");
        let agents_wasm = plugin("AGENTCTL_AGENTS_WASM", "agentctl-agents.wasm");
        // claude を直接起動する経路（RealClaude）と、端末の前面のジョブとして起動する経路（RealJobs）で同じものを使う
        let claude_bin = env_or("AGENTCTL_CLAUDE_BIN", "claude");
        Ok(Self {
            git: RealGit,
            zellij: RealZellij::new(env_or("AGENTCTL_ZELLIJ_BIN", "zellij")),
            clock: RealClock,
            claude: RealClaude { bin: claude_bin.clone() },
            editor: RealEditor::new(env_or("AGENTCTL_NVIM_BIN", "nvim")),
            files: RealFiles,
            config_file: env_path("AGENTCTL_CONFIG").unwrap_or_else(|| config_home.join("agentctl/config.toml")),
            self_cmd: env_or("AGENTCTL_SELF", "agentctl").to_string_lossy().into_owned(),
            claude_config_dir: env_path("CLAUDE_CONFIG_DIR"),
            zellij_session: env_string("ZELLIJ_SESSION_NAME"),
            zellij_pane: env_string("ZELLIJ_PANE_ID"),
            state_dir: env_path("XDG_STATE_HOME").unwrap_or_else(|| home.join(".local/state")).join("agentctl"),
            stdin: RealStdin,
            hooked_pane: env_string(pane_cwd::HOOKED_ENV),
            shell: env_or("AGENTCTL_SHELL", "zsh").to_string_lossy().into_owned(),
            jobs: RealJobs::new(claude_bin),
            workspaces_wasm,
            agents_wasm,
            socket_dir: nvim::socket_dir(env_path("XDG_RUNTIME_DIR").as_deref(), &home),
            home,
        })
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            git: &self.git,
            zellij: &self.zellij,
            clock: &self.clock,
            claude: &self.claude,
            editor: &self.editor,
            files: &self.files,
            home: &self.home,
            socket_dir: &self.socket_dir,
            config_file: &self.config_file,
            workspaces_wasm: &self.workspaces_wasm,
            agents_wasm: &self.agents_wasm,
            self_cmd: &self.self_cmd,
            claude_config_dir: self.claude_config_dir.as_deref(),
            zellij_session: self.zellij_session.as_deref(),
            zellij_pane: self.zellij_pane.as_deref(),
            state_dir: &self.state_dir,
            stdin: &self.stdin,
            hooked_pane: self.hooked_pane.as_deref(),
            shell: &self.shell,
            jobs: &self.jobs,
        }
    }
}
