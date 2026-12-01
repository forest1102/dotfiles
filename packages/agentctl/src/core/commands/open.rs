use std::path::{Path, PathBuf};

use serde_json::json;

use super::list::{live_sessions, panes_of};
use super::{Ctx, Output};
use crate::core::domain::config::expand_home;
use crate::core::domain::nvim::{listen_socket, nvim_socket};
use crate::core::error::{Error, Result};

#[derive(Debug, PartialEq, Eq)]
pub struct Location {
    pub path: String,
    pub line: Option<u32>,
    pub column: Option<u32>,
}

fn numeric_suffix(value: &str) -> Option<(&str, u32)> {
    let (rest, digits) = value.rsplit_once(':')?;
    if rest.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some((rest, digits.parse().ok()?))
}

pub fn parse_location(value: &str) -> Location {
    let (path, line, column) = match numeric_suffix(value) {
        Some((rest, last)) => match numeric_suffix(rest) {
            Some((path, line)) => (path, Some(line), Some(last)),
            None => (rest, Some(last), None),
        },
        None => (value, None, None),
    };
    Location { path: path.to_string(), line, column }
}

/// Vim script の単一引用符の文字列。パスにどんな文字があっても式を壊さない。
fn vim_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "''"))
}

pub fn remote_expr(path: &str, line: Option<u32>, column: Option<u32>) -> String {
    let mut expr = format!("execute('edit ' . fnameescape({}))", vim_quote(path));
    if let Some(line) = line {
        expr.push_str(&format!(" . cursor({line},{}) . execute('normal! zz')", column.unwrap_or(1)));
    }
    expr
}

pub struct Input {
    pub path: String,
    pub cwd: PathBuf,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    let location = parse_location(&args.path);
    let joined = args.cwd.join(expand_home(Path::new(&location.path), ctx.home));
    let file = ctx.files.resolve(&joined).unwrap_or(joined);

    // ファイルを含む一番深い worktree（リポジトリの外なら cwd）の Neovim。ソケットは worktree のパスだけで決まる
    let worktree = file
        .ancestors()
        .skip(1)
        .find(|dir| ctx.files.is_dir(dir))
        .and_then(|dir| ctx.git.repo(dir))
        .map_or_else(|| ctx.files.resolve(&args.cwd).unwrap_or_else(|_| args.cwd.clone()), |repo| repo.toplevel);
    let socket = nvim_socket(ctx.socket_dir, &worktree).map_err(Error::invalid)?;
    if !ctx.files.exists(&socket) {
        return Err(Error::invalid(format!(
            "Neovim socket for {} is missing: {} (is its Neovim pane running?)",
            worktree.display(),
            socket.display()
        )));
    }
    ctx.editor.eval(&socket, &remote_expr(&file.to_string_lossy(), location.line, location.column))?;

    // Neovim は開けているので、ペインが見つからなくても成功にする
    let socket_arg = socket.to_string_lossy();
    let sessions = live_sessions(ctx).unwrap_or_default();
    let pane = panes_of(ctx, &sessions).into_iter().find(|(_, pane)| {
        !pane.is_plugin && !pane.exited && pane.pane_command.as_deref().and_then(listen_socket) == Some(socket_arg.as_ref())
    });
    let focused = pane.is_some_and(|(session, pane)| ctx.zellij.focus_pane(&session, pane.id).is_ok());
    Output::of(&json!({ "worktree": worktree, "socket": socket, "path": file, "focused": focused }))
}
