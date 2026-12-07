use std::path::{Path, PathBuf};

use toml::{Table, Value};

use super::{Ctx, Output};
use crate::core::domain::config::{expand_home, merge, restrict_repo, Config, Project, Source, UserProjects};
use crate::core::error::{Error, Result};

fn read_table(ctx: &Ctx, path: &Path) -> Result<Table> {
    let Some(text) = ctx.files.read(path)? else { return Ok(Table::new()) };
    text.parse().map_err(|error| Error::invalid(format!("failed to parse {}: {error}", path.display())))
}

pub fn load(ctx: &Ctx, main_root: Option<&Path>) -> Result<Config> {
    let config = load_config_files(ctx, main_root)?;
    Ok(with_user_projects(config, &read_user_projects(ctx)?))
}

/// 設定ファイル（と、リポジトリの `.agentctl.toml`）だけの設定。利用者が足したプロジェクト（`projects.toml`）は含まない。
pub fn load_config_files(ctx: &Ctx, main_root: Option<&Path>) -> Result<Config> {
    let mut table = read_table(ctx, ctx.config_file)?;
    if let Some(root) = main_root {
        merge(&mut table, restrict_repo(read_table(ctx, &root.join(".agentctl.toml"))?));
    }
    let mut config: Config = Value::Table(table).try_into().map_err(|error| Error::invalid(format!("invalid config: {error}")))?;
    for project in &mut config.projects {
        let expanded = expand_home(&project.path, ctx.home);
        project.path = ctx.files.resolve(&expanded).unwrap_or(expanded);
    }
    Ok(config)
}

/// 利用者が足したプロジェクトを、Nix の設定のあとに並べる（同じパスなら Nix が先に当たる）。
pub fn with_user_projects(mut config: Config, user: &UserProjects) -> Config {
    config.projects.extend(user.projects.iter().cloned().map(|project| Project { source: Source::User, ..project }));
    config
}

pub fn user_projects_file(ctx: &Ctx) -> PathBuf {
    ctx.config_file.with_file_name("projects.toml")
}

pub fn read_user_projects(ctx: &Ctx) -> Result<UserProjects> {
    let path = user_projects_file(ctx);
    let Some(text) = ctx.files.read(&path)? else { return Ok(UserProjects::default()) };
    toml::from_str(&text).map_err(|error| Error::invalid(format!("failed to parse {}: {error}", path.display())))
}

pub struct Input {
    pub cwd: PathBuf,
}

pub fn run(ctx: &Ctx, args: &Input) -> Result<Output> {
    let repo = ctx.git.repo(&args.cwd);
    Output::of(&load(ctx, repo.as_ref().map(|repo| repo.main_root.as_path()))?)
}
