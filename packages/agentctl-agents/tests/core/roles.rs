mod popup;
mod view;

use std::collections::BTreeMap;

use agentctl_agents::core::roles::Mode;
use agentctl_agents::core::Incoming;
use agentctl_agents::infrastructure::build;
use zellij_plugin_kit::core::event::{Event, Key};
use zellij_plugin_kit::testing::tabs;

#[test]
fn an_unknown_mode_is_an_inert_role_that_neither_polls_nor_draws() {
    for mode in [None, Some("broker"), Some("nonsense")] {
        assert_eq!(Mode::from_config(mode), Mode::Inert, "{mode:?}");
    }
    let mut inert = build(Mode::Inert, &BTreeMap::new()).expect("a role exists, so the pane stays");
    for event in [Event::Granted, Event::Timer, Event::Tabs(tabs(1)), Event::Key(Key::Enter), Event::Ext(Incoming::Attached { clients: 1 })]
    {
        assert!(inert.handle(event).is_empty());
    }
    assert!(inert.draw(10, 30).is_empty() && !inert.take_dirty());
}

#[test]
fn a_popup_without_its_menu_builds_no_role_and_a_view_always_does() {
    assert_eq!((Mode::from_config(Some("view")), Mode::from_config(Some("popup"))), (Mode::View, Mode::Popup));
    assert!(build(Mode::View, &BTreeMap::new()).is_some());
    assert!(build(Mode::Popup, &BTreeMap::new()).is_none());
}
