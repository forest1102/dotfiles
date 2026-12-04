//! 色: ペイン全体の塗り、今のタブの帯と棒、カーソルの帯。文字の並びは `view.rs` が見る。

use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::event::{Event, Mouse, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette::{bg, fg, CURRENT, FOAM, PANEL, SELECTED};
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::press;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::Incoming;
use zellij_workspaces::presentation::roles::view::{REPO_ICON, TAB_ICON};

use crate::common::{running, screen};

fn click(line: usize, col: usize, at_ms: u64) -> zellij_workspaces::core::Ev {
    Event::Mouse(Mouse::LeftClick { line, col, at_ms })
}

/// 描かれた行が、ペインの色（`PANEL`）かその上の帯で塗られ、ちょうど `cols` 桁で、全部を戻す SGR は行末の 1 回だけであること。
fn assert_painted(raw: &[String], rows: usize, cols: usize, context: &str) {
    assert_eq!(raw.len(), rows, "{context}: the number of rows");
    for (i, line) in raw.iter().enumerate() {
        let starts_with_colour = [PANEL, CURRENT, SELECTED].iter().any(|color| line.starts_with(&bg(*color)));
        assert!(starts_with_colour, "{context}: row {i} is not painted: {line:?}");
        assert_eq!(strip_ansi(line).width(), cols, "{context}: row {i} is not {cols} columns: {line:?}");
        assert_eq!(line.matches("\x1b[0m").count(), 1, "{context}: row {i} resets the background inside the line: {line:?}");
        assert!(line.ends_with("\x1b[0m"), "{context}: row {i}");
    }
}

#[test]
fn every_screen_paints_the_whole_pane_in_the_panel_colour_to_the_exact_size() {
    for (rows, cols) in [(20, 32), (1, 32), (2, 32), (3, 7), (40, 32)] {
        // まだ何も分からない画面
        let mut pending = View::default();
        assert_painted(&screen(&mut pending, rows, cols).raw, rows, cols, "pending");
        // 畳んだ画面
        let mut collapsed = running(View::default(), 1);
        collapsed.handle(Event::Sidebar(SidebarCmd::Collapse));
        assert_painted(&screen(&mut collapsed, rows, cols).raw, rows, cols, "collapsed");
        // 木（`+ New` は一番下）
        let mut tree = running(View::default(), 1);
        let shown = screen(&mut tree, rows, cols);
        assert_painted(&shown.raw, rows, cols, "tree");
        if rows > 1 {
            assert_eq!(shown.lines[rows - 1], "+ New");
        }
    }
    // 高さが分からない（0）ときは、描ける行だけを幅いっぱいに塗る
    let mut tree = running(View::default(), 1);
    let shown = screen(&mut tree, 0, 32);
    assert_painted(&shown.raw, shown.raw.len(), 32, "unknown height");
    assert!(shown.raw.len() > 1 && shown.lines.last().is_some_and(|line| line == "+ New"));
}

#[test]
fn the_active_tab_has_a_band_the_cursor_row_has_another_and_a_row_that_is_both_keeps_the_accent_bar() {
    let mut view = running(View::default(), 1);
    let shown = screen(&mut view, 20, 32);
    let row = |text: &str| shown.raw[shown.line_of(text)].clone();
    // アクティブなタブ t1 は帯と左端の棒。t2 はパネルの色のまま
    assert!(row("t1").starts_with(&bg(CURRENT)), "{:?}", row("t1"));
    assert!(row("t1").contains(&format!("{}\u{258c}", fg(FOAM))));
    assert!(row("t2").starts_with(&bg(PANEL)) && !row("t2").contains('\u{258c}'));
    assert!(shown.selected.is_empty(), "nothing has the cursor yet");

    // カーソルを t1 に置くと、帯はカーソルの色になるが、棒は残る
    for _ in 0..3 {
        view.handle(press('j'));
    }
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.selected.len(), 1, "{:?}", shown.lines);
    assert!(shown.lines[shown.selected[0]].contains("t1"), "{:?}", shown.lines);
    let cursor = &shown.raw[shown.selected[0]];
    assert!(cursor.starts_with(&bg(SELECTED)) && cursor.contains('\u{258c}'), "{cursor:?}");
    // 反転（`\x1b[7m`）は使わない
    assert!(shown.raw.iter().all(|line| !line.contains("\x1b[7m")));
}

#[test]
fn only_the_tab_the_user_is_on_has_the_band_and_the_bar_even_when_another_expanded_session_has_an_active_tab() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("other");
    view.handle(click(line, 0, 1000));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("remote"), "{:?}", shown.lines);
    let banded: Vec<&String> = shown.raw.iter().filter(|raw| raw.starts_with(&bg(CURRENT))).collect();
    assert_eq!(banded.len(), 1, "exactly one banded row: {:?}", shown.lines);
    assert!(strip_ansi(banded[0]).contains("t1"));
    assert_eq!(shown.raw.iter().filter(|raw| raw.contains('\u{258c}')).count(), 1, "and one accent bar");
    // 他のセッションのアクティブなタブ（`remote`）は、帯も棒もなく、アイコンだけ foam
    let remote = &shown.raw[shown.line_of("remote")];
    assert!(remote.starts_with(&bg(PANEL)) && !remote.contains('\u{258c}'), "{remote:?}");
    assert!(remote.contains(&format!("{}{TAB_ICON}", fg(FOAM))), "{remote:?}");
}

#[test]
fn repo_rows_and_tab_rows_carry_their_icons_followed_by_a_space() {
    let mut view = running(View::default(), 1);
    let places = [(1u64, "/r/proj"), (3, "/r/proj")].iter().map(|(id, repo)| (*id, zellij_workspaces::core::model::Place { repo: (*repo).into(), worktree: None })).collect();
    view.handle(Event::Ext(Incoming::Repos(zellij_workspaces::core::model::Repos { places, overrides: Default::default() })));
    let shown = screen(&mut view, 20, 32);
    let plain = |text: &str| strip_ansi(&shown.raw[shown.line_of(text)]);
    assert!(REPO_ICON.ends_with(' ') && TAB_ICON.ends_with(' '));
    assert!(plain("proj").contains(&format!("{REPO_ICON}proj")), "{:?}", plain("proj"));
    for tab in ["t1", "t3", "t2"] {
        assert!(plain(tab).contains(&format!("{TAB_ICON}{tab}")), "{:?}", plain(tab));
    }
}
