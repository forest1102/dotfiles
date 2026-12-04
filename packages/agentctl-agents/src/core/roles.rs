use agentctl_types::{Call, StatusCheck};
use zellij_plugin_kit::core::layout::Layout;
use zellij_plugin_kit::core::popup::Expansion;
use zellij_plugin_kit::core::popup_role::{PopupQuery, PopupRole};
use zellij_plugin_kit::core::role::Role;

use crate::core::cmd::Cmd;
use crate::core::keys::MenuTarget;
use crate::core::menu::removal_choices;
use crate::core::{Ev, Fx, Incoming, Outgoing};

pub mod view;

pub const REFRESH_SECS: f64 = 2.0;

/// `agentctl list` の答えを待つ上限（秒）。これを過ぎたら、答えが来ないものとして次を始める。
pub const IN_FLIGHT_SECS: u64 = 10;

/// `shep ps --json` を尋ねる間隔（秒）。shep は node の CLI で 1 回に 1 秒ほどかかるので、agentctl より間をあける。
pub const SHEP_REFRESH_SECS: u64 = 10;

/// `shep ps --json` の答えを待つ上限（秒）。
pub const SHEP_IN_FLIGHT_SECS: u64 = 30;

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

/// 浮動メニュー。エージェントの worktree を消す前に、`agentctl status-check` で状態を問い合わせ、その答えから選択肢を作る。
pub type Popup = PopupRole<StatusQuery>;

pub struct StatusQuery;

impl PopupQuery for StatusQuery {
    type Cmd = Cmd;
    type In = Incoming;
    type Out = Outgoing;

    fn query(target: &str) -> Option<Fx> {
        let MenuTarget::Agent { cwd, .. } = serde_json::from_str(target).ok()?;
        Some(Fx::Run(Cmd::Agentctl(Call::StatusCheck { path: cwd })))
    }

    fn expanded(cmd: &Cmd, result: Result<String, String>) -> Option<Result<Expansion, String>> {
        let Cmd::Agentctl(Call::StatusCheck { .. }) = cmd else { return None };
        let check = result.and_then(|out| serde_json::from_str::<StatusCheck>(&out).map_err(|e| format!("status-check: {e}")));
        Some(check.map(|c| removal_choices(&c)))
    }
}
