use zellij_plugin_kit::core::event::{Event, Keymap};
use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::model::Model;
use crate::core::{Ev, Fx, Incoming, Outgoing};

#[derive(Default)]
pub struct Bar {
    model: Model,
    keymap: Keymap,
    dirty: bool,
}

impl Bar {
    pub fn keymap(&self) -> &Keymap {
        &self.keymap
    }

    pub fn session(&self) -> Option<&str> {
        self.model.layout.session.as_deref()
    }

    /// 右端に出す、外から届いた文字。
    pub fn extra(&self) -> String {
        self.model.badges.bar()
    }
}

impl Role<Cmd, Incoming, Outgoing> for Bar {
    fn handle(&mut self, event: Ev) -> Vec<Fx> {
        match event {
            Event::Granted => return vec![Fx::SetSelectable(false)],
            Event::Ext(Incoming::Badges(badges)) => self.dirty |= self.model.badges.apply(badges),
            Event::Mode { session, keymap } => {
                self.dirty |= self.model.layout.session != session || self.keymap != keymap;
                self.model.layout.session = session;
                self.keymap = keymap;
            }
            _ => {}
        }
        Vec::new()
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.model.layout
    }
}
