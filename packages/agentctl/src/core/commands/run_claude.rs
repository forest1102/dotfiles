use std::ffi::OsString;
use std::path::{Path, PathBuf};

use super::{config, Ctx, Output};
use crate::core::domain::account;
use crate::core::error::Result;
use crate::core::ports::claude::Invocation;

pub struct Input {
    pub cwd: PathBuf,
    pub args: Vec<OsString>,
}

/// `claude` に置き換わる。戻ってくるのは失敗したときだけ。
/// 設定が読めなくても、`claude` は必ず起動する（アカウントは既定のまま）。
pub fn run(ctx: &Ctx, args: Input) -> Result<Output> {
    let account = || -> Result<Option<PathBuf>> {
        let cwd = ctx.files.resolve(&args.cwd)?;
        let repo = ctx.git.repo(&cwd);
        let config = config::load(ctx, repo.as_ref().map(|repo| repo.main_root.as_path()))?;
        let roots = repo.as_ref().map(|repo| (repo.toplevel.as_path(), repo.main_root.as_path()));
        Ok(account::resolve(&config, &cwd, roots, ctx.home))
    };
    let resolved = account().unwrap_or_else(|error| {
        eprintln!("agentctl: warning: {error}; starting claude with the default account");
        None
    });
    let invocation = Invocation {
        // シェルで明示した `CLAUDE_CONFIG_DIR=… claude` は、プロジェクトの設定より優先する
        config_dir: ctx.claude_config_dir.map(Path::to_path_buf).or(resolved),
        dir: args.cwd,
        args: args.args,
    };
    Err(ctx.claude.exec(&invocation))
}
