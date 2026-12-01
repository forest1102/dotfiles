#![allow(dead_code)]

use zellij_plugin_kit::testing::{panes, place, plugin, tabs, terminal};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::Fx;

use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::role::Role;

pub const URL: &str = "file:/x/zellij-workspaces.wasm";

pub fn arrange(view: &mut View, active: u64) -> Vec<Fx> {
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        view,
        "main",
        9,
        tabs(active),
        panes(vec![
            (0, vec![own, terminal(10, 32, 0, true)]),
            (1, vec![terminal(11, 32, 0, false)]),
            (2, vec![terminal(12, 32, 0, false)]),
        ]),
    )
}

pub fn running(view: View, active: u64) -> View {
    let mut view = view;
    view.handle(Event::Granted);
    arrange(&mut view, active);
    view.handle(Event::CmdDone { cmd: Cmd::ListSessions, result: Ok("main [Created 1m ago] (current)\nother [Created 2m ago]\n".into()) });
    view
}
