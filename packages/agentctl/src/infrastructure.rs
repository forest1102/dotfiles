mod claude;
mod files;
mod git;

pub use claude::RealClaude;
pub use files::RealFiles;
pub use git::RealGit;

use std::ffi::OsString;
use std::path::PathBuf;

use crate::core::commands::Ctx;
use crate::core::error::{Error, Result};

pub struct RealPorts {
    git: RealGit,
    claude: RealClaude,
    files: RealFiles,
    home: PathBuf,
    config_file: PathBuf,
    claude_config_dir: Option<PathBuf>,
}

fn env_path(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).filter(|value| !value.is_empty()).map(PathBuf::from)
}

fn env_or(name: &str, default: &str) -> OsString {
    std::env::var_os(name).filter(|value| !value.is_empty()).unwrap_or_else(|| default.into())
}

impl RealPorts {
    pub fn from_env() -> Result<Self> {
        let home = env_path("HOME").ok_or_else(|| Error::invalid("HOME is not set"))?;
        let config_home = env_path("XDG_CONFIG_HOME").unwrap_or_else(|| home.join(".config"));
        Ok(Self {
            git: RealGit,
            claude: RealClaude { bin: env_or("AGENTCTL_CLAUDE_BIN", "claude") },
            files: RealFiles,
            config_file: env_path("AGENTCTL_CONFIG").unwrap_or_else(|| config_home.join("agentctl/config.toml")),
            claude_config_dir: env_path("CLAUDE_CONFIG_DIR"),
            home,
        })
    }

    pub fn ctx(&self) -> Ctx<'_> {
        Ctx {
            git: &self.git,
            claude: &self.claude,
            files: &self.files,
            home: &self.home,
            config_file: &self.config_file,
            claude_config_dir: self.claude_config_dir.as_deref(),
        }
    }
}
