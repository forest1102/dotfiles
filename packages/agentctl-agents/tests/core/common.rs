#![allow(dead_code)]

use agentctl_agents::core::cmd::Cmd;
use agentctl_agents::core::roles::view::View;
use agentctl_agents::core::{Ev, Fx};
use agentctl_types::Call;
use agentctl_types::Observation;
use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::TabRef;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{panes, place, plugin, screen, tabs, terminal};

pub use agentctl_agents::testing::agent;

pub const URL: &str = "file:/x/agentctl-agents.wasm";
pub const WORKSPACES_URL: &str = "file:/x/zellij-workspaces.wasm";

pub fn running() -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    arrange(&mut view, tabs(1));
    view.handle(listed(&[]));
    view
}

pub fn arrange(view: &mut View, active_tabs: Vec<TabRef>) -> Vec<Fx> {
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        view,
        "main",
        9,
        active_tabs,
        panes(vec![
            (0, vec![own, plugin(8, WORKSPACES_URL), terminal(10, 32, 0, true)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    )
}

pub fn listed(agents: &[Observation]) -> Ev {
    Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Ok(serde_json::to_string(agents).unwrap()) }
}

pub fn show(view: &mut View, agents: &[Observation]) -> Vec<Fx> {
    let effects = view.handle(listed(agents));
    screen(view, 20, 32);
    effects
}
