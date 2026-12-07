use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{Layout, PaneRef};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::{git_place, Cmd};
use crate::core::model::{Model, Place, Repos, SavedRepos};
use crate::core::roles::REFRESH_SECS;
use crate::core::{pipes, Ev, Fx, Incoming, Outgoing};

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
    /// 起動したときに読んだ、セッションごとの保存済みの git の場所と知らされた cwd。
    saved: SavedRepos,
    /// 今のセッションの保存済みの場所。git にまだ答えてもらっていないタブは、前に分かった場所か、これを使う（答えが届いたタブの分は捨てる）。
    /// Zellij はセッションに入るたびに plugin を起動し直すので、問い直すあいだにタブがリポジトリの外に見えないようにする。
    seed: BTreeMap<u64, Place>,
    /// 最後に保存した、今のセッションの内容。変わったときだけ書く。
    saved_own: Option<Repos>,
    /// 最初のタイマーが鳴ったか。セッションの名前が分からないままでも、そのあとは配る（保存はしない）。
    waited: bool,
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

    /// タブごとの git の場所を求め直して、view に配り、変わっていれば保存する。
    /// cwd か git の答えがまだないタブは、前に分かった場所（なければ保存済みの場所）のままにする。
    /// タブが分かるまでは、配りも保存もしない（保存済みの分を空の内容で消さない）。セッションの名前が分かるまでは保存せず、
    /// 最初のタイマーが鳴るまでは配りもしない（保存済みの場所を初期値にする前に、view に空の内容を配らない）。
    fn repos(&mut self) -> Vec<Fx> {
        let mut effects = Vec::new();
        let mut repos: BTreeMap<u64, Place> = BTreeMap::new();
        let mut used: BTreeSet<PathBuf> = BTreeSet::new();
        for tab in &self.model.layout.tabs {
            let pane = self.model.layout.panes.get(&tab.position).and_then(|p| first_pane(p));
            let known = self.model.repos.get(&tab.tab_id).or_else(|| self.seed.get(&tab.tab_id)).cloned();
            // 知らされた cwd があっても、プロセスの cwd の答えは残す（取り消されたときに問い直さない）
            used.extend(pane.and_then(|pane| self.cwds.get(&pane)).cloned());
            let Some(cwd) = pane.and_then(|pane| self.model.effective_cwd(pane, self.cwds.get(&pane))) else {
                repos.extend(known.map(|place| (tab.tab_id, place)));
                continue;
            };
            used.insert(cwd.clone());
            match self.git_roots.get(&cwd) {
                // git が答えたタブは、保存済みの場所を使わない（あとで問い直しになっても、古い場所に戻さない）
                Some(Some(place)) => {
                    repos.insert(tab.tab_id, place.clone());
                    self.seed.remove(&tab.tab_id);
                }
                Some(None) => {
                    self.seed.remove(&tab.tab_id);
                }
                None => {
                    repos.extend(known.map(|place| (tab.tab_id, place)));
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
        let session = self.model.layout.session.clone();
        if self.model.layout.tabs.is_empty() || (session.is_none() && !self.waited) {
            return effects;
        }
        // 知らされた cwd も配る。知らせのあとに開いた view も、消す worktree の中にいるペインを見分けられるように
        let pushed = Repos { places: self.model.repos.clone(), overrides: self.model.cwd_overrides.clone() };
        if let Some(session) = session {
            if self.saved_own.as_ref() != Some(&pushed) {
                self.saved_own = Some(pushed.clone());
                effects.push(Fx::Ext(Outgoing::SavePlaces { session, repos: pushed.clone() }));
            }
        }
        let json = serde_json::to_string(&pushed).unwrap_or_default();
        let to = self.pushed.plan(&json, self.model.layout.siblings(crate::core::WASM));
        if !to.is_empty() {
            effects.push(Fx::Ext(Outgoing::Push { to, name: pipes::REPOS, json }));
        }
        effects
    }

    /// セッションの名前が分かった・変わった。初めて分かったら、保存済みの場所と知らされた cwd を初期値にして配る（保存済みの内容は、変わるまで書き直さない）。
    /// 知らされた cwd は 1 回しか送られないので、起動し直した daemon はこれで取り戻す（閉じたペインの分と、もう知らされている分は除く）。
    /// 名前を変えたら、新しい名前で保存し直して、古い名前の分を忘れる。
    fn named(&mut self, session: Option<String>) -> Vec<Fx> {
        let previous = std::mem::replace(&mut self.model.layout.session, session.clone());
        let mut effects = Vec::new();
        match (previous, session) {
            (previous, session) if previous == session => return effects,
            (None, Some(name)) => {
                let saved = self.saved.get(&name).cloned().unwrap_or_default();
                let layout = &self.model.layout;
                let live: BTreeSet<u32> = layout.panes.values().flatten().filter(|p| !p.is_plugin).map(|p| p.id).collect();
                for (pane, cwd) in &saved.overrides {
                    if !layout.panes_seen || live.contains(pane) {
                        self.model.cwd_overrides.entry(*pane).or_insert_with(|| cwd.clone());
                    }
                }
                self.seed = saved.places.clone();
                self.saved_own = Some(saved);
            }
            (Some(old), Some(_)) => {
                self.saved_own = None;
                effects.push(Fx::Ext(Outgoing::ForgetPlaces { names: vec![old] }));
            }
            _ => {}
        }
        effects.extend(self.repos());
        effects
    }
}

impl Role<Cmd, Incoming, Outgoing> for Daemon {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        match event {
            // 画面なしの plugin には、`ModeUpdate` はモードが変わるまで届かない。セッションの名前は走査で求める
            Event::Granted => vec![Fx::SetTimeout(REFRESH_SECS), Fx::Ext(Outgoing::QuerySession)],
            Event::Ext(Incoming::SavedPlaces(saved)) => {
                self.saved = saved;
                Vec::new()
            }
            Event::Mode { session, .. } => self.named(session),
            // 走査で分かった名前は、まだ名前を知らないときだけ使う（名前の変更は `ModeUpdate` で知る）
            Event::Ext(Incoming::CurrentSession(name)) if self.model.layout.session.is_none() => self.named(Some(name)),
            Event::Timer => {
                let mut effects = self.auto_name(true);
                if self.model.layout.session.is_none() {
                    effects.push(Fx::Ext(Outgoing::QuerySession));
                }
                if !std::mem::replace(&mut self.waited, true) {
                    effects.extend(self.repos());
                }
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
