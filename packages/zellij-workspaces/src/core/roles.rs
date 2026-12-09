pub mod bar;
pub mod daemon;
pub mod view;

use zellij_plugin_kit::core::popup_role::{PopupRole, PopupTypes};

use crate::core::cmd::Cmd;
use crate::core::{Incoming, Outgoing};

/// daemon のタイマーの周期（秒）。
pub const REFRESH_SECS: f64 = 5.0;

/// view のタイマーの周期（秒）。Zellij のタイマーはどのタイマーが鳴ったかを区別しないので、鎖は 1 本だけにし、
/// Claude の一覧はそのたびに問う（前の問い合わせが終わっていれば）。セッションの走査は `SCAN_SECS` 以上たったときだけ。
pub const TICK_SECS: f64 = 2.0;

/// セッションの走査の最短の間隔（秒）。前の走査（追加の走査も数える）からこれだけたつまで、周期のタイマーは走査しない。
pub const SCAN_SECS: u64 = 5;

/// Claude の一覧の問い合わせの、段ごと（1 段目、2 段目）の答えを待つ上限（秒。段を始めたときから数える）。これを過ぎたら、答えが来ないものとして締める。
pub const IN_FLIGHT_SECS: u64 = 10;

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

/// 浮動メニュー。コマンドを走らせない。
pub type Popup = PopupRole<WorkspacesTypes>;

pub struct WorkspacesTypes;

impl PopupTypes for WorkspacesTypes {
    type Cmd = Cmd;
    type In = Incoming;
    type Out = Outgoing;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::cmd::{QUERY_KILL_SECS, QUERY_TIMEOUT_SECS};

    #[test]
    fn a_question_is_cut_off_and_killed_within_the_limit_of_one_stage() {
        // 1 つの問いの時間切れ（TERM）と、そのあとの kill までを足しても、段ごとの上限（`IN_FLIGHT_SECS`）に届かない。上限は最後の保険。
        // 段は 1 つの問いの時間切れで終わるので、上限は段ごとに数え直す（2 段目へ進むとき）
        const { assert!(QUERY_TIMEOUT_SECS + QUERY_KILL_SECS < IN_FLIGHT_SECS) };
    }
}
