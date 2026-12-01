use std::collections::BTreeMap;

use zellij_plugin_kit::core::badges::{self, Badges};
use zellij_plugin_kit::core::event::Event as Ev;
use zellij_plugin_kit::core::popup::popup_config;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::infrastructure::{apply, granted_once, popup_denied, translate, translate_pipe, unix_now_ms};
use zellij_plugin_kit::presentation::Draw;
use zellij_tile::prelude::*;

use crate::core::cmd::Cmd;
use crate::core::roles::{bar::Bar, daemon::Daemon, popup::Popup, view::View, Mode};
use crate::core::{pipes, Incoming, Outgoing};

/// API を足すときは、Zellij の `zellij-server/src/plugins/zellij_exports.rs`（`required_permission`）の対応表で要る権限を確かめる。
const PERMISSIONS: [PermissionType; 4] = [
    PermissionType::ReadApplicationState,
    PermissionType::ChangeApplicationState,
    PermissionType::RunCommands,
    // plugin id を指定した送信（浮動メニューの結果、daemon が配るリポジトリ）に要る
    PermissionType::MessageAndLaunchOtherPlugins,
];

/// 役と、その描画。
pub trait Pane: Role<Cmd, Incoming, Outgoing> + Draw {}
impl<T: Role<Cmd, Incoming, Outgoing> + Draw> Pane for T {}

/// 設定の `mode` から役を作る。浮動メニューは内容と呼び出し元が要る。
pub fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane>> {
    Some(match mode {
        Mode::View => Box::new(View::new(config)),
        Mode::Daemon => Box::<Daemon>::default(),
        Mode::Bar => Box::<Bar>::default(),
        Mode::Popup => {
            let (spec, origin) = popup_config(config)?;
            Box::new(Popup::new(spec, origin))
        }
    })
}

#[derive(Default)]
pub struct Plugin {
    role: Option<Box<dyn Pane>>,
    mode: Option<Mode>,
    origin: Option<u32>,
    started: bool,
}

fn subscriptions(mode: Mode) -> Vec<EventType> {
    let mut events = vec![EventType::PermissionRequestResult];
    match mode {
        Mode::Daemon => events.extend([
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::CwdChanged,
        ]),
        Mode::View => events.extend([
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::Key,
            EventType::Mouse,
        ]),
        Mode::Bar => events.push(EventType::ModeUpdate),
        Mode::Popup => events.extend([EventType::RunCommandResult, EventType::Key, EventType::Mouse]),
    }
    events
}

fn translate_own(event: &Event) -> Option<Ev<crate::core::cmd::Cmd, Incoming>> {
    match event {
        Event::CwdChanged(PaneId::Terminal(pane_id), cwd, _) => Some(Ev::Ext(Incoming::Cwd { pane_id: *pane_id, cwd: cwd.clone() })),
        _ => None,
    }
}

fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<crate::core::Ev> {
    match name {
        badges::PIPE => payload.and_then(|p| serde_json::from_str::<Badges>(p).ok()).map(|b| Ev::Ext(Incoming::Badges(b))),
        pipes::REPOS => payload.and_then(|p| serde_json::from_str(p).ok()).map(|repos| Ev::Ext(Incoming::Repos(repos))),
        name => translate_pipe(name, payload),
    }
}

impl Plugin {
    fn run(&mut self, effects: Vec<crate::core::Fx>) -> Vec<crate::core::Ev> {
        let mut follow_up = Vec::new();
        for effect in effects {
            match apply(effect) {
                Some(Outgoing::QueryCwd { pane_id }) => {
                    if let Ok(cwd) = get_pane_cwd(PaneId::Terminal(pane_id)) {
                        follow_up.push(Ev::Ext(Incoming::Cwd { pane_id, cwd }));
                    }
                }
                Some(Outgoing::PushRepos { to, json }) => {
                    for id in to {
                        zellij_plugin_kit::infrastructure::send(id, pipes::REPOS, Some(json.clone()));
                    }
                }
                Some(Outgoing::SwitchSessionWithLayout { name, cwd, layout }) => {
                    switch_session_with_layout(Some(&name), LayoutInfo::File(layout, LayoutMetadata::default()), cwd);
                }
                None => {}
            }
        }
        follow_up
    }

    fn dispatch(&mut self, event: crate::core::Ev) -> bool {
        let mut queue = vec![event];
        let mut dirty = false;
        while let Some(event) = queue.pop() {
            let Some(mut role) = self.role.take() else { return dirty };
            role.layout_mut().now = unix_now_ms() / 1000;
            let effects = role.handle(event);
            dirty |= role.take_dirty();
            self.role = Some(role);
            queue.extend(self.run(effects));
        }
        dirty
    }
}

impl ZellijPlugin for Plugin {
    fn load(&mut self, configuration: BTreeMap<String, String>) {
        let mode = Mode::from_config(configuration.get("mode").map(String::as_str));
        self.mode = Some(mode);
        self.origin = configuration.get("origin").and_then(|o| o.parse().ok());
        self.role = build(mode, &configuration);
        let Some(role) = &mut self.role else {
            close_self();
            return;
        };
        role.layout_mut().own_id = Some(get_plugin_ids().plugin_id);
        request_permission(&PERMISSIONS);
        subscribe(&subscriptions(mode));
    }

    fn update(&mut self, event: Event) -> bool {
        if granted_once(&event, &mut self.started) {
            self.dispatch(Ev::Granted);
            return true;
        }
        if self.mode == Some(Mode::Popup) && popup_denied(&event, self.origin) {
            return false;
        }
        match translate(&event, None).or_else(|| translate_own(&event)) {
            Some(event) => self.dispatch(event),
            None => false,
        }
    }

    fn pipe(&mut self, message: PipeMessage) -> bool {
        let event = translate_pipe_own(&message.name, message.payload.as_deref());
        event.is_some_and(|event| self.dispatch(event))
    }

    fn render(&mut self, rows: usize, cols: usize) {
        // クリックの当たり判定が描画と同じ行の並びを使えるよう、描く前に大きさを役に伝える
        self.dispatch(crate::core::Ev::Resize { rows, cols });
        if let Some(role) = &self.role {
            print!("{}", role.draw(rows, cols).join("\n"));
        }
    }
}

#[cfg(test)]
mod tests {
    use zellij_plugin_kit::core::event::SidebarCmd;

    use super::*;

    #[test]
    fn badges_and_repos_sent_through_pipes_are_read_and_a_message_without_a_body_is_ignored() {
        let badges = Badges { source: "agents".into(), tabs: BTreeMap::from([(2, "●".to_string())]), bar: "1●".into() };
        let json = serde_json::to_string(&badges).unwrap();
        assert_eq!(translate_pipe_own(badges::PIPE, Some(&json)), Some(Ev::Ext(Incoming::Badges(badges))));
        assert_eq!(translate_pipe_own(badges::PIPE, None), None, "a message without a body is ignored");
        assert_eq!(translate_pipe_own(badges::PIPE, Some("nonsense")), None);
        assert_eq!(
            translate_pipe_own(pipes::REPOS, Some(r#"{"3":"/r/a"}"#)),
            Some(Ev::Ext(Incoming::Repos(BTreeMap::from([(3, "/r/a".into())]))))
        );
        assert_eq!(translate_pipe_own("keybind", Some("collapse")), Some(Ev::Sidebar(SidebarCmd::Collapse)));
    }

    #[test]
    fn a_changed_directory_of_a_terminal_is_reported_and_other_panes_are_not() {
        let changed = Event::CwdChanged(PaneId::Terminal(4), "/w/a".into(), vec![]);
        assert_eq!(translate_own(&changed), Some(Ev::Ext(Incoming::Cwd { pane_id: 4, cwd: "/w/a".into() })));
        assert_eq!(translate_own(&Event::CwdChanged(PaneId::Plugin(4), "/w/a".into(), vec![])), None);
    }
}
