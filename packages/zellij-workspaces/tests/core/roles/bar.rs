use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Binding, Event, Keymap};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::screen;
use zellij_workspaces::core::roles::bar::Bar;
use zellij_workspaces::core::Incoming;
use zellij_workspaces::presentation::roles::bar::{CAP_LEFT, CAP_RIGHT};

fn mode(session: &str, mode: &str, bindings: &[(&str, &str)]) -> Event<zellij_workspaces::core::cmd::Cmd, Incoming> {
    let bindings = bindings.iter().map(|(key, action)| Binding { key: key.to_string(), actions: vec![action.to_string()] }).collect();
    Event::Mode { session: Some(session.into()), keymap: Keymap { mode: mode.into(), bindings } }
}

fn badge(source: &str, bar: &str) -> Event<zellij_workspaces::core::cmd::Cmd, Incoming> {
    Event::Ext(Incoming::Badges(Badges { source: source.into(), bar: bar.into(), ..Badges::default() }))
}

#[test]
fn the_bar_shows_the_mode_its_keys_and_the_session_on_the_last_row() {
    let mut bar = Bar::default();
    bar.handle(mode("g1", "Normal", &[("ctrl+b", "SwitchToMode:Tmux")]));
    let shown = screen(&mut bar, 3, 60);
    assert_eq!(shown.lines.len(), 3);
    assert!(shown.lines[..2].iter().all(String::is_empty), "only the last row is drawn");
    let line = &shown.lines[2];
    assert!(
        line.starts_with(&format!("{CAP_LEFT} NORMAL {CAP_RIGHT}"))
            && line.contains("ctrl+b prefix")
            && line.ends_with(&format!("g1 {CAP_RIGHT}")),
        "{line:?}"
    );

    bar.handle(mode("g1", "Tmux", &[("N", "NewTab")]));
    assert!(screen(&mut bar, 1, 60).line("PREFIX").contains("N new ws"));
}

#[test]
fn the_bar_follows_the_mode_and_the_session_and_says_so_when_it_changes() {
    let mut bar = Bar::default();
    assert!(!bar.take_dirty());
    bar.handle(mode("g1", "Normal", &[]));
    assert!(bar.take_dirty() && !bar.take_dirty(), "a change is reported once");
    bar.handle(mode("g1", "Normal", &[]));
    assert!(!bar.take_dirty(), "the same mode again is not a change");
    bar.handle(mode("g2", "Normal", &[]));
    assert!(bar.take_dirty());
    assert!(screen(&mut bar, 1, 60).lines[0].ends_with(&format!("g2 {CAP_RIGHT}")));
}

#[test]
fn the_texts_sent_by_other_programs_are_shown_on_the_right_in_the_order_of_their_names() {
    let mut bar = Bar::default();
    bar.handle(mode("g1", "Normal", &[]));
    bar.handle(badge("b", "x"));
    bar.handle(badge("a", "2● 1!"));
    assert!(bar.take_dirty());
    assert!(screen(&mut bar, 1, 60).lines[0].ends_with(&format!("g1 {CAP_RIGHT} 2● 1! x")));

    bar.handle(badge("a", "2● 1!"));
    assert!(!bar.take_dirty(), "the same message again is not a change");
    bar.handle(badge("a", ""));
    assert!(screen(&mut bar, 1, 60).lines[0].ends_with(&format!("g1 {CAP_RIGHT} x")), "an empty message clears that source");
}

#[test]
fn the_bar_never_takes_the_focus_and_asks_to_be_drawn_only_when_something_it_shows_changes() {
    let mut bar = Bar::default();
    assert_eq!(bar.handle(Event::Granted), [zellij_workspaces::core::Fx::SetSelectable(false)]);
    bar.take_dirty();
    bar.handle(mode("g1", "Normal", &[]));
    assert!(bar.take_dirty(), "a new mode and session");
    bar.handle(mode("g1", "Normal", &[]));
    assert!(!bar.take_dirty(), "the same again");
    bar.handle(badge("agents", "1●"));
    assert!(bar.take_dirty(), "a new text from outside");
    bar.handle(badge("agents", "1●"));
    assert!(!bar.take_dirty(), "the same text again");
}
