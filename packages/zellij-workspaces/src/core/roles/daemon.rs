use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{Layout, PaneRef};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::{git_place, Cmd};
use crate::core::model::{Model, Place, Repos};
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
    /// ペインのプロセスの cwd。知らされた cwd（`model.cwd_overrides`）があれば、そちらを使う。
    cwds: BTreeMap<u32, PathBuf>,
    cwd_attempts: BTreeMap<u32, u8>,
    /// こちらが自動で付けたタブ名。これと違う名前になったタブはユーザーのものとして触らない。
    auto_names: BTreeMap<u64, String>,
    /// cwd ごとの git の場所。`None` は git の外（か bare リポジトリ）。どのタブの最初のペインも使っていない cwd の分は忘れる。
    git_roots: BTreeMap<PathBuf, Option<Place>>,
    asked: BTreeSet<PathBuf>,
    pushed: Pushed,
}

impl Daemon {
    /// 数字だけ・空の名前にはしない（cwd が分かるまで待つ）。`retry` のときだけ cwd を取り直す。
    /// 名前は、知らされた cwd が linked worktree の中ならその worktree のルートから、そうでなければプロセスの cwd から付ける。
    /// 知らされた cwd の場所がまだ分からないうちは待つ（同じチェックアウトの中で移っただけでは、名前を変えない）。
    fn auto_name(&mut self, retry: bool) -> Vec<Fx> {
        let mut effects = Vec::new();
        for tab in self.model.layout.tabs.clone() {
            let managed = is_default_tab_name(&tab.name) || self.auto_names.get(&tab.tab_id) == Some(&tab.name);
            let first = self.model.layout.panes.get(&tab.position).filter(|_| managed).and_then(|p| first_pane(p));
            let Some(pane_id) = first else { continue };
            let worktree = match self.model.cwd_overrides.get(&pane_id).map(|told| self.git_roots.get(told)) {
                Some(None) => continue,
                Some(Some(place)) => place.as_ref().and_then(|place| place.worktree.clone()),
                None => None,
            };
            let Some(cwd) = worktree.or_else(|| self.cwds.get(&pane_id).cloned()) else {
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
        let mut repos: BTreeMap<u64, Place> = BTreeMap::new();
        let mut used: BTreeSet<PathBuf> = BTreeSet::new();
        for tab in &self.model.layout.tabs {
            let pane = self.model.layout.panes.get(&tab.position).and_then(|p| first_pane(p));
            // 知らされた cwd があっても、プロセスの cwd の答えは残す（取り消されたときに問い直さない）
            used.extend(pane.and_then(|pane| self.cwds.get(&pane)).cloned());
            let Some(cwd) = pane.and_then(|pane| self.model.effective_cwd(pane, self.cwds.get(&pane))) else { continue };
            used.insert(cwd.clone());
            match self.git_roots.get(&cwd) {
                Some(Some(place)) => {
                    repos.insert(tab.tab_id, place.clone());
                }
                Some(None) => {}
                None => {
                    if self.asked.insert(cwd.clone()) {
                        effects.push(Fx::Run(Cmd::GitRoot { cwd }));
                    }
                }
            }
        }
        self.model.repos = repos;
        // どのタブも使っていない cwd の答えは忘れる。消して同じ場所に作り直したディレクトリ（別のリポジトリの worktree など）を、もう一度問う
        self.git_roots.retain(|cwd, _| used.contains(cwd));
        self.asked.retain(|cwd| used.contains(cwd));
        // 知らされた cwd も配る。知らせのあとに開いた view も、消す worktree の中にいるペインを見分けられるように
        let pushed = Repos { places: self.model.repos.clone(), overrides: self.model.cwd_overrides.clone() };
        let json = serde_json::to_string(&pushed).unwrap_or_default();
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
                // 閉じたペインの知らせは忘れる。plugin の id は端末とは別の数え方なので、端末だけを見る
                let layout = &self.model.layout;
                let live: BTreeSet<u32> = layout.panes.values().flatten().filter(|p| !p.is_plugin).map(|p| p.id).collect();
                self.model.cwd_overrides.retain(|pane, _| live.contains(pane));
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
            // 知らされた cwd は、プロセスの cwd より優先する（`None` で取り消し）
            Event::Ext(Incoming::CwdOverride { pane_id, cwd }) => {
                match cwd {
                    Some(cwd) => self.model.cwd_overrides.insert(pane_id, cwd),
                    None => self.model.cwd_overrides.remove(&pane_id),
                };
                let mut effects = self.auto_name(false);
                effects.extend(self.repos());
                effects
            }
            Event::CmdDone { cmd: Cmd::GitRoot { cwd }, result } => {
                self.git_roots.insert(cwd, result.ok().and_then(|out| git_place(&out)));
                // 知らされた cwd の場所が分かるのを待っていたタブに、名前を付ける
                let mut effects = self.auto_name(false);
                effects.extend(self.repos());
                effects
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
