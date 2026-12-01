use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::{Ev, Fx, Incoming, Outgoing};

pub mod popup;
pub mod view;

pub const REFRESH_SECS: f64 = 2.0;

/// `agentctl list` の答えを待つ上限（秒）。これを過ぎたら、答えが来ないものとして次を始める。
pub const IN_FLIGHT_SECS: u64 = 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    View,
    Popup,
    Inert,
}

impl Mode {
    pub fn from_config(value: Option<&str>) -> Mode {
        match value {
            Some("view") => Mode::View,
            Some("popup") => Mode::Popup,
            _ => Mode::Inert,
        }
    }
}

/// 知らない `mode` のペイン。描画もポーリングもしない（古い設定の `mode` が、別の役割として動き出さないように）。
#[derive(Default)]
pub struct Inert {
    layout: Layout,
}

impl Role<Cmd, Incoming, Outgoing> for Inert {
    fn handle(&mut self, _: Ev) -> Vec<Fx> {
        Vec::new()
    }

    fn take_dirty(&mut self) -> bool {
        false
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.layout
    }
}
