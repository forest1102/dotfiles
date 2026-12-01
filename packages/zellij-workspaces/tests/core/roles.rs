mod bar;
mod daemon;
mod popup;
mod view;

use std::collections::BTreeMap;

use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key};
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
