use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::{Layout, PaneRef};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::{branch_status, git_place, Cmd};
use crate::core::model::{Branch, Model, Place, Repos, SavedRepos};
use crate::core::roles::REFRESH_SECS;
use crate::core::{pipes, Ev, Fx, Incoming, Outgoing};

/// origin から fetch する間隔（秒）の既定値。プラグインの設定 `fetch_secs` で変える（0 で fetch しない）。
pub const DEFAULT_FETCH_SECS: u64 = 300;

fn is_default_tab_name(name: &str) -> bool {
    name.strip_prefix("Tab #").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

fn first_pane(panes: &[PaneRef]) -> Option<u32> {
    panes.iter().filter(|p| !p.is_plugin && !p.is_suppressed && !p.is_floating).min_by_key(|p| (p.y, p.x, p.id)).map(|p| p.id)
}

#[derive(Default)]
pub struct Daemon {
    model: Model,
    /// ペインのプロセスの cwd。木の場所はこれだけで決まる。タイマーのたびに読み直すので、ペインの中の `cd` に追従する。
    cwds: BTreeMap<u32, PathBuf>,
    /// 一度は cwd を問うたペイン（新しく現れたものだけ、タイマーを待たずに問う）。
    cwd_asked: BTreeSet<u32>,
    /// こちらが自動で付けたタブ名。これと違う名前になったタブはユーザーのものとして触らない。
    auto_names: BTreeMap<u64, String>,
    /// cwd ごとの git の場所。`None` は git の外（か bare リポジトリ）。どのタブの最初のペインも使っていない cwd の分は忘れる。
    git_roots: BTreeMap<PathBuf, Option<Place>>,
    asked: BTreeSet<PathBuf>,
    pushed: Pushed,
    /// 起動したときに読んだ、セッションごとの保存済みの git の場所。
    saved: SavedRepos,
    /// 今のセッションの保存済みの場所。git にまだ答えてもらっていないタブは、前に分かった場所か、これを使う（答えが届いたタブの分は捨てる）。
    /// Zellij はセッションに入るたびに plugin を起動し直すので、問い直すあいだにタブがリポジトリの外に見えないようにする。
    seed: BTreeMap<u64, Place>,
    /// 最後に保存した、今のセッションの内容。変わったときだけ書く。
    saved_own: Option<Repos>,
    /// 最初のタイマーが鳴ったか。セッションの名前が分からないままでも、そのあとは配る（保存はしない）。
    waited: bool,
    /// チェックアウトのルートごとのブランチと origin との差。どのタブも使っていないチェックアウトの分は忘れる。
    branches: BTreeMap<PathBuf, Branch>,
    /// ブランチを問い合わせ中のチェックアウト（答えが来るまで、同じものを問わない）。
    branch_asking: BTreeSet<PathBuf>,
    /// 使われだしてから一度はブランチを問うたチェックアウト（新しく現れたものだけ、タイマーを待たずに問う）。
    branch_asked: BTreeSet<PathBuf>,
    /// origin から fetch する間隔（秒）。0 なら fetch しない。`Daemon::default()` は 0、`Daemon::new` は設定（既定は `DEFAULT_FETCH_SECS`）。
    fetch_secs: u64,
    /// メインのリポジトリごとの、最後に fetch を始めた時刻（UNIX ミリ秒）。どのタブも使っていないリポジトリの分も、間隔がたつまでは残す。
    fetched_ms: BTreeMap<PathBuf, u64>,
    /// fetch 中のメインのリポジトリ（終わるまで、同じリポジトリでは始めない）。
    fetching: BTreeSet<PathBuf>,
}

impl Daemon {
    /// プラグインの設定から作る。`fetch_secs` は origin から fetch する間隔（秒。0 で fetch しない。読めなければ既定）。
    pub fn new(config: &BTreeMap<String, String>) -> Daemon {
        let fetch_secs = config.get("fetch_secs").and_then(|value| value.trim().parse().ok()).unwrap_or(DEFAULT_FETCH_SECS);
        Daemon { fetch_secs, ..Daemon::default() }
    }

    /// 今のタブがいるチェックアウトのルート。
    fn checkouts(&self) -> BTreeSet<PathBuf> {
        self.model.repos.values().map(|place| place.checkout().to_path_buf()).collect()
    }

    /// `roots` のうち、問い合わせ中でないチェックアウトのブランチを問う。
    fn ask_branches(&mut self, roots: impl IntoIterator<Item = PathBuf>) -> Vec<Fx> {
        roots
            .into_iter()
            .filter(|root| self.branch_asking.insert(root.clone()))
            .map(|root| {
                self.branch_asked.insert(root.clone());
                Fx::Run(Cmd::BranchStatus { root })
            })
            .collect()
    }

    /// 間隔がたったメインのリポジトリで、origin から fetch する（リポジトリごとに 1 本）。
    fn fetch_due(&mut self) -> Vec<Fx> {
        if self.fetch_secs == 0 {
            return Vec::new();
        }
        let now = self.model.layout.now_ms;
        let repos: BTreeSet<PathBuf> = self.model.repos.values().map(|place| place.repo.clone()).collect();
        let mut effects = Vec::new();
        for repo in repos {
            let due = self.fetched_ms.get(&repo).is_none_or(|at| now.saturating_sub(*at) >= self.fetch_secs * 1000);
            if due && self.fetching.insert(repo.clone()) {
                self.fetched_ms.insert(repo.clone(), now);
                effects.push(Fx::Run(Cmd::Fetch { repo }));
            }
        }
        // 間隔がたった時刻は、どのタブも使っていなければ忘れる。間隔の中の時刻は残す（`cd` で離れてすぐ戻ったリポジトリを、また fetch しない）
        let interval_ms = self.fetch_secs * 1000;
        self.fetched_ms.retain(|repo, at| {
            now.saturating_sub(*at) < interval_ms || self.model.repos.values().any(|place| place.repo == *repo) || self.fetching.contains(repo)
        });
        effects
    }

    /// ブランチの答え。使われているチェックアウトの分だけ取り込む。失敗したら前の答えのまま（detached HEAD は消す）。
    fn branch_answered(&mut self, root: PathBuf, result: Result<String, String>) -> Vec<Fx> {
        self.branch_asking.remove(&root);
        if let (Ok(out), true) = (result, self.checkouts().contains(&root)) {
            match branch_status(&out) {
                Some(branch) => self.branches.insert(root, branch),
                None => self.branches.remove(&root),
            };
        }
        self.repos()
    }

    /// fetch が終わった。成功したら、そのリポジトリのチェックアウトのブランチを、タイマーを待たずに問い直す。
    /// 失敗（オフライン、origin がない、時間切れ）は、次の間隔まで待つだけで、何も出さない。
    fn fetched(&mut self, repo: PathBuf, result: Result<String, String>) -> Vec<Fx> {
        self.fetching.remove(&repo);
        if result.is_err() {
            return Vec::new();
        }
        let roots: Vec<PathBuf> =
            self.model.repos.values().filter(|place| place.repo == repo).map(|place| place.checkout().to_path_buf()).collect();
        self.ask_branches(roots)
    }

    /// 数字だけ・空の名前にはしない（cwd が分かるまで待つ）。名前は、プロセスの cwd から付ける。
    /// 付けるのは、Zellij の既定の名前のままか、前にこちらが付けた名前のタブだけ。
    fn auto_name(&mut self) -> Vec<Fx> {
        let mut effects = Vec::new();
        for tab in self.model.layout.tabs.clone() {
            let managed = is_default_tab_name(&tab.name) || self.auto_names.get(&tab.tab_id) == Some(&tab.name);
            let first = self.model.layout.panes.get(&tab.position).filter(|_| managed).and_then(|p| first_pane(p));
            let Some(pane_id) = first else { continue };
            let Some(cwd) = self.cwds.get(&pane_id).cloned() else { continue };
            let name = cwd.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let usable = !name.is_empty() && !name.bytes().all(|b| b.is_ascii_digit());
            if usable && name != tab.name && self.auto_names.get(&tab.tab_id) != Some(&name) {
                self.auto_names.insert(tab.tab_id, name.clone());
                effects.push(Fx::RenameTab { tab_id: tab.tab_id, name });
            }
        }
        effects
    }

    /// どのタブの最初のペイン（タブの名前に依らない。木の場所はこれで決まる）。
    fn first_panes(&self) -> BTreeSet<u32> {
        let layout = &self.model.layout;
        layout.tabs.iter().filter_map(|tab| layout.panes.get(&tab.position).and_then(|p| first_pane(p))).collect()
    }

    /// 新しく現れた最初のペインの cwd を、タイマーを待たずに問う（ペインごとに 1 回）。
    fn ask_new_cwds(&mut self) -> Vec<Fx> {
        let fresh: Vec<u32> = self.first_panes().into_iter().filter(|pane_id| self.cwd_asked.insert(*pane_id)).collect();
        fresh.into_iter().map(|pane_id| Fx::Ext(Outgoing::QueryCwd { pane_id })).collect()
    }

    /// どのタブの最初のペインの cwd も、読み直す（ペインの中の `cd` は Zellij のイベントにならないため。まだ分からないペインも試し直す）。
    /// 答えが前と同じなら、何も出ない（`Incoming::Cwd`）。
    fn requery_cwds(&mut self) -> Vec<Fx> {
        let firsts = self.first_panes();
        self.cwd_asked.extend(firsts.iter().copied());
        self.cwd_asked.retain(|pane_id| firsts.contains(pane_id));
        firsts.into_iter().map(|pane_id| Fx::Ext(Outgoing::QueryCwd { pane_id })).collect()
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
            let Some(cwd) = pane.and_then(|pane| self.cwds.get(&pane)).cloned() else {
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
        // 新しく現れたチェックアウトのブランチは、タイマーを待たずに問う。どのタブも使っていないものは忘れる
        // （タブが分かるまでは忘れない。名前がタブより先に届いたとき、保存済みのブランチを空で消さない）
        let checkouts = self.checkouts();
        if !self.model.layout.tabs.is_empty() {
            self.branches.retain(|root, _| checkouts.contains(root));
        }
        self.branch_asked.retain(|root| checkouts.contains(root));
        let fresh: Vec<PathBuf> = checkouts.into_iter().filter(|root| !self.branch_asked.contains(root)).collect();
        effects.extend(self.ask_branches(fresh));
        let session = self.model.layout.session.clone();
        if self.model.layout.tabs.is_empty() || (session.is_none() && !self.waited) {
            return effects;
        }
        let pushed = Repos { places: self.model.repos.clone(), branches: self.branches.clone() };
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

    /// セッションの名前が分かった・変わった。初めて分かったら、保存済みの場所を初期値にして配る（保存済みの内容は、変わるまで書き直さない）。
    /// 名前を変えたら、新しい名前で保存し直して、古い名前の分を忘れる。
    fn named(&mut self, session: Option<String>) -> Vec<Fx> {
        let previous = std::mem::replace(&mut self.model.layout.session, session.clone());
        let mut effects = Vec::new();
        match (previous, session) {
            (previous, session) if previous == session => return effects,
            (None, Some(name)) => {
                let saved = self.saved.get(&name).cloned().unwrap_or_default();
                self.seed = saved.places.clone();
                // 問い直すまでは、保存してあるブランチを配る（どのタブも使わないものは `repos` が忘れる）
                self.branches = saved.branches.clone();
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
                let mut effects = self.requery_cwds();
                effects.extend(self.auto_name());
                if self.model.layout.session.is_none() {
                    effects.push(Fx::Ext(Outgoing::QuerySession));
                }
                if !std::mem::replace(&mut self.waited, true) {
                    effects.extend(self.repos());
                }
                // ペインの中の `git switch` や commit は Zellij のイベントにならないので、タイマーのたびにブランチを問い直す
                let roots = self.checkouts();
                effects.extend(self.ask_branches(roots));
                effects.extend(self.fetch_due());
                effects.push(Fx::SetTimeout(REFRESH_SECS));
                effects
            }
            Event::Tabs(tabs) => {
                let update = self.model.layout.set_tabs(tabs);
                // アクティブだったタブが消えたとき、Zellij が直前に見ていたタブ以外へ移っていたら戻す
                let landing = update.successor.filter(|next| !next.active).map(|next| Fx::FocusTab { position: next.position });
                let mut effects: Vec<Fx> = landing.into_iter().collect();
                effects.extend(self.ask_new_cwds());
                effects.extend(self.auto_name());
                effects.extend(self.repos());
                effects
            }
            Event::Panes(panes) => {
                self.model.layout.set_panes(panes);
                let mut effects = self.ask_new_cwds();
                effects.extend(self.auto_name());
                effects.extend(self.repos());
                effects
            }
            // 読み直した cwd が変わっていたら（`cd` した）、タブ名と git の場所が変わる。同じなら、どちらも変わらないので何も出ない
            Event::Ext(Incoming::Cwd { pane_id, cwd }) => {
                self.cwds.insert(pane_id, cwd);
                let mut effects = self.auto_name();
                effects.extend(self.repos());
                effects
            }
            Event::CmdDone { cmd: Cmd::BranchStatus { root }, result } => self.branch_answered(root, result),
            Event::CmdDone { cmd: Cmd::Fetch { repo }, result } => self.fetched(repo, result),
            Event::CmdDone { cmd: Cmd::GitRoot { cwd }, result } => {
                self.git_roots.insert(cwd, result.ok().and_then(|out| git_place(&out)));
                let mut effects = self.auto_name();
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
