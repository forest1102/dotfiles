use std::path::{Path, PathBuf};

use anodized::spec;
use serde::Deserialize;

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

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Closing {
    Pane {
        session: String,
        pane_id: u32,
    },
    /// タブの端末ペインがすべて worktree の中なら、ペインごとではなくタブを閉じる。
    Tab {
        session: String,
        tab_id: u64,
    },
}

/// `worktree` の中にカレントディレクトリがある端末ペイン（Claude も Neovim も）を、全セッションから探す。
#[spec(
    ensures: |ref out| [
        // 閉じるのは、worktree の中にある動いている端末ペインだけ。タブごと閉じるのは、そのタブの動いている端末ペインがすべて中にあるとき
        panes
            .iter()
            .filter(|(_, pane)| !pane.is_plugin && !pane.exited)
            .all(|(session, pane)| {
                let inside = pane.pane_cwd.as_deref().is_some_and(|cwd| cwd.starts_with(worktree));
                let covered = out.iter().any(|item| match item {
                    Closing::Pane { session: s, pane_id } => s == session && *pane_id == pane.id,
                    Closing::Tab { session: s, tab_id } => s == session && *tab_id == pane.tab_id,
                });
                covered == inside
            }),
        out.iter().all(|item| match item {
            Closing::Pane { .. } => true,
            Closing::Tab { session, tab_id } => panes
                .iter()
                .filter(|(s, p)| s == session && p.tab_id == *tab_id && !p.is_plugin && !p.exited)
                .all(|(_, p)| p.pane_cwd.as_deref().is_some_and(|cwd| cwd.starts_with(worktree))),
        }),
        out.iter().enumerate().all(|(index, item)| !out[..index].contains(item)),
    ],
)]
pub fn panes_to_close(panes: &[(String, PaneInfo)], worktree: &Path) -> Vec<Closing> {
    let terminal = |pane: &PaneInfo| !pane.is_plugin && !pane.exited;
    let inside = |pane: &PaneInfo| pane.pane_cwd.as_deref().is_some_and(|cwd| cwd.starts_with(worktree));
    let mut closing = Vec::new();
    for (session, pane) in panes.iter().filter(|(_, pane)| terminal(pane) && inside(pane)) {
        let whole_tab =
            panes.iter().filter(|(other, p)| other == session && p.tab_id == pane.tab_id && terminal(p)).all(|(_, p)| inside(p));
        let item = if whole_tab {
            Closing::Tab { session: session.clone(), tab_id: pane.tab_id }
        } else {
            Closing::Pane { session: session.clone(), pane_id: pane.id }
        };
        if !closing.contains(&item) {
            closing.push(item);
        }
    }
    closing
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pane_in(tab_id: u64, id: u32, cwd: &str) -> PaneInfo {
        PaneInfo { id, tab_id, pane_cwd: Some(cwd.into()), pane_command: Some("x".into()), ..PaneInfo::default() }
    }

    #[test]
    fn only_panes_inside_the_worktree_are_closed_and_a_tab_only_when_none_of_its_terminals_stays() {
        let plugin = PaneInfo { is_plugin: true, ..pane_in(1, 9, "/elsewhere") };
        let finished = PaneInfo { exited: true, ..pane_in(1, 8, "/elsewhere") };
        let panes: Vec<(String, PaneInfo)> = [
            pane_in(1, 1, "/w/feat"),
            pane_in(1, 2, "/w/feat/src"),
            plugin,
            finished,
            pane_in(2, 3, "/w/feat"),
            pane_in(2, 4, "/home"),
            pane_in(3, 5, "/w/feat-other"),
            PaneInfo { pane_cwd: None, ..pane_in(4, 6, "") },
        ]
        .into_iter()
        .map(|pane| ("s".to_string(), pane))
        .collect();

        let closing = panes_to_close(&panes, Path::new("/w/feat"));

        assert_eq!(closing, [Closing::Tab { session: "s".into(), tab_id: 1 }, Closing::Pane { session: "s".into(), pane_id: 3 }]);
    }

    #[test]
    fn a_tab_in_one_session_is_not_kept_by_a_shell_in_the_same_numbered_tab_of_another_session() {
        let panes = vec![("a".to_string(), pane_in(1, 1, "/w/feat")), ("b".to_string(), pane_in(1, 1, "/elsewhere"))];

        assert_eq!(panes_to_close(&panes, Path::new("/w/feat")), [Closing::Tab { session: "a".into(), tab_id: 1 }]);
    }

    #[test]
    fn the_pane_list_of_a_real_zellij_is_read_for_the_fields_we_use() {
        let panes: Vec<PaneInfo> =
            serde_json::from_str(include_str!("../../../tests/fixtures/list-panes.json")).expect("the real output parses");

        let terminal = |id: u32| panes.iter().find(|pane| !pane.is_plugin && pane.id == id).unwrap();
        assert_eq!(panes.len(), 5);
        assert_eq!(panes.iter().filter(|pane| pane.is_plugin).count(), 3);
        assert_eq!((terminal(0).pane_command.as_deref(), terminal(0).tab_name.as_str()), (Some("zsh"), "Tab #1"));
        let sleeping = terminal(1);
        assert_eq!(sleeping.pane_command.as_deref(), Some("sleep 300"));
        assert_eq!(sleeping.pane_cwd.as_deref(), Some(Path::new("/home/user/.worktrees/dotfiles/feat-agent-launcher")));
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
