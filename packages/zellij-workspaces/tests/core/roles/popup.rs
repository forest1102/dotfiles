use crate::common::{agent, arrange, session_update, sessions, show, sidebar, URL};
use zellij_workspaces::core::agents::AgentState;
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_plugin_kit::core::popup::MenuSpec;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{choose, press_keys, result_of, right_click, screen};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::Popup;
use zellij_workspaces::core::Fx;

const FROM_PANE: u32 = 9;

fn tab_menu(view: &mut View) -> (zellij_plugin_kit::core::popup::MenuSpec, usize) {
    let line = screen(view, 20, 32).line_of("t3");
    let effects = view.handle(right_click(line));
    let Some(Fx::OpenPopup { spec, line, url, .. }) = effects.into_iter().next() else { panic!("no popup") };
    assert_eq!(url, URL, "the menu is this plugin in popup mode");
    (spec, line)
}

fn view() -> View {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    view
}

#[test]
fn the_popup_draws_its_title_and_items_inside_a_frame() {
    let (spec, _) = tab_menu(&mut view());
    let (width, height) = spec.popup_size();
    let mut popup = Popup::new(spec, FROM_PANE);
    let shown = screen(&mut popup, height, width);
    assert_eq!(shown.lines.len(), height);
    assert!(shown.lines[0].starts_with('╭') && shown.lines[height - 1].starts_with('╰'));
    for text in ["t3", "Switch", "Rename", "Close"] {
        assert!(shown.shows(text), "{text}");
    }
    assert!(popup.take_dirty() && !popup.take_dirty());
}

#[test]
fn closing_a_tab_asks_to_confirm_in_a_next_menu_that_opens_at_the_same_height_and_defaults_to_cancel() {
    let mut view = view();
    let (menu, opened_at) = tab_menu(&mut view);
    let mut popup = Popup::new(menu, FROM_PANE);
    let asked = result_of(&press_keys(&mut popup, &[Key::Down, Key::Enter]), FROM_PANE);
    assert_eq!(asked.item, "", "nothing to run until a name is given");

    let opened = view.handle(Event::MenuResult(asked.clone()));
    let [Fx::OpenPopup { spec, line, .. }] = opened.as_slice() else { panic!("{opened:?}") };
    assert_eq!(*line, opened_at, "the input opens at the same height");
    assert!(spec.dialog);

    let mut typing = Popup::new(spec.clone(), FROM_PANE);
    let named =
        result_of(&press_keys(&mut typing, &[Key::Backspace, Key::Backspace, Key::Char('d'), Key::Char('v'), Key::Enter]), FROM_PANE);
    assert_eq!(view.handle(Event::MenuResult(named)), [Fx::RenameTab { tab_id: 3, name: "dv".into() }]);
    assert_eq!(press_keys(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Fx::ClosePopup], "Escape names nothing");
    assert!(choose(spec, "Rename", Some("x")).is_some());
}

#[test]
fn the_rename_dialog_shows_the_action_the_name_and_three_buttons_that_save_clear_and_cancel() {
    let mut view = view();
    let (menu, _) = tab_menu(&mut view);
    let asked = result_of(&press_keys(&mut Popup::new(menu, FROM_PANE), &[Key::Down, Key::Enter]), FROM_PANE);
    let Some(Fx::OpenPopup { spec, width, height, .. }) = view.handle(Event::MenuResult(asked)).into_iter().next() else {
        panic!("no dialog")
    };

    let dialog = |popup: &mut Popup| screen(popup, height, width);
    let mut popup = Popup::new(spec.clone(), FROM_PANE);
    let shown = dialog(&mut popup);
    assert!(shown.lines[1].trim_matches(|c: char| c == '│' || c == ' ') == "rename" && shown.shows("t3▏"), "{:?}", shown.lines);
    assert!(shown.shows("↵ save") && shown.shows("^c clear") && shown.shows("esc cancel"));
    let buttons = shown.line_of("↵ save");
    let column = |label: &str| shown.line(label).find(label).map(|byte| shown.line(label)[..byte].chars().count()).unwrap();

    popup.handle(Event::Key(Key::CtrlC));
    assert!(dialog(&mut popup).shows("│ ▏"), "Ctrl+C empties the input");
    for c in "dv".chars() {
        popup.handle(Event::Key(Key::Char(c)));
    }
    let clicked = |popup: &mut Popup, label: &str| {
        popup.handle(zellij_plugin_kit::core::event::Event::Mouse(zellij_plugin_kit::core::event::Mouse::LeftClick {
            line: buttons,
            col: column(label),
            at_ms: 0,
        }))
    };
    assert_eq!(result_of(&clicked(&mut popup, "↵ save"), FROM_PANE).text.as_deref(), Some("dv"));

    let mut cleared = Popup::new(spec.clone(), FROM_PANE);
    dialog(&mut cleared);
    assert!(clicked(&mut cleared, "^c clear").is_empty());
    assert!(dialog(&mut cleared).shows("│ ▏"), "the clear button empties the input");

    let mut cancelled = Popup::new(spec, FROM_PANE);
    dialog(&mut cancelled);
    assert_eq!(clicked(&mut cancelled, "esc cancel"), [Fx::ClosePopup]);
}

fn agent_menu(view: &mut View) -> MenuSpec {
    show(view, &[agent("main", 2, 7, AgentState::Working)]);
    let line = screen(view, 20, 32).line_of("proj7");
    let Some(Fx::OpenPopup { spec, url, .. }) = view.handle(right_click(line)).into_iter().next() else { panic!("no popup") };
    assert_eq!(url, URL, "the agent menu is this plugin in popup mode too");
    spec
}

#[test]
fn the_agent_menu_offers_focus_and_close_pane_and_returns_the_chosen_one_to_the_view_without_running_anything() {
    let mut popup = Popup::new(agent_menu(&mut sidebar()), FROM_PANE);
    let shown = screen(&mut popup, 20, 40);
    assert!(shown.shows("Focus") && shown.shows("Close pane") && !shown.shows("Remove"));

    for (keys, item) in [(vec![Key::Enter], "focus"), (vec![Key::Down, Key::Enter], "close_pane")] {
        let effects = press_keys(&mut Popup::new(agent_menu(&mut sidebar()), FROM_PANE), &keys);
        assert_eq!(result_of(&effects, FROM_PANE).item, item);
        assert_eq!(effects.last(), Some(&Fx::ClosePopup));
    }
}

#[test]
fn the_choice_in_the_agent_menu_goes_back_through_the_view() {
    let mut view = sidebar();
    let mut popup = Popup::new(agent_menu(&mut view), FROM_PANE);
    let chosen = result_of(&press_keys(&mut popup, &[Key::Down, Key::Enter]), FROM_PANE);
    assert_eq!(view.handle(Event::MenuResult(chosen)), [Fx::Run(Cmd::ClosePane { session: "main".into(), pane_id: 7 })]);
}

#[test]
fn events_other_than_keys_and_clicks_are_ignored_by_a_popup_and_ask_for_no_redraw() {
    let mut popup = Popup::new(agent_menu(&mut sidebar()), FROM_PANE);
    popup.take_dirty();
    assert!(popup.handle(Event::Timer).is_empty() && popup.handle(Event::Granted).is_empty());
    assert!(popup.handle(right_click(2)).is_empty());
    assert!(popup.handle(Event::CmdDone { cmd: Cmd::ListPanes { session: "main".into(), generation: 1 }, result: Ok("[]".into()) }).is_empty());
    assert!(popup.handle(session_update(&[("main", true)], &[])).is_empty());
    assert!(!popup.take_dirty(), "nothing changed");
}
