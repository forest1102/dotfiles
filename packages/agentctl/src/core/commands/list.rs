use std::collections::HashMap;
use std::path::PathBuf;
use std::thread;

use agentctl_types::Observation;

use super::{config, Ctx, Output};
use crate::core::domain::detect::{is_running_claude, Manifest};
use crate::core::domain::groups::SessionInfo;
use crate::core::error::{Error, Result};
use crate::core::ports::zellij::PaneInfo;

pub fn live_sessions(ctx: &Ctx) -> Result<Vec<SessionInfo>> {
    Ok(ctx.zellij.sessions()?.into_iter().filter(|session| !session.exited).collect())
}

/// セッションの全ペイン。セッションごとの呼び出しは並列にし、失敗したセッションは警告して外す。
pub fn panes_of(ctx: &Ctx, sessions: &[SessionInfo]) -> Vec<(String, PaneInfo)> {
    let zellij = ctx.zellij;
    let listed: Vec<(&String, Result<Vec<PaneInfo>>)> = thread::scope(|scope| {
        let handles: Vec<_> =
            sessions.iter().map(|session| (&session.name, scope.spawn(move || zellij.list_panes(&session.name)))).collect();
        handles
            .into_iter()
            .map(|(name, handle)| (name, handle.join().unwrap_or_else(|_| Err(Error::process("the thread listing the panes panicked")))))
            .collect()
    });
    listed
        .into_iter()
        .filter_map(|(name, panes)| match panes {
            Ok(panes) => Some(panes.into_iter().map(|pane| (name.clone(), pane)).collect::<Vec<_>>()),
            Err(error) => {
                eprintln!("agentctl: warning: skipping session {name}: {error}");
                None
            }
        })
        .flatten()
        .collect()
}

/// `sessions` の中で動いている Claude のペイン。
/// 画面を読めなかったペインは警告して外す（全体は失敗にしない）。`detect.toml` が設定のディレクトリにあれば、
/// 組み込みの規則の代わりに使う。
pub fn observe(ctx: &Ctx, sessions: &[SessionInfo]) -> Result<Vec<Observation>> {
    let names = config::load(ctx, None)?.detect.commands;
    let manifest_file = ctx.config_file.with_file_name("detect.toml");
    let manifest = match ctx.files.read(&manifest_file)? {
        Some(text) => Manifest::parse(&text).map_err(|error| Error::invalid(format!("invalid {}: {error}", manifest_file.display())))?,
        None => Manifest::default(),
    };
    let claude: Vec<(String, PaneInfo)> = panes_of(ctx, sessions).into_iter().filter(|(_, pane)| is_running_claude(pane, &names)).collect();

    let zellij = ctx.zellij;
    let manifest = &manifest;
    let mut observations: Vec<Observation> = thread::scope(|scope| {
        let handles: Vec<_> = claude
            .iter()
            .map(|(session, pane)| {
                scope.spawn(move || {
                    let screen = match zellij.dump_screen(session, pane.id) {
                        Ok(screen) => screen,
                        Err(error) => {
                            eprintln!("agentctl: warning: skipping pane {} of {session}: {error}", pane.id);
                            return None;
                        }
                    };
                    Some(Observation {
                        zellij_session: session.clone(),
                        tab_id: pane.tab_id,
                        tab_name: pane.tab_name.clone(),
                        pane_id: pane.id,
                        cwd: pane.pane_cwd.clone().unwrap_or_default(),
                        branch: None,
                        state: manifest.classify(&pane.title, &screen),
                        title: pane.title.clone(),
                    })
                })
            })
            .collect();
        handles.into_iter().filter_map(|handle| handle.join().ok().flatten()).collect()
    });

    let mut branches: HashMap<PathBuf, Option<String>> = HashMap::new();
    for observation in &mut observations {
        observation.branch =
            branches.entry(observation.cwd.clone()).or_insert_with(|| ctx.git.repo(&observation.cwd).and_then(|repo| repo.branch)).clone();
    }
    observations.sort_by(|a, b| (&a.zellij_session, a.tab_id, a.pane_id).cmp(&(&b.zellij_session, b.tab_id, b.pane_id)));
    Ok(observations)
}

pub fn run(ctx: &Ctx) -> Result<Output> {
    Ok(Output::Observations(observe(ctx, &live_sessions(ctx)?)?))
}
