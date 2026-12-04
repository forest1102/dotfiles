use std::collections::BTreeMap;
use std::path::PathBuf;

use agentctl_types::{Call, Observation, Project, Split};
use zellij_plugin_kit::core::badges as badge_pipe;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::lease::FocusLease;
use zellij_plugin_kit::core::list::{visible, Click, ListState, Shown, DOUBLE_CLICK_MS};
use zellij_plugin_kit::core::popup::{MenuResult, MenuSpec};
use zellij_plugin_kit::core::push::Pushed;
use zellij_plugin_kit::core::role::Role;

use crate::core::badges::badges;
use crate::core::cmd::Cmd;
use crate::core::keys::{MenuTarget, Row, RowKey};
use crate::core::menu::Action;
use crate::core::model::{sorted, Model, Order};
use crate::core::path::clean_path;
use crate::core::roles::{IN_FLIGHT_SECS, REFRESH_SECS, SHEP_IN_FLIGHT_SECS, SHEP_REFRESH_SECS};
use crate::core::shep::{self, ShepProcess};
use crate::core::{Ev, Fx, Incoming, Outgoing, WORKSPACES_WASM};

pub struct Picker {
    pub projects: Vec<Project>,
    pub selected: usize,
    pub loading: bool,
}

/// 描画に要る、今の画面の中身。
pub enum Screen<'a> {
    Collapsed,
    Picker {
        hint: Option<&'a str>,
        picker: &'a Picker,
    },
    /// `selected` は本体の行の位置（Claude の行、空なら `(no agents)` の 1 行、続いて shep の見出しと行）。
    List {
        hint: Option<&'a str>,
        order: Order,
        agents: Vec<(&'a Observation, bool)>,
        shep: &'a [ShepProcess],
        selected: Option<usize>,
    },
}

/// 結果を表示し、zellij-workspaces にタブの印を送る。セッションに複数あるので、取りに行く役は 1 つに絞る。
#[derive(Default)]
pub struct View {
    model: Model,
    list: ListState<Row>,
    order: Order,
    picker: Option<Picker>,
    /// 新しいペインのために、ディレクトリを尋ねている端末と向き。
    awaiting_split: Option<(u32, Split)>,
    /// ピッカーから走らせた `agentctl workspace --focus` の答えを待っているか。ピッカーを開き直しても、答えが来るまでは次を走らせない。
    opening_workspace: bool,
    hint: Option<String>,
    collapsed: bool,
    lease: Option<FocusLease>,
    width: usize,
    height: usize,
    menu_unavailable: bool,
    dirty: bool,
    in_flight_since: Option<u64>,
    unwatched: bool,
    /// 一覧を 1 度でも受け取ったか（受け取るまでは、空の印で他のインスタンスの印を消さない）。
    loaded: bool,
    was_active: bool,
    badges: Pushed,
    highlighted: BTreeMap<u32, PathBuf>,
    /// shep が今動かしているもの。shep が無い・答えが読めないときは空で、節ごと出さない。
    shep: Vec<ShepProcess>,
    shep_in_flight_since: Option<u64>,
    shep_asked_at: Option<u64>,
    /// shep の見出しを最後に押した時刻（ミリ秒）。素早い 2 回目で TUI を 2 つ開かないため。
    shep_title_clicked_at: Option<u64>,
}

impl View {
    /// 本体の行の並び。`None` は選べない行（Claude がいないときの `(no agents)`）。描画も同じ並びで描く。
    fn body(&self) -> Vec<Option<Row>> {
        let mut rows: Vec<Option<Row>> =
            sorted(&self.model.agents, self.order).into_iter().map(|agent| Some(Row::Agent(RowKey::of(agent)))).collect();
        if rows.is_empty() {
            rows.push(None);
        }
        if !self.shep.is_empty() {
            rows.push(Some(Row::ShepTitle));
            rows.extend(self.shep.iter().map(|process| Some(Row::Shep(process.pid))));
        }
        rows
    }

    fn selectable_keys(&self) -> Vec<Row> {
        self.body().into_iter().flatten().filter(|row| matches!(row, Row::Agent(_) | Row::Shep(_))).collect()
    }

    fn selected_agent(&self) -> Option<RowKey> {
        match &self.list.selected {
            Some(Row::Agent(key)) => Some(key.clone()),
            _ => None,
        }
    }

    /// 一覧の画面。並べ方の行は見出しとして固定し、Claude の行が本体。
    pub fn screen(&self) -> Screen<'_> {
        if self.collapsed {
            return Screen::Collapsed;
        }
        if let Some(picker) = &self.picker {
            return Screen::Picker { hint: self.hint.as_deref(), picker };
        }
        let agents = sorted(&self.model.agents, self.order);
        let selected = self.list.selected.as_ref().and_then(|selected| self.body().iter().position(|row| row.as_ref() == Some(selected)));
        Screen::List {
            hint: self.hint.as_deref(),
            order: self.order,
            agents: agents.into_iter().map(|agent| (agent, self.model.in_current_group(agent))).collect(),
            shep: &self.shep,
            selected,
        }
    }

    /// 画面に出ている行。クリックの当たり判定と描画が、同じ並びを使う。
    fn shown(&self) -> Vec<Shown> {
        match self.screen() {
            Screen::List { hint, selected, .. } => visible(usize::from(hint.is_some()) + 1, self.body().len(), selected, self.height),
            Screen::Collapsed | Screen::Picker { .. } => Vec::new(),
        }
    }

    fn target_at(&self, line: usize) -> Option<Row> {
        let Screen::List { hint, .. } = self.screen() else { return None };
        match self.shown().get(line)? {
            Shown::Header(at) if *at == usize::from(hint.is_some()) => Some(Row::Order),
            Shown::Header(_) => None,
            Shown::Body(at) => self.body().get(*at).cloned().flatten(),
        }
    }

    /// 行が画面のどこにあるか（出ていなければ先頭）。
    fn line_of(&self, row: &Row) -> usize {
        (0..self.shown().len()).find(|line| self.target_at(*line).as_ref() == Some(row)).unwrap_or(0)
    }

    fn toggle_order(&mut self) -> Vec<Fx> {
        self.order = self.order.toggled();
        self.dirty = true;
        vec![Fx::Ext(Outgoing::SaveOrder(self.order))]
    }

    fn agent(&self, session: &str, pane_id: u32) -> Option<&Observation> {
        self.model.agents.iter().find(|agent| agent.zellij_session == session && agent.pane_id == pane_id)
    }

    fn set_hint(&mut self, hint: Option<String>) {
        if self.hint != hint {
            self.hint = hint;
            self.dirty = true;
        }
    }

    fn refresh(&mut self) -> Vec<Fx> {
        let mut effects = self.refresh_agents();
        effects.extend(self.refresh_shep());
        effects
    }

    fn refresh_agents(&mut self) -> Vec<Fx> {
        let now = self.model.layout.now;
        let waiting = self.in_flight_since.is_some_and(|since| now.saturating_sub(since) < IN_FLIGHT_SECS);
        if self.unwatched || waiting {
            return Vec::new();
        }
        self.in_flight_since = Some(now);
        vec![Fx::Run(Cmd::Agentctl(Call::List))]
    }

    /// shep は、前に尋ねてから `SHEP_REFRESH_SECS` たったときだけ尋ねる（タブが前に出たときも、間隔は守る）。
    fn refresh_shep(&mut self) -> Vec<Fx> {
        let now = self.model.layout.now;
        let waiting = self.shep_in_flight_since.is_some_and(|since| now.saturating_sub(since) < SHEP_IN_FLIGHT_SECS);
        let fresh = self.shep_asked_at.is_some_and(|at| now.saturating_sub(at) < SHEP_REFRESH_SECS);
        if self.unwatched || waiting || fresh {
            return Vec::new();
        }
        self.shep_in_flight_since = Some(now);
        self.shep_asked_at = Some(now);
        vec![Fx::Run(Cmd::ShepPs)]
    }

    /// shep が無い・失敗した・読めないときは、節ごと隠す（agents のヒントは上書きしない）。
    fn shep_listed(&mut self, result: Result<String, String>) -> Vec<Fx> {
        self.shep_in_flight_since = None;
        let processes = result.and_then(|out| shep::parse(&out)).unwrap_or_default();
        self.dirty |= self.shep != processes;
        self.shep = processes;
        if let Some(Row::Shep(pid)) = self.list.selected {
            if !self.shep.iter().any(|process| process.pid == pid) {
                self.list.selected = None;
            }
        }
        Vec::new()
    }

    fn open_shep_tui(&mut self) -> Vec<Fx> {
        match self.model.layout.session.clone() {
            Some(session) => vec![Fx::Run(Cmd::ShepTui { session })],
            None => {
                self.set_hint(Some("session unknown".into()));
                Vec::new()
            }
        }
    }

    fn activated(&mut self) -> Vec<Fx> {
        let active = self.model.layout.is_active_tab();
        let became_active = active && !self.was_active;
        self.was_active = active;
        if became_active {
            // 印の送り先は全タブで共有している。他のタブの view が書き換えたあとなので、前に送った内容は信じず、最初の一覧で必ず送り直す
            self.badges = Pushed::default();
            self.loaded = false;
        }
        // shep は次の定期で尋ねる（タブやペインが届く前の view が、背景のタブでも一斉に node の CLI を走らせないように）
        let mut effects = if became_active { [vec![Fx::Ext(Outgoing::LoadOrder)], self.refresh_agents()].concat() } else { Vec::new() };
        if active && self.loaded {
            effects.extend(self.push());
        }
        effects
    }

    fn push(&mut self) -> Vec<Fx> {
        let json = serde_json::to_string(&badges(&self.model)).unwrap_or_default();
        let to = self.badges.plan(&json, self.model.layout.siblings(WORKSPACES_WASM));
        if to.is_empty() {
            Vec::new()
        } else {
            vec![Fx::Ext(Outgoing::Push { to, name: badge_pipe::PIPE, json })]
        }
    }

    fn highlights(&mut self) -> Vec<Fx> {
        let mut effects = Vec::new();
        for agent in self.model.agents.iter().filter(|agent| self.model.in_current_group(agent)) {
            if self.highlighted.get(&agent.pane_id) != Some(&agent.cwd) {
                self.highlighted.insert(agent.pane_id, agent.cwd.clone());
                effects.push(Fx::Ext(Outgoing::SetHighlights { pane_id: agent.pane_id, cwd: agent.cwd.clone() }));
            }
        }
        effects
    }

    fn listed(&mut self, result: Result<String, String>) -> Vec<Fx> {
        self.in_flight_since = None;
        match result.and_then(|out| serde_json::from_str::<Vec<Observation>>(&out).map_err(|e| format!("agentctl list: {e}"))) {
            Ok(agents) => {
                self.loaded = true;
                self.set_hint(None);
                self.dirty |= self.model.agents != agents;
                self.model.agents = agents;
                // 一覧から消えた Claude は、選択したままにしない
                let selected = self.selected_agent();
                if selected.is_some_and(|key| !self.model.agents.iter().any(|agent| RowKey::of(agent) == key)) {
                    self.list.selected = None;
                }
                let mut effects = self.push();
                effects.extend(self.highlights());
                effects
            }
            Err(error) => {
                self.set_hint(Some(error));
                Vec::new()
            }
        }
    }

    fn go_to(&mut self, session: &str, pane_id: u32) -> Vec<Fx> {
        let layout = &self.model.layout;
        match (layout.session.as_deref() == Some(session), layout.terminal_pane(pane_id)) {
            (true, Some((position, _))) => vec![Fx::FocusTab { position }, Fx::FocusPane { pane_id }],
            (true, None) => {
                self.set_hint(Some("agent pane not found".into()));
                Vec::new()
            }
            (false, _) => vec![Fx::SwitchSessionPane { name: session.to_string(), pane_id }],
        }
    }

    fn menu_spec(&self, key: &RowKey) -> Option<MenuSpec> {
        let agent = self.agent(&key.session, key.pane_id)?;
        let target = MenuTarget::Agent { session: key.session.clone(), pane_id: key.pane_id, cwd: agent.cwd.clone() };
        Some(MenuSpec {
            target: serde_json::to_string(&target).unwrap_or_default(),
            title: agent.branch.clone().unwrap_or_else(|| agent.tab_name.clone()),
            notes: Vec::new(),
            items: [Action::Focus, Action::RemoveCheck, Action::ClosePane].map(Action::item).to_vec(),
            dialog: false,
        })
    }

    fn open_menu(&mut self, spec: Option<MenuSpec>, anchor_line: usize) -> Vec<Fx> {
        let Some(spec) = spec else { return Vec::new() };
        let layout = &self.model.layout;
        let origin_and_url = layout.own_id.zip(layout.own_pane()).and_then(|(origin, pane)| Some((origin, pane, pane.plugin_url.clone()?)));
        let (Some((origin, pane, url)), false) = (origin_and_url, self.menu_unavailable) else {
            self.set_hint(Some("menu unavailable".into()));
            return Vec::new();
        };
        let (width, height) = spec.popup_size();
        let mut line = pane.y + anchor_line;
        if self.height > 0 && line + height > pane.y + self.height {
            line = (pane.y + self.height).saturating_sub(height);
        }
        vec![Fx::OpenPopup { spec, origin, url, line, column: pane.x + self.width, width, height }]
    }

    fn perform(&mut self, result: MenuResult) -> Vec<Fx> {
        if let Some(next) = result.next {
            let line = match serde_json::from_str(&result.target) {
                Ok(MenuTarget::Agent { session, pane_id, .. }) => self.line_of(&Row::Agent(RowKey { session, pane_id })),
                _ => 0,
            };
            return self.open_menu(Some(next), line);
        }
        let (Ok(target), Some(action)) = (serde_json::from_str::<MenuTarget>(&result.target), Action::from_id(&result.item)) else {
            return Vec::new();
        };
        match (target, action) {
            (MenuTarget::Agent { session, pane_id, .. }, Action::Focus) => self.go_to(&session, pane_id),
            (MenuTarget::Agent { session, pane_id, .. }, Action::ClosePane) => vec![Fx::Run(Cmd::ClosePane { session, pane_id })],
            (MenuTarget::Agent { cwd, .. }, Action::Remove { delete_branch, force }) => {
                vec![Fx::Run(Cmd::Agentctl(Call::Remove { path: cwd, delete_branch, force }))]
            }
            // 状態を調べるのは浮動メニューの中。ここには届かない
            _ => Vec::new(),
        }
    }

    fn open_pane(&self, split: Split, pane_id: Option<u32>, fallback_cwd: Option<PathBuf>) -> Vec<Fx> {
        let session = self.model.layout.session.clone();
        vec![Fx::Run(Cmd::Agentctl(Call::NewPane { split, pane_id, session, fallback_cwd }))]
    }

    /// 動くのはアクティブなタブの view だけ。フォーカス中の端末のディレクトリを、記録が無いときの代わりに尋ねる。
    fn new_pane(&mut self, split: Split) -> Vec<Fx> {
        if !self.model.layout.is_active_tab() {
            return Vec::new();
        }
        match self.model.layout.focused_terminal() {
            Some(pane_id) => {
                self.awaiting_split = Some((pane_id, split));
                vec![Fx::Ext(Outgoing::QueryCwd { pane_id })]
            }
            // 端末にフォーカスが無くても、分割はできるようにする
            None => self.open_pane(split, None, None),
        }
    }

    fn cwd_answered(&mut self, pane_id: u32, cwd: Option<PathBuf>) -> Vec<Fx> {
        match self.awaiting_split.filter(|(asked, _)| *asked == pane_id) {
            Some((asked, split)) => {
                self.awaiting_split = None;
                self.open_pane(split, Some(asked), cwd)
            }
            None => Vec::new(),
        }
    }

    fn sidebar_cmd(&mut self, cmd: SidebarCmd) -> Vec<Fx> {
        if !self.model.layout.is_active_tab() {
            return Vec::new();
        }
        self.dirty = true;
        match cmd {
            SidebarCmd::Collapse => {
                self.collapsed = !self.collapsed;
                vec![Fx::SetCollapsed(self.collapsed)]
            }
            SidebarCmd::Focus => {
                let (lease, effects) = FocusLease::acquire(&self.model.layout, &mut self.collapsed);
                // サイドバーにフォーカスがあるまま（借りている最中に）もう一度借りたときは、戻り先の端末が求まらないので、前の戻り先を残す。
                // Esc を押さずに別の端末へ移ってから借りたときは、その端末を新しい戻り先にする
                if self.lease.is_none() || self.model.layout.focused_terminal().is_some() {
                    self.lease = Some(lease);
                }
                effects
            }
            // グループと worktree は workspaces が作る
            SidebarCmd::NewGroup | SidebarCmd::NewWorktree => Vec::new(),
        }
    }

    fn on_key(&mut self, key: Key) -> Vec<Fx> {
        self.set_hint(None);
        if self.picker.is_some() {
            return self.on_picker_key(key);
        }
        match key {
            Key::Down | Key::Char('j') => self.dirty |= self.list.step(&self.selectable_keys(), true),
            Key::Up | Key::Char('k') => self.dirty |= self.list.step(&self.selectable_keys(), false),
            Key::Enter => match self.list.selected.clone() {
                Some(Row::Agent(selected)) => return self.go_to(&selected.session, selected.pane_id),
                Some(Row::Shep(_)) => return self.open_shep_tui(),
                _ => {}
            },
            Key::Char('m') => {
                if let Some(selected) = self.selected_agent() {
                    let line = self.line_of(&Row::Agent(selected.clone()));
                    let spec = self.menu_spec(&selected);
                    return self.open_menu(spec, line);
                }
            }
            Key::Char('o') => return self.toggle_order(),
            Key::Char('N') => {
                self.picker = Some(Picker { projects: Vec::new(), selected: 0, loading: true });
                self.dirty = true;
                return vec![Fx::Run(Cmd::Agentctl(Call::Projects))];
            }
            Key::Esc | Key::Backspace | Key::CtrlC | Key::Char(_) => {}
        }
        Vec::new()
    }

    fn on_picker_key(&mut self, key: Key) -> Vec<Fx> {
        let Some(picker) = &mut self.picker else { return Vec::new() };
        self.dirty = true;
        match key {
            Key::Esc => self.picker = None,
            Key::Down | Key::Char('j') => picker.selected = (picker.selected + 1).min(picker.projects.len().saturating_sub(1)),
            Key::Up | Key::Char('k') => picker.selected = picker.selected.saturating_sub(1),
            Key::Enter if !picker.loading && !self.opening_workspace => {
                if let Some(project) = picker.projects.get(picker.selected) {
                    self.opening_workspace = true;
                    return vec![Fx::Run(Cmd::Agentctl(Call::Workspace { repo: project.path.clone() }))];
                }
            }
            _ => {}
        }
        Vec::new()
    }

    fn on_mouse(&mut self, mouse: Mouse) -> Vec<Fx> {
        // ピッカーはマウスで操作しない。開いているあいだは、裏の一覧の選択も動かさない
        if self.picker.is_some() {
            return Vec::new();
        }
        // 押した行は、ヒントを消す前の画面の行
        let clicked = match mouse {
            Mouse::RightClick { line } | Mouse::LeftClick { line, .. } => self.target_at(line),
            Mouse::ScrollUp | Mouse::ScrollDown => None,
        };
        self.set_hint(None);
        match mouse {
            Mouse::ScrollUp => self.dirty |= self.list.step(&self.selectable_keys(), false),
            Mouse::ScrollDown => self.dirty |= self.list.step(&self.selectable_keys(), true),
            Mouse::RightClick { line } => {
                let target = match clicked {
                    Some(Row::Agent(key)) => Some(key),
                    _ => None,
                };
                if let Some((key, spec)) = target.and_then(|key| Some((key.clone(), self.menu_spec(&key)?))) {
                    self.dirty |= self.list.select(Some(Row::Agent(key)));
                    return self.open_menu(Some(spec), line);
                }
            }
            Mouse::LeftClick { at_ms, .. } => {
                self.dirty = true;
                match clicked {
                    Some(Row::Order) => return self.toggle_order(),
                    Some(Row::ShepTitle) => {
                        let again = self.shep_title_clicked_at.is_some_and(|at| at_ms.saturating_sub(at) < DOUBLE_CLICK_MS);
                        self.shep_title_clicked_at = Some(at_ms);
                        return if again { Vec::new() } else { self.open_shep_tui() };
                    }
                    _ => {}
                }
                return match self.list.click(clicked, at_ms, &self.selectable_keys()) {
                    Some(Click::Double(Row::Agent(key))) => self.go_to(&key.session, key.pane_id),
                    Some(Click::Double(Row::Shep(_))) => self.open_shep_tui(),
                    _ => Vec::new(),
                };
            }
        }
        Vec::new()
    }

    fn cmd_done(&mut self, cmd: Cmd, result: Result<String, String>) -> Vec<Fx> {
        // 2 秒ごとの一覧は、一覧かヒントが変わったときだけ描き直す（`listed` が決める）
        if cmd == Cmd::Agentctl(Call::List) {
            return self.listed(result);
        }
        self.dirty = true;
        match (cmd, result) {
            (Cmd::ShepPs, result) => return self.shep_listed(result),
            (Cmd::Agentctl(Call::Projects), result) => {
                match result.and_then(|out| serde_json::from_str::<Vec<Project>>(&out).map_err(|e| format!("agentctl projects: {e}"))) {
                    Ok(projects) => {
                        if let Some(picker) = &mut self.picker {
                            picker.projects = projects.into_iter().filter(|p| p.exists).collect();
                            picker.selected = 0;
                            picker.loading = false;
                        }
                    }
                    Err(error) => {
                        self.picker = None;
                        self.hint = Some(error);
                    }
                }
            }
            (Cmd::Agentctl(Call::Workspace { .. }), result) => {
                self.opening_workspace = false;
                self.picker = None;
                self.hint = result.err();
            }
            // ペインや worktree が変わったので、次の定期を待たずに取り直す
            (Cmd::ClosePane { .. } | Cmd::Agentctl(Call::Remove { .. }), result) => {
                self.hint = result.err();
                return self.refresh_agents();
            }
            // 開けたら、前の失敗のヒントは消す
            (Cmd::Agentctl(Call::NewPane { .. }) | Cmd::ShepTui { .. }, result) => self.hint = result.err(),
            (_, Err(error)) => self.hint = Some(error),
            (_, Ok(_)) => {}
        }
        Vec::new()
    }
}

impl Role<Cmd, Incoming, Outgoing> for View {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        let mut key = None;
        let overlay_before = self.picker.is_some();
        let mut effects = match event {
            Event::Granted => {
                let mut effects = vec![Fx::SetSelectable(false), Fx::SetTimeout(REFRESH_SECS)];
                effects.extend(self.activated());
                effects
            }
            Event::Timer => {
                let mut effects = vec![Fx::SetTimeout(REFRESH_SECS)];
                if self.model.layout.is_active_tab() {
                    effects.extend(self.refresh());
                }
                effects
            }
            Event::Resize { rows, cols } => {
                self.dirty |= (self.height, self.width) != (rows, cols);
                (self.height, self.width) = (rows, cols);
                Vec::new()
            }
            Event::Tabs(tabs) => {
                self.dirty |= self.model.layout.set_tabs(tabs).changed;
                self.activated()
            }
            Event::Panes(panes) => {
                self.dirty |= self.model.layout.set_panes(panes);
                self.activated()
            }
            Event::Mode { session, .. } => {
                self.dirty |= self.model.layout.session != session;
                self.model.layout.session = session;
                Vec::new()
            }
            Event::Ext(Incoming::Highlight { matched, cwd }) => {
                clean_path(&matched).map(|path| vec![Fx::Run(Cmd::Agentctl(Call::Open { path, cwd }))]).unwrap_or_default()
            }
            Event::Ext(Incoming::Cwd { pane_id, cwd }) => self.cwd_answered(pane_id, cwd),
            Event::Ext(Incoming::NewPane(split)) => self.new_pane(split),
            Event::Ext(Incoming::Order(order)) => {
                // 読めなかったときは、今の並べ方のまま
                self.order = order.unwrap_or(self.order);
                self.dirty = true;
                Vec::new()
            }
            Event::Ext(Incoming::Attached { clients }) => {
                self.unwatched = clients == 0;
                Vec::new()
            }
            Event::Sidebar(cmd) => self.sidebar_cmd(cmd),
            Event::MenuResult(result) => self.perform(result),
            Event::MenuFailed => {
                self.menu_unavailable = true;
                self.set_hint(Some("menu unavailable".into()));
                Vec::new()
            }
            Event::CmdDone { cmd, result } => self.cmd_done(cmd, result),
            Event::Key(k) => {
                key = Some(k);
                self.on_key(k)
            }
            Event::Mouse(mouse) => self.on_mouse(mouse),
        };
        if let Some(lease) = &self.lease {
            if lease.release(key, overlay_before, &mut effects) {
                self.lease = None;
            }
        }
        effects
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.model.layout
    }
}
