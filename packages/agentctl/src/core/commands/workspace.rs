use std::path::PathBuf;

use serde_json::json;

use super::{config, open_tab, require_zellij, Ctx, Output};
use crate::core::domain::config::expand_home;
use crate::core::error::{Error, Result};

pub struct Input {
    pub repo: PathBuf,
    pub focus: bool,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    require_zellij(ctx)?;
    let requested = expand_home(&args.repo, ctx.home);
    let path = ctx.files.resolve(&requested)?;
    if !ctx.files.is_dir(&path) {
        return Err(Error::invalid(format!("{} is not a directory", path.display())));
    }
    let name = path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let main_root = ctx.git.repo(&path).map(|repo| repo.main_root);
    let config = config::load(ctx, main_root.as_deref())?;
    let tab_id = open_tab(ctx, &name, &path, None, args.focus || config.launch.focus)?;
    Output::of(&json!({ "tab_id": tab_id, "name": name, "path": path }))
}
