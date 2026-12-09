mod bar;
mod daemon;
mod popup;
mod view;

use std::collections::BTreeMap;

use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_workspaces::core::model::Folds;
use zellij_workspaces::core::roles::Mode;
use zellij_workspaces::core::Incoming;
use zellij_workspaces::infrastructure::build;

#[test]
fn every_role_ignores_events_meant_for_the_others_and_a_popup_needs_its_menu() {
    for mode in [Mode::View, Mode::Daemon, Mode::Bar] {
        let mut role = build(mode, &BTreeMap::new()).unwrap_or_else(|| panic!("{mode:?}"));
        role.handle(Event::Ext(Incoming::Badges(Badges::default())));
        role.handle(Event::MenuFailed);
        role.handle(Event::Key(Key::Enter));
        role.draw(5, 30);
    }
    assert_eq!(
        [Mode::from_config(Some("daemon")), Mode::from_config(Some("bar")), Mode::from_config(Some("popup"))],
        [Mode::Daemon, Mode::Bar, Mode::Popup]
    );
    assert!(build(Mode::Popup, &BTreeMap::new()).is_none());
}

#[test]
fn the_bar_and_the_daemon_ignore_the_folds_the_views_send_each_other() {
    for mode in [Mode::Bar, Mode::Daemon] {
        let mut role = build(mode, &BTreeMap::new()).unwrap_or_else(|| panic!("{mode:?}"));
        let folds = Folds { seq: 3, from: 9, sender: 9, closed: ["main".to_string()].into() };
        assert!(role.handle(Event::Ext(Incoming::Folds(folds))).is_empty(), "{mode:?}");
        assert!(!role.take_dirty(), "{mode:?}: nothing to redraw");
    }
}

#[test]
fn the_bar_and_the_daemon_ignore_the_sidebar_state_the_views_send_each_other() {
    use zellij_workspaces::core::model::SavedSidebar;
    for mode in [Mode::Bar, Mode::Daemon] {
        let mut role = build(mode, &BTreeMap::new()).unwrap_or_else(|| panic!("{mode:?}"));
        for incoming in [Incoming::Sidebar(SavedSidebar { collapsed: true }), Incoming::SavedSidebar(SavedSidebar { collapsed: true })] {
            assert!(role.handle(Event::Ext(incoming)).is_empty(), "{mode:?}");
        }
        assert!(!role.take_dirty(), "{mode:?}: nothing to redraw");
    }
}

#[test]
fn the_bar_and_the_daemon_ignore_the_sessions_the_views_send_each_other() {
    for mode in [Mode::Bar, Mode::Daemon] {
        let mut role = build(mode, &BTreeMap::new()).unwrap_or_else(|| panic!("{mode:?}"));
        let groups = vec![zellij_workspaces::core::model::Group { name: "a".into(), current: true }];
        for sessions in [Incoming::Sessions { groups: groups.clone(), tabs: BTreeMap::new(), clients: None }, Incoming::SessionPush { groups, tabs: BTreeMap::new() }] {
            assert!(role.handle(Event::Ext(sessions)).is_empty(), "{mode:?}");
        }
        assert!(!role.take_dirty(), "{mode:?}: nothing to redraw");
    }
}

#[test]
fn the_bar_and_the_daemon_ignore_the_answers_about_the_agents_and_the_popup_has_no_use_for_them() {
    use zellij_workspaces::core::cmd::Cmd;
    for mode in [Mode::Bar, Mode::Daemon] {
        let mut role = build(mode, &BTreeMap::new()).unwrap_or_else(|| panic!("{mode:?}"));
        for cmd in [Cmd::ListPanes { session: "main".into(), generation: 1 }, Cmd::DumpScreen { session: "main".into(), pane_id: 7, generation: 1 }] {
            assert!(role.handle(Event::CmdDone { cmd, result: Ok("[]".into()) }).is_empty(), "{mode:?}");
        }
        let closed = Event::CmdDone { cmd: Cmd::ClosePane { session: "main".into(), pane_id: 7 }, result: Ok(String::new()) };
        assert!(role.handle(closed).is_empty(), "{mode:?}");
        assert!(!role.take_dirty(), "{mode:?}: nothing to redraw");
    }
}
