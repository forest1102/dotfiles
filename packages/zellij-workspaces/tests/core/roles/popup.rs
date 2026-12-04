use crate::common::{arrange, sessions, URL};
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_plugin_kit::core::popup::MenuResult;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{choose, left_click, right_click, screen};
use zellij_workspaces::core::roles::popup::Popup;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::Fx;

const FROM_PANE: u32 = 9;

fn tab_menu(view: &mut View) -> (zellij_plugin_kit::core::popup::MenuSpec, usize) {
    let line = screen(view, 20, 32).line_of("t3");
    let effects = view.handle(right_click(line));
    let Some(Fx::OpenPopup { spec, line, url, .. }) = effects.into_iter().next() else { panic!("no popup") };
    assert_eq!(url, URL, "the menu is this plugin in popup mode");
    (spec, line)
}

fn press(popup: &mut Popup, keys: &[Key]) -> Vec<Fx> {
    keys.iter().flat_map(|key| popup.handle(Event::Key(*key))).collect()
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

fn view() -> View {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    view
}

#[test]
fn choosing_an_item_returns_it_to_the_view_and_closes_and_escape_closes_without_a_result() {
    let (spec, _) = tab_menu(&mut view());
    let mut popup = Popup::new(spec.clone(), FROM_PANE);
    let effects = press(&mut popup, &[Key::Enter]);
    assert_eq!(result_of(&effects).item, "switch");
    assert_eq!(effects.last(), Some(&Fx::ClosePopup));

    assert_eq!(press(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Fx::ClosePopup]);
    let mut clicked = Popup::new(spec, FROM_PANE);
    assert_eq!(result_of(&clicked.handle(left_click(2, 0))).item, "switch");
}

#[test]
fn the_popup_draws_its_title_and_items_inside_a_frame() {
    let (spec, _) = tab_menu(&mut view());
    let (width, height) = spec.popup_size();
    let mut popup = Popup::new(spec, FROM_PANE);
    let shown = screen(&mut popup, height, width);
    assert_eq!(shown.lines.len(), height);
    assert!(shown.lines[0].starts_with('╭') && shown.lines[height - 1].starts_with('╰'));
    for text in ["t3", "Switch", "Rename tab", "Close tab"] {
        assert!(shown.shows(text), "{text}");
    }
    assert!(popup.take_dirty() && !popup.take_dirty());
}

#[test]
fn closing_a_tab_asks_to_confirm_in_a_next_menu_that_opens_at_the_same_height_and_defaults_to_cancel() {
    let mut view = view();
    let (menu, opened_at) = tab_menu(&mut view);
    let mut popup = Popup::new(menu, FROM_PANE);
    let asked = result_of(&press(&mut popup, &[Key::Down, Key::Enter]));
    assert_eq!(asked.item, "", "nothing to run until a name is given");

    let opened = view.handle(Event::MenuResult(asked.clone()));
    let [Fx::OpenPopup { spec, line, .. }] = opened.as_slice() else { panic!("{opened:?}") };
    assert_eq!(*line, opened_at, "the input opens at the same height");
    assert!(spec.dialog);

    let mut typing = Popup::new(spec.clone(), FROM_PANE);
    let named = result_of(&press(&mut typing, &[Key::Backspace, Key::Backspace, Key::Char('d'), Key::Char('v'), Key::Enter]));
    assert_eq!(view.handle(Event::MenuResult(named)), [Fx::RenameTab { tab_id: 3, name: "dv".into() }]);
    assert_eq!(press(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Fx::ClosePopup], "Escape names nothing");
    assert!(choose(spec, "Rename tab", Some("x")).is_some());
}

#[test]
fn the_rename_dialog_shows_the_action_the_name_and_three_buttons_that_save_clear_and_cancel() {
    let mut view = view();
    let (menu, _) = tab_menu(&mut view);
    let asked = result_of(&press(&mut Popup::new(menu, FROM_PANE), &[Key::Down, Key::Enter]));
    let Some(Fx::OpenPopup { spec, width, height, .. }) = view.handle(Event::MenuResult(asked)).into_iter().next() else {
        panic!("no dialog")
    };

    let dialog = |popup: &mut Popup| screen(popup, height, width);
    let mut popup = Popup::new(spec.clone(), FROM_PANE);
    let shown = dialog(&mut popup);
    assert!(shown.shows("rename tab") && shown.shows("t3▏"), "{:?}", shown.lines);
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
    assert_eq!(result_of(&clicked(&mut popup, "↵ save")).text.as_deref(), Some("dv"));

    let mut cleared = Popup::new(spec.clone(), FROM_PANE);
    dialog(&mut cleared);
    assert!(clicked(&mut cleared, "^c clear").is_empty());
    assert!(dialog(&mut cleared).shows("│ ▏"), "the clear button empties the input");

    let mut cancelled = Popup::new(spec, FROM_PANE);
    dialog(&mut cancelled);
    assert_eq!(clicked(&mut cancelled, "esc cancel"), [Fx::ClosePopup]);
}

#[test]
fn the_popup_asks_to_be_drawn_when_it_opens_and_after_a_key_but_not_in_between() {
    let (spec, _) = tab_menu(&mut view());
    let mut popup = Popup::new(spec, FROM_PANE);
    assert!(popup.take_dirty(), "the first draw");
    assert!(!popup.take_dirty(), "nothing changed since");
    press(&mut popup, &[Key::Down]);
    assert!(popup.take_dirty(), "the selection moved");
}
