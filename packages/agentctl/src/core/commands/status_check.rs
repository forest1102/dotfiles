use std::path::PathBuf;

use agentctl_types::StatusCheck;

use super::remove::linked_worktree;
use super::{Ctx, Output};
use crate::core::domain::porcelain::shown_files;
use crate::core::error::Result;

pub struct Input {
    pub path: PathBuf,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    let repo = linked_worktree(ctx, &args.path)?;
    let changed = ctx.git.changed_files(&repo.toplevel)?;
    let dirty = !changed.is_empty();
    let files = shown_files(&changed).to_vec();
    // remove は .gitignore されたファイルも worktree ごと消すため、件数だけ伝える
    let ignored = ctx.git.ignored_count(&repo.toplevel);
    let branch_merged = repo.branch.as_deref().and_then(|branch| ctx.git.branch_merged(&repo.main_root, branch));
    Output::of(&StatusCheck { dirty, files, ignored, branch_merged })
}
