pub mod host;

use std::collections::BTreeMap;
use std::time::{SystemTime, UNIX_EPOCH};

use serde::de::DeserializeOwned;
use zellij_tile::prelude::*;

use crate::core::event::{self as ev, pipes, Binding, Command, Keymap, SidebarCmd};
use crate::core::layout::{PaneRef, TabRef};
use crate::core::popup::MenuResult;

pub fn unix_now_ms() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

fn action_name(action: &actions::Action) -> String {
    let debug = format!("{action:?}");
    let name: String = debug.chars().take_while(|c| c.is_alphanumeric()).collect();
    if name != "SwitchToMode" {
        return name;
    }
    let target = debug[name.len()..].rsplit(|c: char| !c.is_alphanumeric()).find(|p| !p.is_empty()).unwrap_or("");
    format!("SwitchToMode:{target}")
}

fn key_label(key: &KeyWithModifier) -> String {
    let has = |m: KeyModifier| key.key_modifiers.contains(&m);
    let base = match key.bare_key {
        BareKey::Char(c) if has(KeyModifier::Shift) && c.is_ascii_lowercase() => c.to_ascii_uppercase().to_string(),
        BareKey::Char(c) => c.to_string(),
        BareKey::Esc => "Esc".to_string(),
        BareKey::Enter => "Enter".to_string(),
        BareKey::Tab => "Tab".to_string(),
        other => other.to_string(),
    };
    format!("{}{}{base}", if has(KeyModifier::Ctrl) { "ctrl+" } else { "" }, if has(KeyModifier::Alt) { "alt+" } else { "" })
}

fn keymap(info: &ModeInfo) -> Keymap {
    let bindings = info
        .keybinds
        .iter()
        .find(|(mode, _)| *mode == info.mode)
        .map(|(_, binds)| {
            binds.iter().map(|(key, acts)| Binding { key: key_label(key), actions: acts.iter().map(action_name).collect() }).collect()
        })
        .unwrap_or_default();
    Keymap { mode: format!("{:?}", info.mode), bindings }
}

fn convert_key(key: &KeyWithModifier) -> Option<ev::Key> {
    if key.bare_key == BareKey::Char('c') && key.key_modifiers == [KeyModifier::Ctrl].into() {
        return Some(ev::Key::CtrlC);
    }
    // Shift だけは許可する（`N` は Char('N') か Shift+n のどちらでも届き得る）
    if !key.key_modifiers.iter().all(|m| matches!(m, KeyModifier::Shift)) {
        return None;
    }
    let shift = !key.key_modifiers.is_empty();
    Some(match key.bare_key {
        BareKey::Down => ev::Key::Down,
        BareKey::Up => ev::Key::Up,
        BareKey::Enter => ev::Key::Enter,
        BareKey::Esc => ev::Key::Esc,
        BareKey::Backspace => ev::Key::Backspace,
        BareKey::Char(c) if shift && c.is_ascii_lowercase() => ev::Key::Char(c.to_ascii_uppercase()),
        BareKey::Char(c) => ev::Key::Char(c),
        _ => return None,
    })
}

/// 失敗の理由。`stdout_reason` が stdout から理由を取り出せればそれを使い、なければ stderr の最初の行にする。
fn failure(code: Option<i32>, stdout: &[u8], stderr: &[u8], stdout_reason: Option<StdoutReason>) -> String {
    if let Some(reason) = stdout_reason.and_then(|read| read(stdout)) {
        return reason;
    }
    let first = String::from_utf8_lossy(stderr).lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string();
    let code = code.map_or("signal".to_string(), |c| c.to_string());
    if first.is_empty() {
        format!("failed (exit {code})")
    } else {
        format!("exit {code}: {first}")
    }
}

pub type StdoutReason = fn(&[u8]) -> Option<String>;

pub fn translate<C: DeserializeOwned, I>(event: &Event, stdout_reason: Option<StdoutReason>) -> Option<ev::Event<C, I>> {
    Some(match event {
        Event::Timer(_) => ev::Event::Timer,
        Event::TabUpdate(tabs) => ev::Event::Tabs(
            tabs.iter().map(|t| TabRef { position: t.position, tab_id: t.tab_id as u64, name: t.name.clone(), active: t.active }).collect(),
        ),
        Event::PaneUpdate(manifest) => ev::Event::Panes(
            manifest
                .panes
                .iter()
                .map(|(position, panes)| {
                    let panes = panes
                        .iter()
                        .map(|p| PaneRef {
                            id: p.id,
                            is_plugin: p.is_plugin,
                            is_focused: p.is_focused,
                            is_suppressed: p.is_suppressed,
                            is_floating: p.is_floating,
                            x: p.pane_x,
                            y: p.pane_y,
                            plugin_url: p.plugin_url.clone(),
                        })
                        .collect();
                    (*position, panes)
                })
                .collect(),
        ),
        Event::ModeUpdate(info) => ev::Event::Mode { session: info.session_name.clone(), keymap: keymap(info) },
        Event::RunCommandResult(code, stdout, stderr, context) => {
            let cmd = serde_json::from_str(context.get(CONTEXT_KEY)?).ok()?;
            let result = if *code == Some(0) {
                Ok(String::from_utf8_lossy(stdout).into_owned())
            } else {
                Err(failure(*code, stdout, stderr, stdout_reason))
            };
            ev::Event::CmdDone { cmd, result }
        }
        Event::Key(key) => ev::Event::Key(convert_key(key)?),
        Event::Mouse(mouse) => ev::Event::Mouse(match mouse {
            Mouse::LeftClick(line, col) if *line >= 0 => ev::Mouse::LeftClick { line: *line as usize, col: *col, at_ms: unix_now_ms() },
            Mouse::RightClick(line, _) if *line >= 0 => ev::Mouse::RightClick { line: *line as usize },
            Mouse::Hover(line, _) if *line >= 0 => ev::Mouse::Hover { line: *line as usize },
            Mouse::ScrollUp(_) => ev::Mouse::ScrollUp,
            Mouse::ScrollDown(_) => ev::Mouse::ScrollDown,
            _ => return None,
        }),
        _ => return None,
    })
}

pub fn translate_pipe<C, I>(name: &str, payload: Option<&str>) -> Option<ev::Event<C, I>> {
    match name {
        // 失敗の知らせは payload を持たない
        pipes::MENU_FAILED => Some(ev::Event::MenuFailed),
        pipes::KEYBIND => match payload? {
            "collapse" => Some(ev::Event::Sidebar(SidebarCmd::Collapse)),
            "focus" => Some(ev::Event::Sidebar(SidebarCmd::Focus)),
            "new_worktree" => Some(ev::Event::Sidebar(SidebarCmd::NewWorktree)),
            "open_worktree" => Some(ev::Event::Sidebar(SidebarCmd::OpenWorktree)),
            _ => None,
        },
        pipes::MENU_RESULT => serde_json::from_str::<MenuResult>(payload?).ok().map(ev::Event::MenuResult),
        _ => None,
    }
}

const CONTEXT_KEY: &str = "cmd";

/// zellij-tile への 1 回の呼び出し。効果からの対応づけ（`plan`）を、Zellij なしで確かめられるようにするため、呼び出しそのものとは分けている。
#[derive(Debug, Clone, PartialEq)]
pub enum Call {
    RunCommand { argv: Vec<String>, context: BTreeMap<String, String> },
    SetTimeout(f64),
    SwitchTab(u32),
    FocusTerminalPane(u32),
    RenameTab { tab_id: u64, name: String },
    CloseTab(u64),
    NewTab { cwd: Option<String> },
    SetSelectable(bool),
    SetCollapsed(bool),
    FocusSelf,
    OpenPopup { url: String, config: BTreeMap<String, String>, line: usize, column: usize, width: usize, height: usize },
    Pipe { destination: u32, name: String, payload: Option<String> },
    CloseSelf,
}

pub fn plan<C: Command, O>(effect: ev::Effect<C, O>) -> Result<Call, O> {
    use ev::Effect as E;
    Ok(match effect {
        E::Run(cmd) => Call::RunCommand {
            argv: cmd.argv(),
            context: BTreeMap::from([(CONTEXT_KEY.to_string(), serde_json::to_string(&cmd).unwrap_or_default())]),
        },
        E::SetTimeout(secs) => Call::SetTimeout(secs),
        E::FocusTab { position } => Call::SwitchTab(position as u32 + 1),
        E::FocusPane { pane_id } => Call::FocusTerminalPane(pane_id),
        E::RenameTab { tab_id, name } => Call::RenameTab { tab_id, name },
        E::CloseTab { tab_id } => Call::CloseTab(tab_id),
        E::NewTab { cwd } => Call::NewTab { cwd: cwd.map(|c| c.display().to_string()) },
        E::SetSelectable(selectable) => Call::SetSelectable(selectable),
        E::SetCollapsed(collapsed) => Call::SetCollapsed(collapsed),
        E::FocusSelf => Call::FocusSelf,
        E::OpenPopup { spec, origin, url, line, column, width, height } => {
            let config = BTreeMap::from([
                ("mode".to_string(), "popup".to_string()),
                ("menu".to_string(), serde_json::to_string(&spec).unwrap_or_default()),
                ("origin".to_string(), origin.to_string()),
            ]);
            Call::OpenPopup { url, config, line, column, width, height }
        }
        E::MenuResult { origin, result } => {
            Call::Pipe { destination: origin, name: pipes::MENU_RESULT.into(), payload: serde_json::to_string(&result).ok() }
        }
        E::MenuFailed { origin } => Call::Pipe { destination: origin, name: pipes::MENU_FAILED.into(), payload: None },
        E::ClosePopup => Call::CloseSelf,
        E::Ext(out) => return Err(out),
    })
}

pub fn execute(call: Call) {
    match call {
        Call::RunCommand { argv, context } => {
            let argv: Vec<&str> = argv.iter().map(String::as_str).collect();
            run_command(&argv, context);
        }
        Call::SetTimeout(secs) => set_timeout(secs),
        Call::SwitchTab(index) => switch_tab_to(index),
        Call::FocusTerminalPane(pane_id) => focus_terminal_pane(pane_id, false, false),
        Call::RenameTab { tab_id, name } => rename_tab_with_id(tab_id, name),
        Call::CloseTab(tab_id) => close_tab_with_id(tab_id),
        Call::NewTab { cwd } => {
            new_tab(None::<String>, cwd);
        }
        Call::SetSelectable(selectable) => set_selectable(selectable),
        Call::SetCollapsed(collapsed) => set_self_collapsed(collapsed),
        Call::FocusSelf => focus_plugin_pane(get_plugin_ids().plugin_id, false, false),
        Call::OpenPopup { url, config, line, column, width, height } => {
            let options = PopupOptions::default().focused(true).outside_click(OutsideClick::Close);
            open_plugin_popup_with_options(url, config, line, column, width, height, options);
        }
        Call::Pipe { destination, name, payload } => send(destination, &name, payload),
        Call::CloseSelf => close_self(),
    }
}

pub fn send(destination: u32, name: &str, payload: Option<String>) {
    pipe_message_to_plugin(MessageToPlugin {
        destination_plugin_id: Some(destination),
        message_name: name.to_string(),
        message_payload: payload,
        ..Default::default()
    });
}

pub fn apply<C: Command, O>(effect: ev::Effect<C, O>) -> Option<O> {
    match plan(effect) {
        Ok(call) => {
            execute(call);
            None
        }
        Err(out) => Some(out),
    }
}

pub fn granted_once(event: &Event, started: &mut bool) -> bool {
    matches!(event, Event::PermissionRequestResult(PermissionStatus::Granted)) && !std::mem::replace(started, true)
}

pub fn popup_denied(event: &Event, origin: Option<u32>) -> bool {
    if !matches!(event, Event::PermissionRequestResult(PermissionStatus::Denied)) {
        return false;
    }
    if let Some(origin) = origin {
        send(origin, pipes::MENU_FAILED, None);
    }
    close_self();
    true
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use serde::{Deserialize, Serialize};

    use super::*;
    use crate::core::popup::{popup_config, Item, Kind, MenuSpec};

    #[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
    enum Cmd {
        Echo { word: String },
    }

    impl Command for Cmd {
        fn argv(&self) -> Vec<String> {
            let Cmd::Echo { word } = self;
            vec!["echo".into(), word.clone()]
        }
    }

    type Fx = ev::Effect<Cmd, &'static str>;
    type Ev = ev::Event<Cmd, ()>;

    fn menu() -> MenuSpec {
        MenuSpec { target: "row".into(), title: "T".into(), notes: vec![], items: vec![Item::new("go", "Go", Kind::Run)], dialog: false }
    }

    #[test]
    fn a_command_that_runs_comes_back_as_the_same_command_when_zellij_reports_its_result() {
        let cmd = Cmd::Echo { word: "日本語 \"quoted\"".into() };
        let Ok(Call::RunCommand { argv, context }) = plan::<Cmd, ()>(ev::Effect::Run(cmd.clone())) else { panic!("a command is run") };
        assert_eq!(argv, ["echo", "日本語 \"quoted\""]);

        let done = |code, stdout: &[u8]| {
            translate::<Cmd, ()>(&Event::RunCommandResult(code, stdout.to_vec(), b"boom\n".to_vec(), context.clone()), None)
        };
        assert_eq!(done(Some(0), b"out"), Some(ev::Event::CmdDone { cmd: cmd.clone(), result: Ok("out".into()) }));
        assert_eq!(done(Some(3), b""), Some(ev::Event::CmdDone { cmd, result: Err("exit 3: boom".into()) }));
        let foreign = Event::RunCommandResult(Some(0), vec![], vec![], BTreeMap::new());
        assert_eq!(translate::<Cmd, ()>(&foreign, None), None, "a result of a command we did not start is not ours");
    }

    #[test]
    fn a_popup_opens_with_a_config_the_popup_reads_back_and_its_answer_comes_back_through_the_pipe() {
        let open = ev::Effect::<Cmd, ()>::OpenPopup {
            spec: menu(),
            origin: 9,
            url: "file:/p.wasm".into(),
            line: 3,
            column: 40,
            width: 32,
            height: 5,
        };
        let Ok(Call::OpenPopup { url, config, line, column, width, height }) = plan(open) else { panic!("a popup is opened") };
        assert_eq!((url.as_str(), line, column, width, height), ("file:/p.wasm", 3, 40, 32, 5));
        assert_eq!(popup_config(&config), Some((menu(), 9)), "the popup reads back what was sent");

        let result = MenuResult { target: "row".into(), item: "go".into(), text: Some("x".into()), next: None };
        let Ok(Call::Pipe { destination, name, payload }) = plan::<Cmd, ()>(ev::Effect::MenuResult { origin: 9, result: result.clone() })
        else {
            panic!("the answer is piped")
        };
        assert_eq!(destination, 9);
        assert_eq!(translate_pipe::<Cmd, ()>(&name, payload.as_deref()), Some(ev::Event::MenuResult(result)));

        let Ok(Call::Pipe { name, payload, .. }) = plan::<Cmd, ()>(ev::Effect::MenuFailed { origin: 9 }) else {
            panic!("the failure is piped")
        };
        assert_eq!(translate_pipe::<Cmd, ()>(&name, payload.as_deref()), Some(ev::Event::MenuFailed));
    }

    #[test]
    fn a_message_plugin_keybind_and_a_mode_switch_get_the_names_the_hints_look_for() {
        let message = actions::Action::KeybindPipe {
            name: Some("keybind".into()),
            payload: Some("new_worktree".into()),
            args: None,
            plugin: Some("file:/x.wasm".into()),
            plugin_id: None,
            configuration: None,
            launch_new: false,
            skip_cache: false,
            floating: None,
            in_place: None,
            cwd: None,
            pane_title: None,
        };
        assert_eq!(action_name(&message), crate::core::event::MESSAGE_PLUGIN_ACTION);
        assert_eq!(action_name(&actions::Action::SwitchToMode { input_mode: InputMode::Tmux }), "SwitchToMode:Tmux");
        assert_eq!(action_name(&actions::Action::NewTab {
            tiled_layout: None,
            floating_layouts: vec![],
            swap_tiled_layouts: None,
            swap_floating_layouts: None,
            tab_name: None,
            should_change_focus_to_new_tab: true,
            cwd: None,
            initial_panes: None,
            first_pane_unblock_condition: None,
        }), "NewTab");
    }

    #[test]
    fn each_keybind_payload_is_one_sidebar_command_and_an_unknown_one_is_nothing() {
        let keybind = |payload: &str| translate_pipe::<Cmd, ()>(pipes::KEYBIND, Some(payload));
        for (payload, cmd) in [
            ("collapse", SidebarCmd::Collapse),
            ("focus", SidebarCmd::Focus),
            ("new_worktree", SidebarCmd::NewWorktree),
            ("open_worktree", SidebarCmd::OpenWorktree),
        ] {
            assert_eq!(keybind(payload), Some(ev::Event::Sidebar(cmd)), "{payload}");
        }
        // `new_group`（セッションを作る）はもうない
        for unknown in ["nope", "new_group"] {
            assert_eq!(keybind(unknown), None, "{unknown}");
        }
    }

    #[test]
    fn focusing_a_tab_by_position_asks_zellij_for_the_one_based_number_and_plugin_effects_are_left_alone() {
        assert_eq!(plan::<Cmd, ()>(ev::Effect::FocusTab { position: 0 }), Ok(Call::SwitchTab(1)));
        assert_eq!(plan::<Cmd, ()>(ev::Effect::FocusTab { position: 4 }), Ok(Call::SwitchTab(5)));
        assert_eq!(plan::<Cmd, ()>(ev::Effect::FocusPane { pane_id: 7 }), Ok(Call::FocusTerminalPane(7)));
        assert_eq!(plan::<Cmd, &str>(ev::Effect::NewTab { cwd: Some("/w".into()) }), Ok(Call::NewTab { cwd: Some("/w".into()) }));
        let own: Fx = ev::Effect::Ext("own");
        assert_eq!(plan(own), Err("own"));
    }

    #[test]
    fn tabs_and_panes_are_read_with_the_fields_the_roles_use() {
        let tab = TabInfo { position: 2, tab_id: 7, name: "dev".into(), active: true, ..TabInfo::default() };
        assert_eq!(
            translate::<Cmd, ()>(&Event::TabUpdate(vec![tab]), None),
            Some(Ev::Tabs(vec![TabRef { position: 2, tab_id: 7, name: "dev".into(), active: true }]))
        );
        let pane = PaneInfo {
            id: 4,
            is_plugin: true,
            is_focused: true,
            pane_x: 3,
            pane_y: 1,
            plugin_url: Some("file:/x.wasm".into()),
            ..PaneInfo::default()
        };
        let manifest = PaneManifest { panes: HashMap::from([(1, vec![pane])]) };
        let Some(ev::Event::Panes(panes)) = translate::<Cmd, ()>(&Event::PaneUpdate(manifest), None) else { panic!("panes") };
        let read = &panes[&1][0];
        assert_eq!((read.id, read.is_plugin, read.is_focused, read.x, read.y), (4, true, true, 3, 1));
        assert_eq!(read.plugin_url.as_deref(), Some("file:/x.wasm"));
    }

    #[test]
    fn keys_with_only_shift_are_read_and_with_other_modifiers_are_ignored() {
        let key = |bare, mods: &[KeyModifier]| {
            translate::<Cmd, ()>(&Event::Key(KeyWithModifier { bare_key: bare, key_modifiers: mods.iter().copied().collect() }), None)
        };
        assert_eq!(key(BareKey::Char('j'), &[]), Some(Ev::Key(ev::Key::Char('j'))));
        assert_eq!(key(BareKey::Char('n'), &[KeyModifier::Shift]), Some(Ev::Key(ev::Key::Char('N'))), "Shift+n and N are the same key");
        assert_eq!(key(BareKey::Enter, &[]), Some(Ev::Key(ev::Key::Enter)));
        assert_eq!(key(BareKey::Char('c'), &[KeyModifier::Ctrl]), Some(Ev::Key(ev::Key::CtrlC)), "Ctrl+C clears the input");
        assert_eq!(key(BareKey::Char('j'), &[KeyModifier::Ctrl]), None);
        assert_eq!(key(BareKey::Char('c'), &[KeyModifier::Ctrl, KeyModifier::Alt]), None);
        assert_eq!(key(BareKey::F(1), &[]), None);
    }

    #[test]
    fn mouse_clicks_above_the_pane_and_events_we_do_not_use_are_ignored() {
        assert_eq!(translate::<Cmd, ()>(&Event::Mouse(Mouse::LeftClick(-1, 0)), None), None);
        assert_eq!(translate::<Cmd, ()>(&Event::Mouse(Mouse::RightClick(2, 5)), None), Some(Ev::Mouse(ev::Mouse::RightClick { line: 2 })));
        // スクロールの知らせには位置がないので、ポインタの行は Hover から知る
        assert_eq!(translate::<Cmd, ()>(&Event::Mouse(Mouse::Hover(1, 1)), None), Some(Ev::Mouse(ev::Mouse::Hover { line: 1 })));
        assert_eq!(translate::<Cmd, ()>(&Event::Mouse(Mouse::Hover(-1, 1)), None), None);
        assert_eq!(translate::<Cmd, ()>(&Event::Mouse(Mouse::Hold(1, 1)), None), None);
        assert_eq!(translate::<Cmd, ()>(&Event::Visible(true), None), None);
    }

    #[test]
    fn a_failure_is_explained_by_stdout_when_asked_and_otherwise_by_stderr() {
        let from_stdout: Option<StdoutReason> = Some(|stdout| String::from_utf8(stdout.to_vec()).ok().filter(|s| !s.is_empty()));
        assert_eq!(failure(Some(1), b"reason", b"ignored", from_stdout), "reason");
        assert_eq!(failure(Some(1), b"", b"\n  boom \nmore", from_stdout), "exit 1: boom");
        assert_eq!(failure(Some(1), b"reason", b"boom", None), "exit 1: boom");
        assert_eq!(failure(None, b"", b"", None), "failed (exit signal)");
        assert_eq!(failure(Some(2), b"", b"", None), "failed (exit 2)");
    }
}
