//! 本物と同じく、応える前のグループには移れず、閉じたペインは一覧から消える。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};

use agentctl::core::domain::groups::SessionInfo;
use agentctl::core::domain::pane::PaneInfo;
use agentctl::core::error::{Error, Result};
use agentctl::core::ports::zellij::Zellij;
use agentctl_types::Split;

mod layout;

pub use layout::Layout;

#[derive(Clone)]
pub struct OpenedTab {
    pub name: String,
    pub cwd: PathBuf,
    pub focus: bool,
    pub layout: Layout,
}

/// `new_pane` で開いたペイン。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpenedPane {
    pub session: Option<String>,
    pub split: Split,
    pub cwd: Option<PathBuf>,
}

/// `set_resurrect_command` で決めた、再開するときのコマンド。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Resurrect {
    pub session: Option<String>,
    pub pane_id: u32,
    pub cwd: PathBuf,
    pub command: String,
}

/// `pipe` で送ったもの。`delivered` は、成功したか。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pipe {
    pub session: Option<String>,
    pub name: String,
    pub payload: String,
    pub delivered: bool,
}

struct Group {
    name: String,
    current: bool,
    exited: bool,
    cwd: Option<PathBuf>,
    panes: Vec<PaneInfo>,
    listing_fails: Option<String>,
    screens: HashMap<u32, String>,
    polls_until_ready: Option<u32>,
}

impl Group {
    fn new(name: &str) -> Self {
        Self {
            name: name.into(),
            current: false,
            exited: false,
            cwd: None,
            panes: Vec::new(),
            listing_fails: None,
            screens: HashMap::new(),
            polls_until_ready: Some(0),
        }
    }
}

#[derive(Default)]
struct Failing {
    closing: bool,
    focusing: bool,
    creating: bool,
    deleting: bool,
    new_pane: bool,
    resurrect: bool,
    pipe: bool,
}

struct State {
    active: bool,
    cannot_run: bool,
    groups: Vec<Group>,
    new_group_polls: Option<u32>,
    cannot_open_tabs: bool,
    failing: Failing,
    asked_exited: Vec<String>,
    tabs: Vec<OpenedTab>,
    new_panes: Vec<OpenedPane>,
    list_calls: usize,
    resurrects: Vec<Resurrect>,
    cleared: Vec<(Option<String>, u32)>,
    pipes: Vec<Pipe>,
    focused: Option<(String, u32)>,
}

pub struct FakeZellij {
    state: Mutex<State>,
}

impl Default for FakeZellij {
    fn default() -> Self {
        Self {
            state: Mutex::new(State {
                active: true,
                cannot_run: false,
                groups: Vec::new(),
                new_group_polls: Some(0),
                cannot_open_tabs: false,
                failing: Failing::default(),
                asked_exited: Vec::new(),
                tabs: Vec::new(),
                new_panes: Vec::new(),
                list_calls: 0,
                resurrects: Vec::new(),
                cleared: Vec::new(),
                pipes: Vec::new(),
                focused: None,
            }),
        }
    }
}

fn find_group<'a>(state: &'a mut State, name: &str) -> Result<&'a mut Group> {
    state.groups.iter_mut().find(|group| group.name == name).ok_or_else(|| Error::process(format!("no session named {name}")))
}

impl FakeZellij {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn session(&self, name: &str) -> SessionBuilder<'_> {
        let mut state = self.state();
        if state.groups.iter().all(|group| group.name != name) {
            state.groups.push(Group::new(name));
        }
        SessionBuilder { zellij: self, name: name.into() }
    }

    pub fn outside(&self) {
        self.state().active = false;
    }

    pub fn cannot_run(&self) {
        self.state().cannot_run = true;
    }

    pub fn new_groups_respond_after(&self, polls: u32) {
        self.state().new_group_polls = Some(polls);
    }

    pub fn new_groups_never_respond(&self) {
        self.state().new_group_polls = None;
    }

    pub fn cannot_open_tabs(&self) {
        self.state().cannot_open_tabs = true;
    }

    pub fn closing_fails(&self) {
        self.state().failing.closing = true;
    }

    pub fn focus_fails(&self) {
        self.state().failing.focusing = true;
    }

    pub fn creating_groups_fails(&self) {
        self.state().failing.creating = true;
    }

    pub fn deleting_groups_fails(&self) {
        self.state().failing.deleting = true;
    }

    pub fn resurrecting_fails(&self) {
        self.state().failing.resurrect = true;
    }

    pub fn new_pane_fails(&self) {
        self.state().failing.new_pane = true;
    }

    pub fn piping_fails(&self) {
        self.state().failing.pipe = true;
    }
}

impl FakeZellij {
    pub fn tabs(&self) -> Vec<OpenedTab> {
        self.state().tabs.clone()
    }

    /// `clear_resurrect_command` で消した（セッション、ペイン）。
    pub fn cleared_resurrects(&self) -> Vec<(Option<String>, u32)> {
        self.state().cleared.clone()
    }

    /// `pipe` で送ったもの（失敗したものも含む）。
    pub fn pipes(&self) -> Vec<Pipe> {
        self.state().pipes.clone()
    }

    pub fn resurrect_commands(&self) -> Vec<Resurrect> {
        self.state().resurrects.clone()
    }

    pub fn list_panes_calls(&self) -> usize {
        self.state().list_calls
    }

    pub fn new_panes(&self) -> Vec<OpenedPane> {
        self.state().new_panes.clone()
    }

    pub fn focused(&self) -> Option<(String, u32)> {
        self.state().focused.clone()
    }

    pub fn group_names(&self) -> Vec<String> {
        self.state().groups.iter().map(|group| group.name.clone()).collect()
    }

    pub fn current_group(&self) -> Option<String> {
        self.state().groups.iter().find(|group| group.current).map(|group| group.name.clone())
    }

    pub fn group_cwd(&self, name: &str) -> Option<PathBuf> {
        self.state().groups.iter().find(|group| group.name == name).and_then(|group| group.cwd.clone())
    }

    pub fn exited_sessions_asked_about(&self) -> Vec<String> {
        self.state().asked_exited.clone()
    }

    pub fn panes(&self, session: &str) -> Vec<u32> {
        self.state()
            .groups
            .iter()
            .find(|group| group.name == session)
            .map(|group| group.panes.iter().filter(|pane| !pane.is_plugin).map(|pane| pane.id).collect())
            .unwrap_or_default()
    }

    pub fn tab_ids(&self, session: &str) -> Vec<u64> {
        let mut ids: Vec<u64> = self
            .state()
            .groups
            .iter()
            .find(|group| group.name == session)
            .map(|group| group.panes.iter().map(|pane| pane.tab_id).collect())
            .unwrap_or_default();
        ids.sort_unstable();
        ids.dedup();
        ids
    }
}

pub struct SessionBuilder<'a> {
    zellij: &'a FakeZellij,
    name: String,
}

impl SessionBuilder<'_> {
    fn with_group<T>(&self, f: impl FnOnce(&mut Group) -> T) -> T {
        let mut state = self.zellij.state();
        f(find_group(&mut state, &self.name).expect("the session exists"))
    }

    pub fn current(self) -> Self {
        {
            let mut state = self.zellij.state();
            for group in &mut state.groups {
                group.current = group.name == self.name;
            }
        }
        self
    }

    pub fn exited(self) -> Self {
        self.with_group(|group| group.exited = true);
        self
    }

    pub fn listing_fails(self, reason: &str) -> Self {
        self.with_group(|group| group.listing_fails = Some(reason.into()));
        self
    }

    fn add(&self, tab: u64, pane: PaneInfo, screen: Option<&str>) -> u32 {
        self.with_group(|group| {
            // 端末とプラグインは別の番号（`terminal_N` はプラグインを指さない）
            let id = group.panes.iter().filter(|other| other.is_plugin == pane.is_plugin).map(|other| other.id + 1).max().unwrap_or(0);
            if let Some(screen) = screen {
                group.screens.insert(id, screen.into());
            }
            group.panes.push(PaneInfo { id, tab_id: tab, tab_name: format!("tab{tab}"), ..pane });
            id
        })
    }

    fn terminal(command: Option<&str>, cwd: &Path, title: &str) -> PaneInfo {
        PaneInfo {
            pane_command: command.map(str::to_string),
            pane_cwd: Some(cwd.to_path_buf()),
            title: title.into(),
            ..PaneInfo::default()
        }
    }

    pub fn shell(&self, tab: u64, cwd: &Path) -> u32 {
        self.add(tab, Self::terminal(Some("zsh"), cwd, "zsh"), Some("user@host ~ % "))
    }

    pub fn claude(&self, tab: u64, cwd: &Path, screen: &str) -> u32 {
        self.add(tab, Self::terminal(Some("/nix/store/x/bin/claude --resume"), cwd, "agentctl run-claude"), Some(screen))
    }

    pub fn claude_with_unreadable_screen(&self, tab: u64, cwd: &Path) -> u32 {
        self.add(tab, Self::terminal(Some("claude"), cwd, "agentctl run-claude"), None)
    }

    pub fn finished_claude(&self, tab: u64, cwd: &Path) -> u32 {
        self.add(tab, PaneInfo { exited: true, ..Self::terminal(Some("claude"), cwd, "claude") }, None)
    }

    pub fn unknown_command(&self, tab: u64, cwd: &Path) -> u32 {
        self.add(tab, Self::terminal(None, cwd, "?"), None)
    }

    pub fn plugin(&self, tab: u64) -> u32 {
        self.add(
            tab,
            PaneInfo { is_plugin: true, pane_command: Some("claude".into()), title: "file:/x.wasm".into(), ..PaneInfo::default() },
            None,
        )
    }

    pub fn plugin_running(&self, tab: u64, command: &str) -> u32 {
        self.add(
            tab,
            PaneInfo { is_plugin: true, pane_command: Some(command.into()), title: "file:/x.wasm".into(), ..PaneInfo::default() },
            None,
        )
    }

    pub fn finished(&self, tab: u64, cwd: &Path, command: &str) -> u32 {
        self.add(tab, PaneInfo { exited: true, ..Self::terminal(Some(command), cwd, command) }, None)
    }

    pub fn running(&self, tab: u64, cwd: &Path, command: &str) -> u32 {
        self.add(tab, Self::terminal(Some(command), cwd, command), None)
    }

    pub fn nvim(&self, tab: u64, cwd: &Path, socket: &Path) -> u32 {
        self.running(tab, cwd, &format!("nvim --listen {} .", socket.display()))
    }
}

impl Zellij for FakeZellij {
    fn active(&self) -> bool {
        self.state().active
    }

    fn new_tab(&self, name: &str, cwd: &Path, layout: &str, focus: bool) -> Result<Option<u64>> {
        let mut state = self.state();
        if state.cannot_open_tabs {
            return Err(Error::process("zellij new-tab failed"));
        }
        // 本物の Zellij と同じく、この場で読んで検査する
        let layout = Layout::parse(layout).map_err(Error::process)?;
        state.tabs.push(OpenedTab { name: name.into(), cwd: cwd.to_path_buf(), focus, layout });
        Ok(Some(state.tabs.len() as u64))
    }

    fn new_pane(&self, session: Option<&str>, split: Split, cwd: Option<&Path>) -> Result<()> {
        let mut state = self.state();
        if state.failing.new_pane {
            return Err(Error::process("zellij new-pane failed"));
        }
        state.new_panes.push(OpenedPane { session: session.map(str::to_string), split, cwd: cwd.map(Path::to_path_buf) });
        Ok(())
    }

    fn set_resurrect_command(&self, session: Option<&str>, pane_id: u32, cwd: &Path, command: &str) -> Result<()> {
        let mut state = self.state();
        if state.failing.resurrect {
            return Err(Error::process("zellij set-resurrect-command failed"));
        }
        state.resurrects.push(Resurrect { session: session.map(str::to_string), pane_id, cwd: cwd.to_path_buf(), command: command.into() });
        Ok(())
    }

    fn clear_resurrect_command(&self, session: Option<&str>, pane_id: u32) -> Result<()> {
        let mut state = self.state();
        if state.failing.resurrect {
            return Err(Error::process("zellij set-resurrect-command failed"));
        }
        state.cleared.push((session.map(str::to_string), pane_id));
        Ok(())
    }

    fn pipe(&self, session: Option<&str>, name: &str, payload: &str) -> Result<()> {
        let mut state = self.state();
        let delivered = !state.failing.pipe;
        state.pipes.push(Pipe { session: session.map(str::to_string), name: name.into(), payload: payload.into(), delivered });
        if !delivered {
            return Err(Error::process("zellij pipe failed"));
        }
        Ok(())
    }

    fn sessions(&self) -> Result<Vec<SessionInfo>> {
        let state = self.state();
        if state.cannot_run {
            return Err(Error::process("failed to run zellij"));
        }
        Ok(state
            .groups
            .iter()
            .map(|group| SessionInfo { name: group.name.clone(), current: group.current, exited: group.exited })
            .collect())
    }

    fn list_panes(&self, session: &str) -> Result<Vec<PaneInfo>> {
        let mut state = self.state();
        state.list_calls += 1;
        let group = find_group(&mut state, session)?;
        if group.exited {
            state.asked_exited.push(session.to_string());
            return Err(Error::process(format!("session {session} has exited")));
        }
        match &group.listing_fails {
            Some(reason) => Err(Error::process(reason.clone())),
            None => Ok(group.panes.clone()),
        }
    }

    fn dump_screen(&self, session: &str, pane_id: u32) -> Result<String> {
        let mut state = self.state();
        find_group(&mut state, session)?
            .screens
            .get(&pane_id)
            .cloned()
            .ok_or_else(|| Error::process(format!("zellij dump-screen failed in {session}")))
    }

    fn close_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        let mut state = self.state();
        if state.failing.closing {
            return Err(Error::process("zellij close-pane failed"));
        }
        // `terminal_N` は端末ペインだけを指す
        find_group(&mut state, session)?.panes.retain(|pane| pane.is_plugin || pane.id != pane_id);
        Ok(())
    }

    fn close_tab(&self, session: &str, tab_id: u64) -> Result<()> {
        let mut state = self.state();
        if state.failing.closing {
            return Err(Error::process("zellij close-tab failed"));
        }
        find_group(&mut state, session)?.panes.retain(|pane| pane.tab_id != tab_id);
        Ok(())
    }

    fn focus_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        let mut state = self.state();
        if state.failing.focusing {
            return Err(Error::process("zellij focus-pane-id failed"));
        }
        if !find_group(&mut state, session)?.panes.iter().any(|pane| !pane.is_plugin && pane.id == pane_id) {
            return Err(Error::process(format!("no terminal pane {pane_id} in {session}")));
        }
        state.focused = Some((session.to_string(), pane_id));
        Ok(())
    }

    fn create_session(&self, name: &str, cwd: &Path) -> Result<()> {
        let mut state = self.state();
        if state.failing.creating {
            return Err(Error::process("zellij attach --create-background failed"));
        }
        let mut created = Group::new(name);
        // 本物の新しいセッションは、シェルのペインが 1 つある
        created.panes.push(PaneInfo {
            id: 0,
            tab_id: 0,
            tab_name: "Tab #1".into(),
            pane_command: Some("zsh".into()),
            pane_cwd: Some(cwd.to_path_buf()),
            title: "zsh".into(),
            ..PaneInfo::default()
        });
        created.screens.insert(0, "user@host ~ % ".into());
        created.cwd = Some(cwd.to_path_buf());
        created.polls_until_ready = state.new_group_polls;
        state.groups.push(created);
        Ok(())
    }

    fn session_ready(&self, name: &str) -> bool {
        let mut state = self.state();
        let Ok(group) = find_group(&mut state, name) else { return false };
        match &mut group.polls_until_ready {
            Some(0) => true,
            Some(left) => {
                *left -= 1;
                false
            }
            None => false,
        }
    }

    fn switch_session(&self, name: &str, _: Option<&Path>) -> Result<()> {
        let mut state = self.state();
        // 応える前に当てると、本物は「見つからない」と答える
        if find_group(&mut state, name)?.polls_until_ready != Some(0) {
            return Err(Error::process(format!("no session named {name}")));
        }
        for group in &mut state.groups {
            group.current = group.name == name;
        }
        Ok(())
    }

    fn delete_session(&self, name: &str) -> Result<()> {
        let mut state = self.state();
        if state.failing.deleting {
            return Err(Error::process("zellij delete-session failed"));
        }
        // 無いものを消しても、消えているという目的は果たせている（本物の `delete_session` も通る）
        if let Ok(group) = find_group(&mut state, name) {
            if group.polls_until_ready != Some(0) {
                return Err(Error::process(format!("no session named {name}")));
            }
        }
        state.groups.retain(|group| group.name != name);
        Ok(())
    }
}
