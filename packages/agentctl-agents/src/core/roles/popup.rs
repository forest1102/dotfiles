use agentctl_types::Call;
use agentctl_types::StatusCheck;
use zellij_plugin_kit::core::event::{Event, Mouse};
use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::popup::{effects, MenuSpec, PopupState};
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::keys::MenuTarget;
use crate::core::menu::removal_choices;
use crate::core::{Ev, Fx, Incoming, Outgoing};

pub struct Popup {
    layout: Layout,
    state: PopupState,
    origin: u32,
    dirty: bool,
}

impl Popup {
    pub fn new(spec: MenuSpec, origin: u32) -> Self {
        Popup { layout: Layout::default(), state: PopupState::new(spec), origin, dirty: true }
    }

    pub fn state(&self) -> &PopupState {
        &self.state
    }

    fn query(target: &str) -> Option<Fx> {
        match serde_json::from_str(target).ok()? {
            MenuTarget::Agent { cwd, .. } => Some(Fx::Run(Cmd::Agentctl(Call::StatusCheck { path: cwd }))),
            MenuTarget::NewWorktree(_) => None,
        }
    }
}

impl Role<Cmd, Incoming, Outgoing> for Popup {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        let outs = match event {
            Event::Key(key) => self.state.key(key),
            Event::Mouse(Mouse::LeftClick { line, col, .. }) => self.state.click(line, col),
            Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { .. }), result } => {
                let check = result.and_then(|out| serde_json::from_str::<StatusCheck>(&out).map_err(|e| format!("status-check: {e}")));
                self.state.expanded(check.map(|c| removal_choices(&c)))
            }
            _ => return Vec::new(),
        };
        self.dirty = true;
        let target = self.state.spec.target.clone();
        effects(self.origin, outs, |_| Self::query(&target))
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.layout
    }
}
