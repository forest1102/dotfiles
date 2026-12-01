use std::path::{Path, PathBuf};

use anodized::spec;
use serde::{Deserialize, Serialize};
use toml::{Table, Value};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Worktree {
    /// worktree の置き場所。`{repo}`（メインのルート）、`{repoName}`、`{branch}`、`{name}`（ブランチ名の `/` を `-` にしたもの）と先頭の `~` を展開する。
    pub path: String,
}

impl Default for Worktree {
    fn default() -> Self {
        Self { path: "{repo}/.claude/worktrees/{name}".into() }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct LaunchOptions {
    pub focus: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Detect {
    /// Claude とみなすペインの前面のプロセスの名前（先頭の語の basename）。
    pub commands: Vec<String>,
}

impl Default for Detect {
    fn default() -> Self {
        Self { commands: vec!["claude".into()] }
    }
}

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
    pub worktree: Worktree,
    pub launch: LaunchOptions,
    pub detect: Detect,
    pub claude: Claude,
    pub projects: Vec<Project>,
}

pub fn expand_home(path: &Path, home: &Path) -> PathBuf {
    match path.strip_prefix("~") {
        Ok(rest) => home.join(rest),
        Err(_) => path.to_path_buf(),
    }
}

/// リポジトリの設定が上書きできるのは launch だけ。
/// worktree の置き場所とアカウント（claude, projects）、検出の対象をリポジトリ側から書き換えられると、
/// 任意の場所に worktree を作らされたり、別のアカウントで起動させられたりするため、ここで必ず落とす。
#[spec(
    ensures: |ref out| out.keys().all(|key| key == "launch"),
)]
pub fn restrict_repo(mut repo: Table) -> Table {
    let mut allowed = Table::new();
    if let Some(launch) = repo.remove("launch") {
        allowed.insert("launch".into(), launch);
    }
    allowed
}

/// `over` を `base` に重ねる。テーブルは項目ごと、それ以外は置き換え。
pub fn merge(base: &mut Table, over: Table) {
    for (key, value) in over {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(existing)), Value::Table(incoming)) => merge(existing, incoming),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}
