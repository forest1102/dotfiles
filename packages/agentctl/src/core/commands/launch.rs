use std::path::PathBuf;

use serde::Serialize;

use super::list::{live_sessions, panes_of};
use super::{config, open_tab, require_zellij, Ctx, Output};
use crate::core::domain::nvim::{listens_on, nvim_socket};
use crate::core::domain::{naming, worktree};
use crate::core::error::{Error, Result};

#[derive(Serialize)]
struct LaunchOutput {
    path: PathBuf,
    nvim_socket: PathBuf,
    branch: String,
    tab_id: Option<u64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Target {
    New,
    Child,
}

pub struct Input {
    pub cwd: PathBuf,
    pub target: Target,
    pub branch: String,
    /// `New` と `Child` の既定の元を上書きする。
    pub base: Option<String>,
    pub focus: bool,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    require_zellij(ctx)?;
    let cwd = ctx.files.resolve(&args.cwd)?;
    let repo = ctx.git.repo(&cwd).ok_or_else(|| Error::invalid(format!("{} is not inside a git repository", cwd.display())))?;
    let main_root = repo.main_root.as_path();

    let base = match (&args.base, args.target) {
        (Some(base), _) if !ctx.git.commit_exists(main_root, base) => return Err(Error::invalid(format!("unknown base ref: {base}"))),
        (Some(base), _) => base.clone(),
        (None, Target::Child) => ctx.git.head(&cwd)?,
        (None, Target::New) => match ctx.git.default_ref(main_root) {
            Some(reference) => reference,
            None => ctx.git.head(main_root)?,
        },
    };

    let config = config::load(ctx, Some(main_root))?;
    let place = |branch: &str| worktree::path(&config.worktree.path, main_root, branch, ctx.home);
    let branch = naming::branch_name(&args.branch, |name| ctx.git.branch_exists(main_root, name) || ctx.files.exists(&place(name)));
    let path = place(&branch);
    // 長すぎる置き場は、何かを作る前に断る（名前の長さはどの worktree でも同じ）
    nvim_socket(ctx.socket_dir, &path).map_err(Error::invalid)?;
    ctx.git.add_worktree(main_root, &path, &branch, &base)?;

    // worktree を作ったあとの失敗には、残っていることを添える
    let opened = (|| {
        // ソケットは、あとで `open` が worktree のパスだけから同じ名前を求められるよう、実体のパスから決める
        let real = ctx.files.resolve(&path)?;
        let socket = nvim_socket(ctx.socket_dir, &real)
            .expect("the socket name has a fixed length, so the check before creating the worktree holds for any path");
        ctx.files.private_dir(ctx.socket_dir, ctx.home)?;
        // 前の Neovim が残したソケットは、待ち受けに失敗させるので消す。ただし、まだ生きている Neovim のものは消さない
        let sessions = live_sessions(ctx).unwrap_or_default();
        let in_use = panes_of(ctx, &sessions)
            .iter()
            .any(|(_, pane)| pane.pane_command.as_deref().is_some_and(|command| listens_on(command, &socket.to_string_lossy())));
        if !in_use {
            ctx.files.remove_file(&socket);
        }
        let name = path.file_name().map_or_else(|| branch.clone(), |name| name.to_string_lossy().into_owned());
        let tab_id = open_tab(ctx, &name, &path, Some(&socket), args.focus || config.launch.focus)?;
        Ok((socket, tab_id))
    })();
    let (socket, tab_id) =
        opened.map_err(|error: Error| Error::new(error.kind, format!("{} (worktree kept at {})", error.message, path.display())))?;
    Output::of(&LaunchOutput { path, nvim_socket: socket, branch, tab_id })
}
