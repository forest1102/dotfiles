//! agentctl-agents が agentctl に頼む操作と、そのコマンドライン。agentctl の CLI は agentctl の API なので、その型をここで持つ。
//! agents はこの型で引数を作り、agentctl は引数を読んで同じ値に戻せる（`contract` feature の性質テストが確かめる）。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// ペインを分ける向き。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Split {
    Right,
    Down,
}

impl Split {
    /// コマンドラインの値。
    pub fn name(self) -> &'static str {
        match self {
            Self::Right => "right",
            Self::Down => "down",
        }
    }
}

/// agentctl を呼ぶ操作の全部（Zellij を直接呼ぶものは含まない）。
// agents は `run_command` の context に入れて結果と突き合わせるので、serde で運べる必要がある
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Call {
    List,
    Projects,
    Workspace {
        repo: PathBuf,
    },
    StatusCheck {
        path: PathBuf,
    },
    Remove {
        path: PathBuf,
        delete_branch: bool,
        force: bool,
    },
    Open {
        path: String,
        cwd: PathBuf,
    },
    /// `cwd` の HEAD から、新しいブランチの worktree を作る。
    Launch {
        cwd: PathBuf,
        branch: String,
    },
    /// フォーカス中のペイン `pane_id`（端末にフォーカスが無ければ `None`）を分けて、Claude が今いる worktree で端末を開く。記録が無ければ `fallback_cwd`。
    NewPane {
        split: Split,
        pane_id: Option<u32>,
        session: Option<String>,
        fallback_cwd: Option<PathBuf>,
    },
}

impl Call {
    /// 実行する引数。先頭は `agentctl`。結果を JSON で読むものには `--json` が付く（`open` は付かない）。
    pub fn argv(&self) -> Vec<String> {
        let s = String::from;
        let path = |path: &PathBuf| path.display().to_string();
        match self {
            Self::List => vec![s("agentctl"), s("list"), s("--json")],
            Self::Projects => vec![s("agentctl"), s("projects"), s("--json")],
            Self::Workspace { repo } => vec![s("agentctl"), s("workspace"), s("--repo"), path(repo), s("--focus"), s("--json")],
            Self::StatusCheck { path: dir } => vec![s("agentctl"), s("status-check"), s("--path"), path(dir), s("--json")],
            Self::Remove { path: dir, delete_branch, force } => {
                let mut argv = vec![s("agentctl"), s("remove"), s("--path"), path(dir)];
                argv.extend(delete_branch.then(|| s("--delete-branch")));
                argv.extend(force.then(|| s("--force")));
                argv.push(s("--json"));
                argv
            }
            Self::Open { path: target, cwd } => vec![s("agentctl"), s("open"), s("--path"), target.clone(), s("--cwd"), path(cwd)],
            Self::Launch { cwd, branch } => {
                vec![
                    s("agentctl"),
                    s("launch"),
                    s("--cwd"),
                    path(cwd),
                    s("--target"),
                    s("child"),
                    s("--branch"),
                    branch.clone(),
                    s("--json"),
                ]
            }
            Self::NewPane { split, pane_id, session, fallback_cwd } => {
                let mut argv = vec![s("agentctl"), s("new-pane"), s("--direction"), s(split.name())];
                if let Some(pane_id) = pane_id {
                    argv.extend([s("--pane"), pane_id.to_string()]);
                }
                if let Some(session) = session {
                    argv.extend([s("--session"), session.clone()]);
                }
                if let Some(cwd) = fallback_cwd {
                    argv.extend([s("--fallback-cwd"), path(cwd)]);
                }
                argv.push(s("--json"));
                argv
            }
        }
    }
}
