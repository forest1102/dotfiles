pub mod bar;
pub mod daemon;
pub mod view;

use zellij_plugin_kit::core::popup_role::{PopupQuery, PopupRole};

use crate::core::cmd::Cmd;
use crate::core::{Incoming, Outgoing};

pub const REFRESH_SECS: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    View,
    Daemon,
    Bar,
    Popup,
}

impl Mode {
    pub fn from_config(value: Option<&str>) -> Mode {
        match value {
            Some("daemon") => Mode::Daemon,
            Some("bar") => Mode::Bar,
            Some("popup") => Mode::Popup,
            _ => Mode::View,
        }
    }
}

/// 浮動メニュー。問い合わせの項目を持たないので、コマンドを走らせない。
pub type Popup = PopupRole<NoQuery>;

pub struct NoQuery;

impl PopupQuery for NoQuery {
    type Cmd = Cmd;
    type In = Incoming;
    type Out = Outgoing;
}
