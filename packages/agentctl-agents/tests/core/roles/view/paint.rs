//! 色: ペイン全体の塗りと、カーソルの帯。文字の並びは `view.rs` が見る。

use agentctl_agents::core::cmd::Cmd;
use agentctl_types::{AgentState, Call, Project};
use zellij_plugin_kit::core::event::{Event, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette::{Rgb, PANEL, SELECTED};
use zellij_plugin_kit::testing::{assert_painted, press, screen};

use crate::common::{agent, running, show};

/// ペインの色（`PANEL`）とカーソルの帯。描いた行は、どれかの色で塗り始める。
const PAINTED: &[Rgb] = &[PANEL, SELECTED];

#[test]
fn every_screen_paints_the_whole_pane_in_the_panel_colour_and_the_cursor_is_a_band() {
    let mut cjk = agent("日本語のセッション", 2, 7, AgentState::Working);
    cjk.title = "サイドバーを塗る".into();
    cjk.branch = Some("機能/日本語".into());
    let agents = [cjk, agent("elsewhere", 5, 1, AgentState::Idle)];
    for (rows, cols) in [(20, 32), (1, 32), (3, 10), (40, 60)] {
        // 一覧
        let mut view = running();
        show(&mut view, &agents);
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "list");
        // 畳んだ画面
        view.handle(Event::Sidebar(SidebarCmd::Collapse));
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "collapsed");
    }
    let mut view = running();
    show(&mut view, &agents);
    // カーソルは反転ではなく、帯
    view.handle(press('j'));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.selected.len(), 1, "{:?}", shown.lines);
    assert!(shown.raw.iter().all(|line| !line.contains("\x1b[7m")));
}

#[test]
fn the_project_picker_paints_every_row_to_the_exact_size() {
    let projects = [
        Project { path: "/p/x".into(), name: "x".into(), exists: true, ..Project::default() },
        Project { path: "/p/日本語".into(), name: "日本語のプロジェクト".into(), exists: true, ..Project::default() },
    ];
    for (rows, cols) in [(20, 40), (1, 40), (3, 12), (40, 60)] {
        // 読み込み中
        let mut view = running();
        view.handle(press('N'));
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "loading");
        // 一覧が届いたあと
        view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Projects), result: Ok(serde_json::to_string(&projects).unwrap()) });
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "picker");
    }
}
