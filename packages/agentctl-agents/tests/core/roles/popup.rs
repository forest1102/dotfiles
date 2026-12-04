use crate::common::{agent, running, show};
use agentctl_agents::core::cmd::Cmd;
use agentctl_agents::core::roles::view::View;
use agentctl_agents::core::roles::Popup;
use agentctl_agents::core::{Ev, Fx};
use agentctl_types::{AgentState, Call, StatusCheck};
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_plugin_kit::core::popup::{Item, Kind, MenuSpec};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{left_click, press_keys, result_of, right_click, screen};

const FROM_PANE: u32 = 9;

fn agent_menu(view: &mut View) -> (MenuSpec, usize) {
    show(view, &[agent("main", 2, 7, AgentState::Working)]);
    let line = screen(view, 20, 32).line_of("wt/7");
    let effects = view.handle(right_click(line));
    let Some(Fx::OpenPopup { spec, line, .. }) = effects.into_iter().next() else { panic!("no popup") };
    (spec, line)
}

fn status(check: &StatusCheck) -> Ev {
    Event::CmdDone {
        cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }),
        result: Ok(serde_json::to_string(check).unwrap()),
    }
}

#[test]
fn choosing_a_plain_item_returns_it_to_the_view_and_closes_and_escape_closes_without_a_result() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec.clone(), FROM_PANE);
    let effects = press_keys(&mut popup, &[Key::Enter]);
    assert_eq!(result_of(&effects, FROM_PANE).item, "focus");
    assert_eq!(effects.last(), Some(&Fx::ClosePopup));

    assert_eq!(press_keys(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Fx::ClosePopup]);
    let mut clicked = Popup::new(spec, FROM_PANE);
    assert_eq!(result_of(&clicked.handle(left_click(2, 0)), FROM_PANE).item, "focus");
}

#[test]
fn removal_checks_the_worktree_first_and_a_dirty_unmerged_one_also_offers_force() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert_eq!(
        press_keys(&mut popup, &[Key::Down, Key::Enter]),
        [Fx::Run(Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }))]
    );
    assert!(screen(&mut popup, 20, 40).shows("checking..."));

    let effects = popup.handle(status(&StatusCheck {
        dirty: true,
        files: vec!["x.rs".into()],
        branch_merged: Some(false),
        ..StatusCheck::default()
    }));
    assert!(matches!(effects.as_slice(), [Fx::SetPopupSize { .. }]), "the menu is resized to its new choices");
    let shown = screen(&mut popup, 20, 40);
    assert!(shown.shows("dirty: 1 file(s)") && shown.shows("x.rs") && shown.shows("branch not merged"));
    assert!(shown.shows("Force remove worktree") && shown.shows("Remove worktree + delete branch"));
}

#[test]
fn a_clean_worktree_offers_no_force() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    press_keys(&mut popup, &[Key::Down, Key::Enter]);
    popup.handle(status(&StatusCheck { branch_merged: Some(true), ..StatusCheck::default() }));
    assert!(!screen(&mut popup, 20, 40).shows("Force"));
}

#[test]
fn a_failing_status_check_is_shown_and_leaves_the_menu_open() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    press_keys(&mut popup, &[Key::Down, Key::Enter]);
    assert!(popup
        .handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }), result: Err("exit 1: boom".into()) })
        .is_empty());
    assert!(screen(&mut popup, 20, 40).shows("exit 1: boom"));

    let mut unreadable = Popup::new(agent_menu(&mut running()).0, FROM_PANE);
    press_keys(&mut unreadable, &[Key::Down, Key::Enter]);
    unreadable
        .handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }), result: Ok("not json".into()) });
    assert!(screen(&mut unreadable, 20, 40).shows("status-check:"));
}

#[test]
fn removing_a_dirty_worktree_checks_then_confirms_and_runs_the_removal_once() {
    let mut view = running();
    let (menu, opened_at) = agent_menu(&mut view);
    let mut popup = Popup::new(menu, FROM_PANE);
    press_keys(&mut popup, &[Key::Down, Key::Enter]);
    popup.handle(status(&StatusCheck { dirty: true, files: vec!["x.rs".into()], branch_merged: Some(false), ..StatusCheck::default() }));

    let asked = result_of(&press_keys(&mut popup, &[Key::Down, Key::Down, Key::Down, Key::Enter]), FROM_PANE);
    assert_eq!(asked.item, "", "nothing to run until confirmed");
    let confirm = asked.next.clone().expect("a confirmation menu");
    assert_eq!(confirm.notes, ["dirty: 1 file(s)", "  x.rs", "branch not merged"]);
    assert_eq!(confirm.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Cancel", "Force remove + delete branch"]);

    let opened = view.handle(Event::MenuResult(asked));
    let [Fx::OpenPopup { spec, line, .. }] = opened.as_slice() else { panic!("{opened:?}") };
    assert_eq!(spec, &confirm);
    assert_eq!(*line, opened_at, "the confirmation opens at the same height");

    assert_eq!(press_keys(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Enter]), [Fx::ClosePopup], "Enter is Cancel");
    let confirmed = result_of(&press_keys(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Down, Key::Enter]), FROM_PANE);
    assert_eq!(
        view.handle(Event::MenuResult(confirmed)),
        [Fx::Run(Cmd::Agentctl(Call::Remove { path: "/work/proj7".into(), delete_branch: true, force: true }))]
    );
}

#[test]
fn a_query_from_a_menu_that_is_not_about_an_agent_does_nothing() {
    let spec = MenuSpec {
        target: "not an agent".into(),
        title: "Something else".into(),
        items: vec![Item::new("remove_check", "Check", Kind::Query { token: "t".into() })],
        ..MenuSpec::default()
    };
    assert!(press_keys(&mut Popup::new(spec, FROM_PANE), &[Key::Enter]).is_empty());
}

#[test]
fn events_other_than_keys_clicks_and_the_status_check_are_ignored() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert!(popup.handle(Event::Timer).is_empty() && popup.handle(Event::Granted).is_empty());
    assert!(popup.handle(right_click(2)).is_empty());
}

#[test]
fn the_answer_of_a_command_other_than_the_status_check_is_ignored_and_asks_for_no_redraw() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    press_keys(&mut popup, &[Key::Down, Key::Enter]);
    popup.take_dirty();
    assert!(popup.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Ok("[]".into()) }).is_empty());
    assert!(!popup.take_dirty(), "nothing changed");
    assert!(screen(&mut popup, 20, 40).shows("checking..."), "still waiting for the status check");
}

#[test]
fn the_popup_asks_to_be_drawn_when_it_opens_and_after_a_key_but_not_in_between() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert!(popup.take_dirty(), "the first draw");
    assert!(!popup.take_dirty(), "nothing changed since");
    press_keys(&mut popup, &[Key::Down]);
    assert!(popup.take_dirty(), "the selection moved");
}
