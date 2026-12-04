use std::path::PathBuf;

use super::config::{self, user_projects_file};
use super::projects::entries;
use super::{Ctx, Output};
use crate::core::domain::config::{expand_home, Config, Source, UserProjects};
use crate::core::error::{Error, Kind, Result};

pub struct AddInput {
    pub path: PathBuf,
    pub config_dir: Option<PathBuf>,
}

pub struct RemoveInput {
    pub path: PathBuf,
}

pub fn list(ctx: &Ctx) -> Result<Output> {
    Output::of(&entries(ctx, &config::load(ctx, None)?))
}

/// Nix が管理している項目は、ここから変えられない。
fn refuse_if_nix(config: &Config, path: &std::path::Path) -> Result<()> {
    if config.projects.iter().any(|project| project.source == Source::Nix && project.path == path) {
        return Err(Error::new(Kind::Refused, format!("{} is managed by Nix; edit modules/home/agent-launcher.nix", path.display())));
    }
    Ok(())
}

fn save(ctx: &Ctx, projects: &UserProjects) -> Result<()> {
    let text = toml::to_string_pretty(projects).map_err(|error| Error::invalid(format!("failed to serialize projects: {error}")))?;
    ctx.files.write(&user_projects_file(ctx), &text)
}

pub fn add(ctx: &Ctx, args: &AddInput) -> Result<Output> {
    let requested = expand_home(&args.path, ctx.home);
    let path: PathBuf = ctx.files.resolve(&requested)?;
    if !ctx.files.is_dir(&path) {
        return Err(Error::invalid(format!("{} is not a directory", path.display())));
    }
    // 設定と利用者のプロジェクトは 1 回だけ読み、保存したあとの一覧は、読み直さずに保存した内容から作る
    let config = config::load_config_files(ctx, None)?;
    let mut projects = config::read_user_projects(ctx)?;
    refuse_if_nix(&config, &path)?;
    // `CLAUDE_CONFIG_DIR` に渡す値なので、`~` を展開し、実行した場所を基準に絶対パスにしてから保存する
    let config_dir = args.config_dir.as_deref().map(|dir| ctx.files.absolute(&expand_home(dir, ctx.home))).transpose()?;
    projects.upsert(path, config_dir);
    save(ctx, &projects)?;
    Output::of(&entries(ctx, &config::with_user_projects(config, &projects)))
}

pub fn remove(ctx: &Ctx, args: &RemoveInput) -> Result<Output> {
    let requested = expand_home(&args.path, ctx.home);
    // 消えたディレクトリのプロジェクトも外せるよう、解決できなければそのまま比べる
    let path = ctx.files.resolve(&requested).unwrap_or(requested);
    let config = config::load_config_files(ctx, None)?;
    let mut projects = config::read_user_projects(ctx)?;
    refuse_if_nix(&config, &path)?;
    if !projects.remove(&path) {
        return Err(Error::new(Kind::NotFound, format!("{} is not one of your projects", path.display())));
    }
    save(ctx, &projects)?;
    Output::of(&entries(ctx, &config::with_user_projects(config, &projects)))
}
