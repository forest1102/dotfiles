use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use agentctl_types::Project;
use serde::Serialize;

use super::{config, Ctx, Output};
use crate::core::domain::account;
use crate::core::domain::config::{Config, Source};
use crate::core::domain::naming::leaf_name;
use crate::core::error::Result;

#[derive(Serialize)]
pub struct ProjectEntry {
    #[serde(flatten)]
    project: Project,
    source: Source,
}

fn base_name(path: &Path) -> String {
    leaf_name(path).unwrap_or_default()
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
            let project = Project { config_dir, exists: ctx.files.is_dir(&path), name, path };
            ProjectEntry { project, source }
        })
        .collect();
    entries.sort_by(|a, b| a.project.name.cmp(&b.project.name));
    entries
}

pub fn run(ctx: &Ctx) -> Result<Output> {
    Output::of(&entries(ctx, &config::load(ctx, None)?))
}
