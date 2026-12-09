use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Claude {
    pub default_config_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Source {
    #[default]
    Nix,
    User,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Project {
    pub path: PathBuf,
    /// アカウントを切り替えないプロジェクトは `None`（一覧に出すだけ）。
    #[serde(default)]
    pub claude_config_dir: Option<PathBuf>,
    #[serde(skip)]
    pub source: Source,
}

/// 利用者が足したプロジェクト（`~/.config/agentctl/projects.toml`）。Nix は触らない。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct UserProjects {
    pub projects: Vec<Project>,
}

impl UserProjects {
    /// 同じパスがあれば置き換える（`claude_config_dir` を渡さなければ、前の設定を残す）。
    pub fn upsert(&mut self, path: PathBuf, claude_config_dir: Option<PathBuf>) {
        match self.projects.iter_mut().find(|project| project.path == path) {
            Some(existing) => existing.claude_config_dir = claude_config_dir.or(existing.claude_config_dir.take()),
            None => self.projects.push(Project { path, claude_config_dir, source: Source::User }),
        }
    }

    pub fn remove(&mut self, path: &Path) -> bool {
        let before = self.projects.len();
        self.projects.retain(|project| project.path != path);
        self.projects.len() != before
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub claude: Claude,
    pub projects: Vec<Project>,
}

pub fn expand_home(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}
