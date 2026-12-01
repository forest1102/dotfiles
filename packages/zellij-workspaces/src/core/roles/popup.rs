use zellij_plugin_kit::core::event::{Event, Mouse};
use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::popup::{effects, MenuSpec, PopupState};
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::{Fx, Incoming, Outgoing};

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
}

impl Popup {
    pub fn state(&self) -> &PopupState {
        &self.state
    }
}

impl Role<Cmd, Incoming, Outgoing> for Popup {
    fn handle(&mut self, event: crate::core::Ev) -> Vec<Fx> {
        let outs = match event {
            Event::Key(key) => self.state.key(key),
            Event::Mouse(Mouse::LeftClick { line, col, .. }) => self.state.click(line, col),
            _ => return Vec::new(),
        };
        self.dirty = true;
        effects(self.origin, outs, |_| None)
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.layout
    }
}
