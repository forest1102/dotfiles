use crate::common::{agent, running, show};
use agentctl_agents::core::cmd::Cmd;
use agentctl_agents::core::keys::MenuTarget;
use agentctl_agents::core::roles::popup::Popup;
use agentctl_agents::core::roles::view::View;
use agentctl_agents::core::{Ev, Fx};
use agentctl_types::{AgentState, Call, StatusCheck};
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_plugin_kit::core::popup::{Item, Kind, MenuResult, MenuSpec};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{left_click, right_click, screen};

const FROM_PANE: u32 = 9;

fn agent_menu(view: &mut View) -> (MenuSpec, usize) {
    show(view, &[agent("main", 2, 7, AgentState::Working)]);
    let line = screen(view, 20, 32).line_of("wt/7");
    let effects = view.handle(right_click(line));
    let Some(Fx::OpenPopup { spec, line, .. }) = effects.into_iter().next() else { panic!("no popup") };
    (spec, line)
}

fn press(popup: &mut Popup, keys: &[Key]) -> Vec<Fx> {
    keys.iter().flat_map(|key| popup.handle(Event::Key(*key))).collect()
}

fn status(check: &StatusCheck) -> Ev {
    Event::CmdDone {
        cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }),
        result: Ok(serde_json::to_string(check).unwrap()),
    }
}

fn result_of(effects: &[Fx]) -> MenuResult {
    effects
        .iter()
        .find_map(|effect| match effect {
            Fx::MenuResult { origin, result } => {
                assert_eq!(*origin, FROM_PANE, "the result goes back to the pane that opened the menu");
                Some(result.clone())
            }
            _ => None,
        })
        .expect("a menu result")
}

#[test]
fn choosing_a_plain_item_returns_it_to_the_view_and_closes_and_escape_closes_without_a_result() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec.clone(), FROM_PANE);
    let effects = press(&mut popup, &[Key::Enter]);
    assert_eq!(result_of(&effects).item, "focus");
    assert_eq!(effects.last(), Some(&Fx::ClosePopup));

    assert_eq!(press(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Fx::ClosePopup]);
    let mut clicked = Popup::new(spec, FROM_PANE);
    assert_eq!(result_of(&clicked.handle(left_click(2, 0))).item, "focus");
}

#[test]
fn removal_checks_the_worktree_first_and_a_dirty_unmerged_one_also_offers_force() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert_eq!(press(&mut popup, &[Key::Down, Key::Enter]), [Fx::Run(Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }))]);
    assert!(screen(&mut popup, 20, 40).shows("checking..."));

    let effects = popup.handle(status(&StatusCheck { dirty: true, files: vec!["x.rs".into()], branch_merged: Some(false) }));
    assert!(matches!(effects.as_slice(), [Fx::SetPopupSize { .. }]), "the menu is resized to its new choices");
    let shown = screen(&mut popup, 20, 40);
    assert!(shown.shows("dirty: 1 file(s)") && shown.shows("x.rs") && shown.shows("branch not merged"));
    assert!(shown.shows("Force remove worktree") && shown.shows("Remove worktree + delete branch"));
}

#[test]
fn a_clean_worktree_offers_no_force() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    press(&mut popup, &[Key::Down, Key::Enter]);
    popup.handle(status(&StatusCheck { branch_merged: Some(true), ..StatusCheck::default() }));
    assert!(!screen(&mut popup, 20, 40).shows("Force"));
}

#[test]
fn a_failing_status_check_is_shown_and_leaves_the_menu_open() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    press(&mut popup, &[Key::Down, Key::Enter]);
    assert!(popup
        .handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }), result: Err("exit 1: boom".into()) })
        .is_empty());
    assert!(screen(&mut popup, 20, 40).shows("exit 1: boom"));

    let mut unreadable = Popup::new(agent_menu(&mut running()).0, FROM_PANE);
    press(&mut unreadable, &[Key::Down, Key::Enter]);
    unreadable
        .handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { path: "/work/proj7".into() }), result: Ok("not json".into()) });
    assert!(screen(&mut unreadable, 20, 40).shows("status-check:"));
}

#[test]
fn removing_a_dirty_worktree_checks_then_confirms_and_runs_the_removal_once() {
    let mut view = running();
    let (menu, opened_at) = agent_menu(&mut view);
    let mut popup = Popup::new(menu, FROM_PANE);
    press(&mut popup, &[Key::Down, Key::Enter]);
    popup.handle(status(&StatusCheck { dirty: true, files: vec!["x.rs".into()], branch_merged: Some(false) }));

    let asked = result_of(&press(&mut popup, &[Key::Down, Key::Down, Key::Down, Key::Enter]));
    assert_eq!(asked.item, "", "nothing to run until confirmed");
    let confirm = asked.next.clone().expect("a confirmation menu");
    assert_eq!(confirm.notes, ["dirty: 1 file(s)", "  x.rs", "branch not merged"]);
    assert_eq!(confirm.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Cancel", "Force remove + delete branch"]);

    let opened = view.handle(Event::MenuResult(asked));
    let [Fx::OpenPopup { spec, line, .. }] = opened.as_slice() else { panic!("{opened:?}") };
    assert_eq!(spec, &confirm);
    assert_eq!(*line, opened_at, "the confirmation opens at the same height");

    assert_eq!(press(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Enter]), [Fx::ClosePopup], "Enter is Cancel");
    let confirmed = result_of(&press(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Down, Key::Enter]));
    assert_eq!(
        view.handle(Event::MenuResult(confirmed)),
        [Fx::Run(Cmd::Agentctl(Call::Remove { path: "/work/proj7".into(), delete_branch: true, force: true }))]
    );
}

#[test]
fn a_query_from_a_menu_that_is_not_about_an_agent_does_nothing() {
    let spec = MenuSpec {
        target: serde_json::to_string(&MenuTarget::NewWorktree("/w".into())).unwrap(),
        title: "New worktree".into(),
        items: vec![Item::new("remove_check", "Check", Kind::Query { token: "t".into() })],
        ..MenuSpec::default()
    };
    assert!(press(&mut Popup::new(spec, FROM_PANE), &[Key::Enter]).is_empty());
}

#[test]
fn events_other_than_keys_clicks_and_the_status_check_are_ignored() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert!(popup.handle(Event::Timer).is_empty() && popup.handle(Event::Granted).is_empty());
    assert!(popup.handle(right_click(2)).is_empty());
}

#[test]
fn the_popup_asks_to_be_drawn_when_it_opens_and_after_a_key_but_not_in_between() {
    let (spec, _) = agent_menu(&mut running());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert!(popup.take_dirty(), "the first draw");
    assert!(!popup.take_dirty(), "nothing changed since");
    press(&mut popup, &[Key::Down]);
    assert!(popup.take_dirty(), "the selection moved");
}
