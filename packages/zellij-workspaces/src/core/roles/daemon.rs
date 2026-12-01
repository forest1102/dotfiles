use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{Layout, PaneRef};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::{repo_root, Cmd};
use crate::core::model::Model;
use crate::core::roles::REFRESH_SECS;
use crate::core::{Ev, Fx, Incoming, Outgoing};

/// cwd の問い合わせを試す最大回数（最初の 1 回と、タイマーでの再試行）。
const CWD_ATTEMPTS: u8 = 5;

fn is_default_tab_name(name: &str) -> bool {
    name.strip_prefix("Tab #").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn first_pane(panes: &[PaneRef]) -> Option<u32> {
    panes.iter().filter(|p| !p.is_plugin && !p.is_suppressed && !p.is_floating).min_by_key(|p| (p.y, p.x, p.id)).map(|p| p.id)
}

#[derive(Default)]
pub struct Daemon {
    model: Model,
    cwds: BTreeMap<u32, PathBuf>,
    cwd_attempts: BTreeMap<u32, u8>,
    /// こちらが自動で付けたタブ名。これと違う名前になったタブはユーザーのものとして触らない。
    auto_names: BTreeMap<u64, String>,
    git_roots: BTreeMap<PathBuf, Option<PathBuf>>,
    asked: BTreeSet<PathBuf>,
    pushed: Pushed,
}

impl Daemon {
    /// 数字だけ・空の名前にはしない（cwd が分かるまで待つ）。`retry` のときだけ cwd を取り直す。
    fn auto_name(&mut self, retry: bool) -> Vec<Fx> {
        let mut effects = Vec::new();
        for tab in self.model.layout.tabs.clone() {
            let managed = is_default_tab_name(&tab.name) || self.auto_names.get(&tab.tab_id) == Some(&tab.name);
            let first = self.model.layout.panes.get(&tab.position).filter(|_| managed).and_then(|p| first_pane(p));
            let Some(pane_id) = first else { continue };
            let Some(cwd) = self.cwds.get(&pane_id) else {
                let attempts = self.cwd_attempts.entry(pane_id).or_default();
                if *attempts == 0 || (retry && *attempts < CWD_ATTEMPTS) {
                    *attempts += 1;
                    effects.push(Fx::Ext(Outgoing::QueryCwd { pane_id }));
                }
                continue;
            };
            let name = cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let usable = !name.is_empty() && !name.bytes().all(|b| b.is_ascii_digit());
            if usable && name != tab.name && self.auto_names.get(&tab.tab_id) != Some(&name) {
                self.auto_names.insert(tab.tab_id, name.clone());
                effects.push(Fx::RenameTab { tab_id: tab.tab_id, name });
            }
        }
        effects
    }

    fn repos(&mut self) -> Vec<Fx> {
        let mut effects = Vec::new();
        let mut repos: BTreeMap<u64, PathBuf> = BTreeMap::new();
        for tab in &self.model.layout.tabs {
            let cwd = self.model.layout.panes.get(&tab.position).and_then(|p| first_pane(p)).and_then(|pane| self.cwds.get(&pane));
            let Some(cwd) = cwd else { continue };
            match self.git_roots.get(cwd) {
                Some(Some(root)) => {
                    repos.insert(tab.tab_id, root.clone());
                }
                Some(None) => {}
                None => {
                    if self.asked.insert(cwd.clone()) {
                        effects.push(Fx::Run(Cmd::GitRoot { cwd: cwd.clone() }));
                    }
                }
            }
        }
        self.model.repos = repos;
        let json = serde_json::to_string(&self.model.repos).unwrap_or_default();
        let to = self.pushed.plan(&json, self.model.layout.siblings(crate::core::WASM));
        if !to.is_empty() {
            effects.push(Fx::Ext(Outgoing::PushRepos { to, json }));
        }
        effects
    }
}

impl Role<Cmd, Incoming, Outgoing> for Daemon {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        match event {
            Event::Granted => vec![Fx::SetTimeout(REFRESH_SECS)],
            Event::Timer => {
                let mut effects = self.auto_name(true);
                effects.push(Fx::SetTimeout(REFRESH_SECS));
                effects
            }
            Event::Tabs(tabs) => {
                let update = self.model.layout.set_tabs(tabs);
                // アクティブだったタブが消えたとき、Zellij が直前に見ていたタブ以外へ移っていたら戻す
                let landing = update.successor.filter(|next| !next.active).map(|next| Fx::FocusTab { position: next.position });
                let mut effects: Vec<Fx> = landing.into_iter().collect();
                effects.extend(self.auto_name(false));
                effects.extend(self.repos());
                effects
            }
            Event::Panes(panes) => {
                self.model.layout.set_panes(panes);
                let mut effects = self.auto_name(false);
                effects.extend(self.repos());
                effects
            }
            Event::Ext(Incoming::Cwd { pane_id, cwd }) => {
                self.cwds.insert(pane_id, cwd);
                let mut effects = self.auto_name(false);
                effects.extend(self.repos());
                effects
            }
            Event::CmdDone { cmd: Cmd::GitRoot { cwd }, result } => {
                self.git_roots.insert(cwd, result.ok().and_then(|out| repo_root(&out)));
                self.repos()
            }
            _ => Vec::new(),
        }
    }

    fn take_dirty(&mut self) -> bool {
        false
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.model.layout
    }
}
