use std::path::{Path, PathBuf};

use serde::Serialize;

use super::list::{live_sessions, panes_of};
use super::{Ctx, Output};
use crate::core::domain::pane::{panes_to_close, Closing};
use crate::core::domain::porcelain::shown_files;
use crate::core::error::{Error, Kind, Result};
use crate::core::ports::git::Repo;

#[derive(Serialize)]
struct RemoveOutput {
    removed: PathBuf,
    branch_deleted: bool,
    closed: usize,
}

/// 実在する最も深い祖先を実体のパスにして、残りをつなぐ。ディレクトリが消えた worktree でも、登録のパスと比べられる。
fn resolve(ctx: &Ctx, path: &Path) -> Result<(PathBuf, PathBuf)> {
    let ancestor =
        path.ancestors().find(|dir| ctx.files.is_dir(dir)).ok_or_else(|| Error::invalid(format!("{} does not exist", path.display())))?;
    let real = ctx.files.resolve(ancestor)?;
    let rest = path.strip_prefix(ancestor).unwrap_or(Path::new(""));
    Ok((real.join(rest), real))
}

/// `path` を含む worktree。メインの worktree は消させない。ディレクトリを手で消した worktree は、git の登録と照合して見つける。
pub fn linked_worktree(ctx: &Ctx, path: &Path) -> Result<Repo> {
    let (path, ancestor) = resolve(ctx, path)?;
    let repo = ctx.git.repo(&ancestor).ok_or_else(|| Error::invalid(format!("{} is not inside a git repository", path.display())))?;
    let repo = if ctx.files.is_dir(&path) {
        repo
    } else {
        let listed = ctx.git.worktrees(&repo.main_root)?;
        let entry = listed
            .into_iter()
            .find(|entry| entry.path == path)
            .ok_or_else(|| Error::invalid(format!("{} is not a worktree of this repository", path.display())))?;
        Repo { toplevel: entry.path, main_root: repo.main_root, branch: entry.branch }
    };
    if repo.toplevel == repo.main_root {
        return Err(Error::invalid("refusing to remove the main worktree"));
    }
    Ok(repo)
}

pub struct Input {
    pub path: PathBuf,
    pub force: bool,
    pub delete_branch: bool,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    let repo = linked_worktree(ctx, &args.path)?;

    // 何かを変える前に、断る条件をすべて確かめる
    if !args.force {
        let files = ctx.git.changed_files(&repo.toplevel)?;
        if !files.is_empty() {
            let mut error =
                Error::new(Kind::Dirty, format!("worktree has uncommitted changes ({} files); use --force to remove anyway", files.len()));
            error.files = shown_files(&files).to_vec();
            return Err(error);
        }
        if let (true, Some(branch)) = (args.delete_branch, &repo.branch) {
            if ctx.git.branch_merged(&repo.main_root, branch) == Some(false) {
                return Err(Error::new(Kind::Unmerged, format!("branch {branch} is not fully merged; use --force to delete it anyway")));
            }
        }
    }

    ctx.git.remove_worktree(&repo.main_root, &repo.toplevel, args.force)?;
    let branch_deleted = match (&repo.branch, args.delete_branch) {
        (Some(branch), true) => ctx.git.delete_branch(&repo.main_root, branch, args.force).unwrap_or_else(|error| {
            eprintln!("agentctl: warning: {error}");
            false
        }),
        _ => false,
    };

    // worktree の中で動いていたペイン（Claude も Neovim も）は、行き先を失うので閉じる。worktree は消えたので、失敗しても続ける
    let sessions = live_sessions(ctx).unwrap_or_default();
    let closing = panes_to_close(&panes_of(ctx, &sessions), &repo.toplevel);
    for item in &closing {
        let result = match item {
            Closing::Pane { session, pane_id } => ctx.zellij.close_pane(session, *pane_id),
            Closing::Tab { session, tab_id } => ctx.zellij.close_tab(session, *tab_id),
        };
        if let Err(error) = result {
            eprintln!("agentctl: warning: {error}");
        }
    }
    Output::of(&RemoveOutput { removed: repo.toplevel, branch_deleted, closed: closing.len() })
}
