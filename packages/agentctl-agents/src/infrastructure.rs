use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::Path;

use agentctl_types::Split;
use zellij_plugin_kit::core::event::Event as Ev;
use zellij_plugin_kit::core::popup::popup_config;
use zellij_plugin_kit::infrastructure::host::{Pane, PluginDef};
use zellij_plugin_kit::infrastructure::{send, translate_pipe, StdoutReason};
use zellij_tile::prelude::*;

use crate::core::cmd::Cmd;
use crate::core::model::Order;
use crate::core::path::PATH_REGEX;
use crate::core::roles::{view::View, Inert, Mode, Popup};
use crate::core::{Incoming, Outgoing};

/// 並べ方の保存先。`/data` はインスタンス（プラグイン ID とクライアント）ごとに別で、アンロードで消える。
/// `/cache` はプラグインごとに 1 つで、全タブ・全セッションの view が共有し、アンロードでも消えない。
const ORDER_FILE: &str = "/cache/order";

/// `--json` の agentctl は、失敗を stdout の `{"error":{"kind","message"}}` で返す。あればそれを理由にする。
fn json_error(stdout: &[u8]) -> Option<String> {
    let value: serde_json::Value = serde_json::from_slice(stdout).ok()?;
    let error = value.get("error")?;
    let message = error.get("message")?.as_str()?;
    Some(match error.get("kind").and_then(|k| k.as_str()) {
        Some(kind) => format!("{kind}: {message}"),
        None => message.to_string(),
    })
}

fn read_order(path: &Path) -> Option<Order> {
    serde_json::from_str(&fs::read_to_string(path).ok()?).ok()
}

fn write_order(path: &Path, order: Order) -> io::Result<()> {
    fs::write(path, serde_json::to_string(&order).unwrap_or_default())
}

/// 設定の `mode` から役を作る。浮動メニューは内容と呼び出し元が要る。
pub fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane<Cmd, Incoming, Outgoing>>> {
    Some(match mode {
        Mode::View => Box::<View>::default(),
        Mode::Popup => {
            let (spec, origin) = popup_config(config)?;
            Box::new(Popup::new(spec, origin))
        }
        Mode::Inert => Box::<Inert>::default(),
    })
}

fn subscriptions(mode: Mode) -> Vec<EventType> {
    let mut events = vec![EventType::PermissionRequestResult];
    match mode {
        Mode::View => events.extend([
            EventType::TabUpdate,
            EventType::PaneUpdate,
            EventType::ModeUpdate,
            EventType::Timer,
            EventType::RunCommandResult,
            EventType::HighlightClicked,
            EventType::SessionUpdate,
            EventType::Key,
            EventType::Mouse,
        ]),
        Mode::Popup => events.extend([EventType::RunCommandResult, EventType::Key, EventType::Mouse]),
        Mode::Inert => {}
    }
    events
}

fn translate_own(event: &Event) -> Option<Ev<Cmd, Incoming>> {
    match event {
        Event::SessionUpdate(sessions, _) => sessions
            .iter()
            .find(|session| session.is_current_session)
            .map(|session| Ev::Ext(Incoming::Attached { clients: session.connected_clients })),
        Event::HighlightClicked { pattern, matched_string, context, .. } if pattern == PATH_REGEX => Some(Ev::Ext(Incoming::Highlight {
            matched: matched_string.clone(),
            cwd: context.get("cwd").map_or_else(|| ".".into(), Into::into),
        })),
        _ => None,
    }
}

/// キーバインドの `MessagePlugin`。kit の翻訳より先に、agents だけの pipe を見る。
pub const NEW_PANE_PIPE: &str = "new_pane";

fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<Ev<Cmd, Incoming>> {
    match (name, payload) {
        (NEW_PANE_PIPE, Some("right")) => Some(Ev::Ext(Incoming::NewPane(Split::Right))),
        (NEW_PANE_PIPE, Some("down")) => Some(Ev::Ext(Incoming::NewPane(Split::Down))),
        (NEW_PANE_PIPE, _) => None,
        (name, payload) => translate_pipe(name, payload),
    }
}

/// kit が実行しない、このプラグインの効果を実行する。答えがあれば、役に渡すイベントで返す。
fn run(out: Outgoing) -> Option<crate::core::Ev> {
    match out {
        Outgoing::LoadOrder => Some(Ev::Ext(Incoming::Order(read_order(Path::new(ORDER_FILE))))),
        // 保存できなくても、並べ方はこのタブでは変わっている。理由はログに残す
        Outgoing::SaveOrder(order) => {
            if let Err(error) = write_order(Path::new(ORDER_FILE), order) {
                eprintln!("agentctl-agents: cannot save the order: {error}");
            }
            None
        }
        Outgoing::QueryCwd { pane_id } => Some(Ev::Ext(Incoming::Cwd { pane_id, cwd: get_pane_cwd(PaneId::Terminal(pane_id)).ok() })),
        Outgoing::SetHighlights { pane_id, cwd } => {
            set_pane_regex_highlights(
                PaneId::Terminal(pane_id),
                vec![RegexHighlight {
                    pattern: PATH_REGEX.to_string(),
                    style: HighlightStyle::Emphasis2,
                    layer: HighlightLayer::Hint,
                    context: BTreeMap::from([("cwd".to_string(), cwd.display().to_string())]),
                    on_hover: false,
                    bold: false,
                    italic: false,
                    underline: true,
                    tooltip_text: Some("agentctl open".to_string()),
                }],
            );
            None
        }
        Outgoing::Push { to, name, json } => {
            to.into_iter().for_each(|id| send(id, name, Some(json.clone())));
            None
        }
    }
}

/// agentctl-agents のホストでの違い。ホストそのものは kit の `Host<Agents>`。
pub struct Agents;

impl PluginDef for Agents {
    type Cmd = Cmd;
    type In = Incoming;
    type Out = Outgoing;
    type Mode = Mode;

    const JSON_ERROR: Option<StdoutReason> = Some(json_error);

    fn mode(value: Option<&str>) -> Mode {
        Mode::from_config(value)
    }

    fn build(mode: Mode, config: &BTreeMap<String, String>) -> Option<Box<dyn Pane<Cmd, Incoming, Outgoing>>> {
        build(mode, config)
    }

    fn subscriptions(mode: Mode) -> Vec<EventType> {
        subscriptions(mode)
    }

    fn is_popup(mode: Mode) -> bool {
        mode == Mode::Popup
    }

    /// 知らない `mode` は、権限も求めず、何も購読しない
    fn inert(mode: Mode) -> bool {
        mode == Mode::Inert
    }

    fn translate_own(event: &Event) -> Option<crate::core::Ev> {
        translate_own(event)
    }

    fn translate_pipe_own(name: &str, payload: Option<&str>) -> Option<crate::core::Ev> {
        translate_pipe_own(name, payload)
    }

    fn run(out: Outgoing) -> Option<crate::core::Ev> {
        run(out)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::*;

    #[test]
    fn the_view_listens_to_the_panes_the_popup_to_its_keys_and_an_unknown_mode_only_to_the_permission() {
        assert_eq!(
            subscriptions(Mode::View),
            [
                EventType::PermissionRequestResult,
                EventType::TabUpdate,
                EventType::PaneUpdate,
                EventType::ModeUpdate,
                EventType::Timer,
                EventType::RunCommandResult,
                EventType::HighlightClicked,
                EventType::SessionUpdate,
                EventType::Key,
                EventType::Mouse,
            ]
        );
        // 浮動メニューは、worktree を消す前の status-check の答えを受ける
        assert_eq!(
            subscriptions(Mode::Popup),
            [EventType::PermissionRequestResult, EventType::RunCommandResult, EventType::Key, EventType::Mouse]
        );
        assert_eq!(subscriptions(Mode::Inert), [EventType::PermissionRequestResult]);
    }

    #[test]
    fn only_an_unknown_mode_skips_the_permission_and_only_the_popup_closes_when_it_is_denied() {
        assert_eq!([Mode::View, Mode::Popup, Mode::Inert].map(Agents::inert), [false, false, true]);
        assert_eq!([Mode::View, Mode::Popup, Mode::Inert].map(Agents::is_popup), [false, true, false]);
        assert_eq!(Agents::mode(Some("nonsense")), Mode::Inert);
        assert!(Agents::on_load(Mode::View).is_empty(), "nothing is handed over before the permission");
        let read = Agents::JSON_ERROR.expect("a failed agentctl explains itself on stdout");
        assert_eq!(read(br#"{"error":{"kind":"refused","message":"m"}}"#).as_deref(), Some("refused: m"));
    }

    #[test]
    fn a_json_error_on_stdout_is_the_reason() {
        let json = br#"{"error":{"kind":"refused","message":"branch exists","files":["a"]}}"#;
        assert_eq!(json_error(json).as_deref(), Some("refused: branch exists"));
        assert_eq!(json_error(br#"{"error":{"message":"m"}}"#).as_deref(), Some("m"));
        assert_eq!(json_error(br#"{"ok":true}"#), None);
        assert_eq!(json_error(b"not json"), None);
    }

    #[test]
    fn a_saved_order_is_read_back_and_a_missing_or_broken_file_reads_as_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("order");
        assert_eq!(read_order(&file), None);
        for order in [Order::Priority, Order::Grouped] {
            write_order(&file, order).unwrap();
            assert_eq!(read_order(&file), Some(order));
        }
        fs::write(&file, "nonsense").unwrap();
        assert_eq!(read_order(&file), None);
        assert!(write_order(&dir.path().join("no/such/dir"), Order::Grouped).is_err(), "a failed save is reported to the caller");
    }

    #[test]
    fn the_new_pane_keybind_is_read_before_the_shared_ones_and_only_with_a_direction() {
        assert_eq!(translate_pipe_own(NEW_PANE_PIPE, Some("right")), Some(Ev::Ext(Incoming::NewPane(Split::Right))));
        assert_eq!(translate_pipe_own(NEW_PANE_PIPE, Some("down")), Some(Ev::Ext(Incoming::NewPane(Split::Down))));
        for payload in [None, Some(""), Some("left"), Some("Right")] {
            assert_eq!(translate_pipe_own(NEW_PANE_PIPE, payload), None, "{payload:?}");
        }
        // 共有のものは、これまでどおり kit が読む
        assert_eq!(translate_pipe_own("keybind", Some("new_worktree")), translate_pipe("keybind", Some("new_worktree")));
        assert!(translate_pipe_own("keybind", Some("new_worktree")).is_some());
    }

    #[test]
    fn a_clicked_path_and_the_session_audience_are_read_from_zellij_events() {
        let click = Event::HighlightClicked {
            pattern: PATH_REGEX.to_string(),
            matched_string: "src/a.rs:3".into(),
            context: BTreeMap::from([("cwd".to_string(), "/w".to_string())]),
            pane_id: PaneId::Terminal(7),
        };
        assert_eq!(translate_own(&click), Some(Ev::Ext(Incoming::Highlight { matched: "src/a.rs:3".into(), cwd: "/w".into() })));
        let other = Event::HighlightClicked {
            pattern: "other".into(),
            matched_string: "x".into(),
            context: BTreeMap::new(),
            pane_id: PaneId::Terminal(7),
        };
        assert_eq!(translate_own(&other), None, "a highlight of someone else is not ours");

        let session = |current, clients| SessionInfo { is_current_session: current, connected_clients: clients, ..SessionInfo::default() };
        let update = Event::SessionUpdate(vec![session(false, 5), session(true, 0)], vec![]);
        assert_eq!(translate_own(&update), Some(Ev::Ext(Incoming::Attached { clients: 0 })), "only the current session counts");
    }
}
