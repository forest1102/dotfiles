use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::{config, Ctx, Output};
use crate::core::domain::account;
use crate::core::domain::config::{Config, Source};
use crate::core::error::Result;

#[derive(Serialize)]
pub struct ProjectEntry {
    path: PathBuf,
    name: String,
    /// アカウントを切り替えないプロジェクトは `None`。
    config_dir: Option<PathBuf>,
    exists: bool,
    source: Source,
}

/// パスの最後の要素の名前（UTF-8 でないバイトは置き換える）。無ければ空。
fn base_name(path: &Path) -> String {
    path.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default()
}

/// `config` のプロジェクトの一覧（名前、アカウント、ディレクトリがあるか）。
pub fn entries(ctx: &Ctx, config: &Config) -> Vec<ProjectEntry> {
    let mut known: BTreeMap<PathBuf, Source> = BTreeMap::new();
    for project in &config.projects {
        known.entry(project.path.clone()).or_insert(project.source);
    }

    let mut counts: HashMap<String, usize> = HashMap::new();
    for path in known.keys() {
        *counts.entry(base_name(path)).or_default() += 1;
    }
    let mut entries: Vec<ProjectEntry> = known
        .into_iter()
        .map(|(path, source)| {
            let mut name = base_name(&path);
            // 同じ名前が複数あるときは、親のディレクトリ名を付けて区別する
            if counts[&name] > 1 {
                if let Some(parent) = path.parent() {
                    name = format!("{}/{name}", base_name(parent));
                }
            }
            let repo = ctx.git.repo(&path);
            let roots = repo.as_ref().map(|repo| (repo.toplevel.as_path(), repo.main_root.as_path()));
            let config_dir = account::resolve(config, &path, roots, ctx.home);
            ProjectEntry { config_dir, exists: ctx.files.is_dir(&path), name, path, source }
        })
        .collect();
    entries.sort_by(|a, b| a.name.cmp(&b.name));
    entries
}

pub fn run(ctx: &Ctx) -> Result<Output> {
    Output::of(&entries(ctx, &config::load(ctx)?))
}
