use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use serde::Deserialize;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::{successor_id, Layout, TabRef};
use zellij_plugin_kit::core::lease::FocusLease;
use zellij_plugin_kit::core::list::{visible, Click, ListState, Shown};
use zellij_plugin_kit::core::popup::{Item, Kind, MenuResult, MenuSpec};
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::keys::RowKey;
use crate::core::model::{parse_sessions, validate_group_name, Model};
use crate::core::roles::REFRESH_SECS;
use crate::core::tree::{build, GroupLine, Row, TabLine};
use crate::core::{Ev, Fx, Incoming, Outgoing};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Action {
    Switch,
    GoToTab,
    RenameTab,
    RenameSession,
    CloseTab,
    KillSession,
    DeleteSession,
    NewTab,
    NewGroup,
}

impl Action {
    const ALL: [Action; 9] = [
        Action::Switch,
        Action::GoToTab,
        Action::RenameTab,
        Action::RenameSession,
        Action::CloseTab,
        Action::KillSession,
        Action::DeleteSession,
        Action::NewTab,
        Action::NewGroup,
    ];

    fn id(self) -> &'static str {
        match self {
            Action::Switch => "switch",
            Action::GoToTab => "go_to_tab",
            Action::RenameTab => "rename_tab",
            Action::RenameSession => "rename_session",
            Action::CloseTab => "close_tab",
            Action::KillSession => "kill_session",
            Action::DeleteSession => "delete_session",
            Action::NewTab => "new_tab",
            Action::NewGroup => "new_group",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Action::Switch => "Switch",
            Action::GoToTab => "Go to tab",
            Action::RenameTab => "Rename tab",
            Action::RenameSession => "Rename session",
            Action::CloseTab => "Close tab",
            Action::KillSession => "Kill session",
            Action::DeleteSession => "Delete session",
            Action::NewTab => "New tab in this repo",
            Action::NewGroup => "New group",
        }
    }

    fn from_id(id: &str) -> Option<Action> {
        Action::ALL.into_iter().find(|a| a.id() == id)
    }

    fn item(self, title: &str) -> Item {
        let kind = match self {
            Action::RenameTab | Action::RenameSession => Kind::Input { prefill: title.to_string() },
            _ => Kind::Run,
        };
        Item::new(self.id(), self.label(), kind)
    }
}

#[derive(Deserialize)]
struct ZellijTab {
    position: usize,
    tab_id: u64,
    name: String,
    #[serde(default)]
    active: bool,
}

/// 描画に要る、今の画面の中身。
pub enum Screen<'a> {
    Collapsed,
    Tree { hint: Option<&'a str>, rows: &'a [Row<'a>], selected: Option<usize> },
}

#[derive(Default)]
pub struct View {
    model: Model,
    list: ListState<RowKey>,
    expanded: BTreeSet<String>,
    hint: Option<String>,
    collapsed: bool,
    lease: Option<FocusLease>,
    width: usize,
    height: usize,
    menu_unavailable: bool,
    dirty: bool,
    group_layout: Option<String>,
}

const DEFAULT_GROUP_LAYOUT: &str = "workspace";

impl View {
    pub fn new(config: &BTreeMap<String, String>) -> View {
        View { group_layout: config.get("layout").cloned(), ..View::default() }
    }

    fn active_repo(&self) -> Option<&PathBuf> {
        self.model.layout.tabs.iter().find(|t| t.active).and_then(|t| self.model.repos.get(&t.tab_id))
    }

    fn fetch(&self) -> Vec<Fx> {
        let mut effects = vec![Fx::Run(Cmd::ListSessions)];
        for group in &self.model.groups {
            if !group.current && !group.exited && self.expanded.contains(&group.name) {
                effects.push(Fx::Run(Cmd::SessionTabs { session: group.name.clone() }));
            }
        }
        effects
    }

    fn with_rows<R>(&self, f: impl FnOnce(&[Row<'_>]) -> R) -> R {
        let m = &self.model;
        let tab_lines = |tabs: &[TabRef], session: Option<&str>| {
            let mut lines: Vec<TabLine> = tabs
                .iter()
                .map(|t| TabLine {
                    position: t.position,
                    tab_id: t.tab_id,
                    name: t.name.clone(),
                    active: t.active,
                    session: session.map(str::to_string),
                    repo: session.is_none().then(|| m.repos.get(&t.tab_id).cloned()).flatten(),
                    badge: if session.is_none() { m.badges.tab(t.tab_id) } else { String::new() },
                })
                .collect();
            lines.sort_by_key(|t| t.position);
            lines
        };
        let groups: Vec<GroupLine> = m
            .groups
            .iter()
            .map(|g| GroupLine { name: g.name.clone(), current: g.current, expanded: self.expanded.contains(&g.name), exited: g.exited })
            .collect();
        // EXITED は、展開していない限りまとめて数だけ見せる
        let exited_hidden = groups.iter().filter(|g| g.exited && !g.current && !g.expanded).count();
        let groups: Vec<GroupLine> = groups.into_iter().filter(|g| !(g.exited && !g.current && !g.expanded)).collect();
        let current = tab_lines(&m.layout.tabs, None);
        let others: Vec<(String, Vec<TabLine>)> = groups
            .iter()
            .filter(|g| !g.current && g.expanded && !g.exited)
            .map(|g| (g.name.clone(), tab_lines(m.other_tabs.get(&g.name).map_or(&[][..], Vec::as_slice), Some(&g.name))))
            .collect();
        let rows = build(&groups, exited_hidden, &current, &others);
        f(&rows)
    }

    /// 今の画面の中身。`Row` は一時の値を借りるので、使う側の関数に渡す。
    pub fn with_screen<R>(&self, f: impl FnOnce(Screen<'_>) -> R) -> R {
        if self.collapsed {
            return f(Screen::Collapsed);
        }
        self.with_rows(|rows| {
            let selected = rows.iter().position(|row| row.selectable && row.key.is_some() && row.key == self.list.selected);
            f(Screen::Tree { hint: self.hint.as_deref(), rows, selected })
        })
    }

    /// 画面に出ている行。クリックの当たり判定と描画が、同じ並びを使う。
    fn shown(&self) -> Vec<Shown> {
        self.with_screen(|screen| match screen {
            Screen::Collapsed => Vec::new(),
            Screen::Tree { hint, rows, selected } => visible(usize::from(hint.is_some()), rows.len().max(1), selected, self.height),
        })
    }

    fn target_at(&self, line: usize) -> Option<RowKey> {
        self.with_screen(|screen| {
            let Screen::Tree { rows, .. } = screen else { return None };
            match self.shown().get(line)? {
                Shown::Header(_) => None,
                Shown::Body(at) => rows.get(*at).and_then(|row| row.key.clone()),
            }
        })
    }

    /// 行が画面のどこにあるか（出ていなければ先頭）。
    fn line_of(&self, key: &RowKey) -> usize {
        (0..self.shown().len()).find(|line| self.target_at(*line).as_ref() == Some(key)).unwrap_or(0)
    }

    fn selectable_keys(&self) -> Vec<RowKey> {
        self.with_rows(|rows| rows.iter().filter(|r| r.selectable).filter_map(|r| r.key.clone()).collect())
    }

    fn set_hint(&mut self, hint: Option<String>) {
        if self.hint != hint {
            self.hint = hint;
            self.dirty = true;
        }
    }

    fn toggle_group(&mut self, name: &str) -> Vec<Fx> {
        self.dirty = true;
        if self.expanded.remove(name) {
            return Vec::new();
        }
        self.expanded.insert(name.to_string());
        // 終わったセッションにはタブを尋ねられない。隠れた行の選択に Enter を押すと、ここに来る
        let exited = self.model.groups.iter().any(|g| g.name == name && g.exited);
        if exited {
            return Vec::new();
        }
        vec![Fx::Run(Cmd::SessionTabs { session: name.to_string() })]
    }

    fn go_to_tab(&self, session: &str, id: u64) -> Vec<Fx> {
        self.model
            .other_tabs
            .get(session)
            .and_then(|tabs| tabs.iter().find(|t| t.tab_id == id))
            .map(|t| vec![Fx::SwitchSessionTab { name: session.to_string(), position: t.position }])
            .unwrap_or_default()
    }

    fn activate(&mut self, key: &RowKey) -> Vec<Fx> {
        match key {
            RowKey::Group(name) => self.toggle_group(&name.clone()),
            RowKey::Tab { session: None, id } => {
                self.model.layout.tab(*id).map(|t| vec![Fx::FocusTab { position: t.position }]).unwrap_or_default()
            }
            RowKey::Tab { session: Some(session), id } => self.go_to_tab(session, *id),
            RowKey::GroupsHeader => {
                let line = self.line_of(key);
                self.open_menu(self.menu_spec(key), line)
            }
            RowKey::Repo(_) => Vec::new(),
        }
    }

    fn new_group(&mut self, name: String) -> Vec<Fx> {
        if self.model.groups.iter().any(|group| group.name == name) {
            return vec![Fx::SwitchSession { name }];
        }
        match validate_group_name(&name) {
            Ok(()) => {
                let cwd = self.active_repo().cloned();
                let layout = self.group_layout.clone().unwrap_or_else(|| DEFAULT_GROUP_LAYOUT.to_string());
                vec![Fx::Ext(Outgoing::SwitchSessionWithLayout { name, cwd, layout })]
            }
            Err(hint) => {
                self.set_hint(Some(hint));
                Vec::new()
            }
        }
    }

    /// アクティブなタブを閉じるときは、先に直前に見ていたタブ（なければ左隣）へ移る。
    fn close_tab(&self, id: u64) -> Vec<Fx> {
        let layout = &self.model.layout;
        let mut effects = Vec::new();
        if layout.tab(id).is_some_and(|t| t.active) {
            let next = successor_id(id, &layout.mru, &layout.tabs, |other| other != id).and_then(|next| layout.tab(next));
            effects.extend(next.map(|tab| Fx::FocusTab { position: tab.position }));
        }
        effects.push(Fx::CloseTab { tab_id: id });
        effects
    }

    fn menu_spec(&self, key: &RowKey) -> Option<MenuSpec> {
        let m = &self.model;
        let spec = |title: String, actions: Vec<Action>| MenuSpec {
            target: serde_json::to_string(key).unwrap_or_default(),
            items: actions.iter().map(|a| a.item(&title)).collect(),
            title,
            notes: Vec::new(),
            dialog: false,
        };
        match key {
            RowKey::GroupsHeader => {
                let mut spec = spec("GROUPS".into(), vec![Action::NewGroup]);
                let prefill = self.active_repo().and_then(|repo| repo.file_name()).map(|n| n.to_string_lossy().into_owned());
                spec.items[0].kind = Kind::Input { prefill: prefill.unwrap_or_default() };
                Some(spec)
            }
            RowKey::Group(name) => {
                let group = m.groups.iter().find(|g| &g.name == name)?;
                let mut spec = if group.current {
                    spec(name.clone(), vec![Action::RenameSession])
                } else {
                    let end = if group.exited { Action::DeleteSession } else { Action::KillSession };
                    spec(name.clone(), vec![Action::Switch, end])
                };
                if group.exited {
                    if let Some(switch) = spec.items.iter_mut().find(|i| i.id == Action::Switch.id()) {
                        switch.label = "Switch (resurrect)".into();
                    }
                }
                Some(spec)
            }
            RowKey::Tab { session: None, id } => {
                let tab = m.layout.tab(*id)?;
                let mut actions = Vec::new();
                // アクティブなタブへの Switch は意味がない
                if !tab.active {
                    actions.push(Action::Switch);
                }
                actions.extend([Action::RenameTab, Action::CloseTab]);
                if m.repos.contains_key(id) {
                    actions.push(Action::NewTab);
                }
                Some(spec(tab.name.clone(), actions))
            }
            RowKey::Tab { session: Some(session), id } => {
                let tab = m.other_tabs.get(session)?.iter().find(|t| t.tab_id == *id)?;
                Some(spec(tab.name.clone(), vec![Action::GoToTab, Action::RenameTab, Action::CloseTab]))
            }
            RowKey::Repo(root) => {
                let title = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
                Some(spec(title, vec![Action::NewTab]))
            }
        }
    }

    fn open_menu(&mut self, spec: Option<MenuSpec>, anchor_line: usize) -> Vec<Fx> {
        let Some(spec) = spec else { return Vec::new() };
        let layout = &self.model.layout;
        let (Some(origin), Some(pane), false) = (layout.own_id, layout.own_pane(), self.menu_unavailable) else {
            self.set_hint(Some("menu unavailable".into()));
            return Vec::new();
        };
        let Some(url) = pane.plugin_url.clone() else {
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
            let line = serde_json::from_str::<RowKey>(&result.target).map_or(0, |key| self.line_of(&key));
            return self.open_menu(Some(next), line);
        }
        let (Ok(target), Some(action)) = (serde_json::from_str::<RowKey>(&result.target), Action::from_id(&result.item)) else {
            return Vec::new();
        };
        if let (Action::NewGroup, RowKey::GroupsHeader, Some(name)) = (action, &target, &result.text) {
            return self.new_group(name.clone());
        }
        let m = &self.model;
        match (action, target, result.text) {
            (Action::Switch, RowKey::Group(name), _) => vec![Fx::SwitchSession { name }],
            (Action::Switch, RowKey::Tab { session: None, id }, _) => {
                m.layout.tab(id).map(|t| vec![Fx::FocusTab { position: t.position }]).unwrap_or_default()
            }
            (Action::GoToTab, RowKey::Tab { session: Some(session), id }, _) => self.go_to_tab(&session, id),
            (Action::RenameTab, RowKey::Tab { session: None, id }, Some(name)) => vec![Fx::RenameTab { tab_id: id, name }],
            (Action::RenameTab, RowKey::Tab { session: Some(session), id }, Some(name)) => {
                vec![Fx::Run(Cmd::RenameTabIn { session, tab_id: id, name })]
            }
            (Action::RenameSession, RowKey::Group(_), Some(name)) => vec![Fx::RenameSession { name }],
            (Action::CloseTab, RowKey::Tab { session: None, id }, _) => self.close_tab(id),
            (Action::CloseTab, RowKey::Tab { session: Some(session), id }, _) => {
                vec![Fx::Run(Cmd::CloseTabIn { session, tab_id: id })]
            }
            (Action::KillSession, RowKey::Group(name), _) => vec![Fx::Run(Cmd::KillSession { name })],
            (Action::DeleteSession, RowKey::Group(name), _) => vec![Fx::Run(Cmd::DeleteSession { name })],
            (Action::NewTab, RowKey::Repo(root), _) => vec![Fx::NewTab { cwd: Some(root) }],
            (Action::NewTab, RowKey::Tab { session: None, id }, _) => {
                vec![Fx::NewTab { cwd: m.repos.get(&id).cloned() }]
            }
            _ => Vec::new(),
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
                self.lease = Some(lease);
                effects
            }
            SidebarCmd::NewGroup => {
                let line = self.line_of(&RowKey::GroupsHeader);
                // キーの近道は、一覧を挟まず名前の入力から始める
                let dialog = self.menu_spec(&RowKey::GroupsHeader).map(|spec| MenuSpec { dialog: true, ..spec });
                self.open_menu(dialog, line)
            }
            // worktree は agents が作る
            SidebarCmd::NewWorktree => Vec::new(),
        }
    }

    fn on_key(&mut self, key: Key) -> Vec<Fx> {
        self.set_hint(None);
        match key {
            Key::Down | Key::Char('j') => self.dirty |= self.list.step(&self.selectable_keys(), true),
            Key::Up | Key::Char('k') => self.dirty |= self.list.step(&self.selectable_keys(), false),
            Key::Enter => {
                if let Some(selected) = self.list.selected.clone() {
                    return self.activate(&selected);
                }
            }
            Key::Char('m') => {
                if let Some(selected) = self.list.selected.clone() {
                    let line = self.line_of(&selected);
                    return self.open_menu(self.menu_spec(&selected), line);
                }
            }
            Key::Esc | Key::Backspace | Key::CtrlC | Key::Char(_) => {}
        }
        Vec::new()
    }

    fn on_mouse(&mut self, mouse: Mouse) -> Vec<Fx> {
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
                if let Some(key) = clicked {
                    let selectable = self.selectable_keys();
                    self.dirty |= self.list.select(Some(key.clone()).filter(|k| selectable.contains(k)));
                    return self.open_menu(self.menu_spec(&key), line);
                }
            }
            Mouse::LeftClick { at_ms, .. } => {
                self.dirty = true;
                return match self.list.click(clicked, at_ms, &self.selectable_keys()) {
                    // グループの行は 1 回のクリックで展開 / 折りたたむ
                    Some(Click::Single(RowKey::Group(name))) => self.toggle_group(&name),
                    // ダブルクリックは 1 回目のトグルを元に戻し、そのセッションへ切り替える
                    Some(Click::Double(RowKey::Group(name))) => {
                        let _ = self.toggle_group(&name);
                        vec![Fx::SwitchSession { name }]
                    }
                    Some(Click::Double(key)) => self.activate(&key),
                    _ => Vec::new(),
                };
            }
        }
        Vec::new()
    }

    fn cmd_done(&mut self, cmd: Cmd, result: Result<String, String>) -> Vec<Fx> {
        self.dirty = true;
        match (cmd, result) {
            (Cmd::ListSessions, Ok(out)) => {
                self.model.groups = parse_sessions(&out, self.model.layout.session.as_deref());
                Vec::new()
            }
            (Cmd::SessionTabs { session }, Ok(out)) => {
                if let Ok(tabs) = serde_json::from_str::<Vec<ZellijTab>>(&out) {
                    let tabs = tabs
                        .into_iter()
                        .map(|t| TabRef { position: t.position, tab_id: t.tab_id, name: t.name, active: t.active })
                        .collect();
                    self.model.other_tabs.insert(session, tabs);
                }
                Vec::new()
            }
            (Cmd::KillSession { .. } | Cmd::DeleteSession { .. }, Ok(_)) => vec![Fx::Run(Cmd::ListSessions)],
            (_, Err(error)) => {
                self.hint = Some(error);
                Vec::new()
            }
            (_, Ok(_)) => Vec::new(),
        }
    }
}

impl Role<Cmd, Incoming, Outgoing> for View {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        let was_active = self.model.layout.is_active_tab();
        let mut key = None;
        let mut effects = match event {
            Event::Granted => vec![Fx::SetSelectable(false), Fx::Run(Cmd::ListSessions), Fx::SetTimeout(REFRESH_SECS)],
            Event::Timer => {
                let mut effects = if self.model.layout.is_active_tab() { self.fetch() } else { Vec::new() };
                effects.push(Fx::SetTimeout(REFRESH_SECS));
                effects
            }
            Event::Resize { rows, cols } => {
                self.dirty |= (self.height, self.width) != (rows, cols);
                (self.height, self.width) = (rows, cols);
                Vec::new()
            }
            Event::Tabs(tabs) => {
                self.dirty |= self.model.layout.set_tabs(tabs).changed;
                Vec::new()
            }
            Event::Panes(panes) => {
                self.dirty |= self.model.layout.set_panes(panes);
                Vec::new()
            }
            Event::Mode { session, .. } => {
                self.dirty |= self.model.layout.session != session;
                self.model.layout.session = session;
                Vec::new()
            }
            Event::Ext(Incoming::Badges(badges)) => {
                self.dirty |= self.model.badges.apply(badges);
                Vec::new()
            }
            Event::Ext(Incoming::Repos(repos)) => {
                self.dirty |= self.model.repos != repos;
                self.model.repos = repos;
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
            _ => Vec::new(),
        };
        if let Some(lease) = &self.lease {
            if lease.release(key, false, &mut effects) {
                self.lease = None;
            }
        }
        if !was_active && self.model.layout.is_active_tab() {
            effects.extend(self.fetch());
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
