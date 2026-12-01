use agentctl_types::Call;
use anodized::spec;
use serde::{Deserialize, Serialize};
use zellij_plugin_kit::core::event::Command;

/// 外部コマンド。引数と、結果を受け取るときの識別（context）をここだけで決める。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Cmd {
    Agentctl(Call),
    /// 別のセッションのペインも閉じられるよう、CLI で閉じる。
    ClosePane {
        session: String,
        pane_id: u32,
    },
}

impl Command for Cmd {
    #[spec(
        ensures: |ref argv| [
            argv.first().map(String::as_str) == Some(if matches!(self, Cmd::ClosePane { .. }) { "zellij" } else { "agentctl" }),
            // セッション名は 1 語にくっつけ、`-` で始まってもオプションと取り違えない
            match self {
                Cmd::ClosePane { session, .. } => argv.contains(&format!("--session={session}")),
                Cmd::Agentctl(_) => true,
            },
        ],
    )]
    fn argv(&self) -> Vec<String> {
        match self {
            Cmd::Agentctl(call) => call.argv(),
            Cmd::ClosePane { session, pane_id } => {
                ["zellij", &format!("--session={session}"), "action", "close-pane", "--pane-id", &format!("terminal_{pane_id}")]
                    .map(String::from)
                    .to_vec()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pane_is_closed_in_its_own_session_even_when_the_name_starts_with_a_dash() {
        let close = Cmd::ClosePane { session: "-odd".into(), pane_id: 4 };
        assert_eq!(close.argv().join(" "), "zellij --session=-odd action close-pane --pane-id terminal_4");
        assert_eq!(Cmd::Agentctl(Call::List).argv()[0], "agentctl", "an agentctl call goes to agentctl");
    }
}
