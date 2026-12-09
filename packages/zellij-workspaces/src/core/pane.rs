//! `zellij action list-panes --all --json` の読み取りと、Claude のペインの選び方。純粋な関数だけを置く。

use std::path::PathBuf;

use anodized::spec;
use serde::Deserialize;

/// Claude のコマンド名。`pane_command` の先頭の語の basename がこれのペインが Claude。
pub const CLAUDE_COMMAND: &str = "claude";

/// `zellij action list-panes -a -j` の 1 件のうち、使う項目だけ。知らない項目は読み飛ばす。
#[derive(Debug, Clone, PartialEq, Eq, Default, Deserialize)]
#[serde(default)]
pub struct PaneInfo {
    pub id: u32,
    pub is_plugin: bool,
    pub title: String,
    /// 前面のプロセスの argv を空白でつないだもの。プラグインのペインや、取れなかったときは無い。
    pub pane_command: Option<String>,
    pub pane_cwd: Option<PathBuf>,
    pub tab_id: u64,
    pub tab_name: String,
    pub exited: bool,
}

/// コマンドの先頭の語の basename。
#[spec(
    ensures: |out| !out.contains('/') && !out.contains(char::is_whitespace) && command.contains(out),
)]
pub fn program_name(command: &str) -> &str {
    let program = command.split_whitespace().next().unwrap_or("");
    program.rsplit('/').next().unwrap_or("")
}

/// 画面を読む対象: 端末ペインで、終わっておらず、前面のコマンドが Claude のもの。
/// 引数は見ない（`vim claude.txt` を誤認しない）。
pub fn is_running_claude(pane: &PaneInfo) -> bool {
    !pane.is_plugin && !pane.exited && pane.pane_command.as_deref().is_some_and(|command| program_name(command) == CLAUDE_COMMAND)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn running(command: &str) -> PaneInfo {
        PaneInfo { pane_command: Some(command.into()), ..PaneInfo::default() }
    }

    #[test]
    fn the_program_name_is_the_basename_of_the_first_word() {
        assert_eq!(program_name("/a/b/claude --x"), "claude");
        assert_eq!(program_name("  nvim --listen /s"), "nvim");
        assert_eq!(program_name("vim claude.txt"), "vim");
        assert_eq!(program_name("/a/b/ x"), "");
        assert_eq!(program_name(""), "");
        assert_eq!(program_name("   "), "");
    }

    #[test]
    fn only_the_first_word_of_the_command_decides_whether_it_is_claude() {
        assert!(is_running_claude(&running("/a/b/claude --x")));
        assert!(is_running_claude(&running("claude")));
        assert!(!is_running_claude(&running("vim claude.txt")));
        assert!(!is_running_claude(&running("sleep 200")));
        assert!(!is_running_claude(&running("")));
        assert!(!is_running_claude(&PaneInfo::default()), "a pane whose command could not be read is not Claude");
    }

    #[test]
    fn a_plugin_pane_and_a_finished_pane_are_not_claude_even_with_the_command() {
        assert!(!is_running_claude(&PaneInfo { is_plugin: true, ..running("claude") }));
        assert!(!is_running_claude(&PaneInfo { exited: true, ..running("claude") }));
    }

    #[test]
    fn the_pane_list_of_a_real_zellij_is_read_for_the_fields_we_use() {
        let panes: Vec<PaneInfo> = serde_json::from_str(include_str!("../../tests/fixtures/list-panes.json")).expect("the real output parses");

        let terminal = |id: u32| panes.iter().find(|pane| !pane.is_plugin && pane.id == id).unwrap();
        assert_eq!(panes.len(), 5);
        assert_eq!(panes.iter().filter(|pane| pane.is_plugin).count(), 3);
        assert_eq!((terminal(0).pane_command.as_deref(), terminal(0).tab_name.as_str()), (Some("zsh"), "Tab #1"));
        let sleeping = terminal(1);
        assert_eq!(sleeping.pane_command.as_deref(), Some("sleep 300"));
        assert_eq!(
            sleeping.pane_cwd.as_deref(),
            Some(std::path::Path::new("/home/user/.worktrees/dotfiles/feat-agent-launcher"))
        );
        assert!(!sleeping.exited);
        assert!(panes.iter().filter(|pane| pane.is_plugin).all(|pane| pane.pane_command.is_none() && pane.pane_cwd.is_none()));
    }

    #[test]
    fn the_pane_list_ignores_fields_it_does_not_know_and_tolerates_missing_ones() {
        let panes: Vec<PaneInfo> = serde_json::from_str(
            r#"[{"id": 4, "tab_id": 9, "future_field": {"a": [1]}}, {"id": 5, "pane_command": null, "exited": true}]"#,
        )
        .unwrap();

        assert_eq!((panes[0].id, panes[0].tab_id, panes[0].pane_command.clone()), (4, 9, None));
        assert!(panes[1].exited);
    }
}
