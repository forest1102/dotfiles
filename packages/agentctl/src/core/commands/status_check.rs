use std::path::PathBuf;

use agentctl_types::StatusCheck;

use super::remove::linked_worktree;
use super::{Ctx, Output};
use crate::core::error::Result;

const MAX_FILES: usize = 10;

pub struct Input {
    pub path: PathBuf,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    let repo = linked_worktree(ctx, &args.path)?;
    let mut files = ctx.git.changed_files(&repo.toplevel)?;
    let dirty = !files.is_empty();
    files.truncate(MAX_FILES);
    // remove は .gitignore されたファイルも worktree ごと消すため、件数だけ伝える
    let ignored = ctx.git.ignored_count(&repo.toplevel);
    if ignored > 0 {
        files.push(format!("{ignored} ignored files"));
    }
    let branch_merged = repo.branch.as_deref().and_then(|branch| ctx.git.branch_merged(&repo.main_root, branch));
    Output::of(&StatusCheck { dirty, files, branch_merged })
}
