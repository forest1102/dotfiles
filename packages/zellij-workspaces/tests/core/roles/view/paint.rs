//! 色: ペイン全体の塗り、今のタブの帯と棒、カーソルの帯。文字の並びは `view.rs` が見る。

use zellij_plugin_kit::core::event::{Event, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette::{bg, fg, Rgb, CURRENT, FOAM, MUTED, PANEL, SELECTED};
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::{assert_painted, press};
use zellij_workspaces::core::model::{Place, Repos};
use zellij_workspaces::core::roles::view::{split_height, View, FOLD_OPEN};
use zellij_workspaces::core::Incoming;
use zellij_workspaces::presentation::roles::view::{CHILD_LAST, NO_AGENT};

use zellij_workspaces::core::agents::AgentState;
use zellij_plugin_kit::testing::left_click;

use crate::common::{agent, focus, running, screen, show, sidebar};

/// ペインの色（`PANEL`）と、その上の帯（今のタブ、カーソル）。描いた行は、どれかの色で塗り始める。
const PAINTED: &[Rgb] = &[PANEL, CURRENT, SELECTED];

#[test]
fn every_screen_paints_the_whole_pane_in_the_panel_colour_to_the_exact_size() {
    for (rows, cols) in [(20, 32), (1, 32), (2, 32), (3, 7), (40, 32)] {
        // まだ何も分からない画面
        let mut pending = View::default();
        assert_painted(&screen(&mut pending, rows, cols).raw, rows, cols, PAINTED, "pending");
        // 畳んだ画面
        let mut collapsed = running(View::default(), 1);
        collapsed.handle(Event::Sidebar(SidebarCmd::Collapse));
        assert_painted(&screen(&mut collapsed, rows, cols).raw, rows, cols, PAINTED, "collapsed");
        // 木と一覧と区切りの線
        let mut tree = running(View::default(), 1);
        let shown = screen(&mut tree, rows, cols);
        assert_painted(&shown.raw, rows, cols, PAINTED, "tree");
        // 木の領域の下は、区切りの線（3 行から）
        if let Some(split) = split_height(rows).filter(|split| split.separator) {
            assert!(shown.lines[split.tree].starts_with('─'), "{rows} rows: {:?}", shown.lines);
        }
    }
    // 高さが分からない（0）ときは、描ける行だけを幅いっぱいに塗る
    let mut tree = running(View::default(), 1);
    let shown = screen(&mut tree, 0, 32);
    assert_painted(&shown.raw, shown.raw.len(), 32, PAINTED, "unknown height");
    assert_eq!(shown.lines.len(), 5, "the tree's 3 rows, the line and the list: {:?}", shown.lines);
    assert_eq!(shown.line_of("(no agents)"), 4, "right after the tree and the line: {:?}", shown.lines);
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

    // フォーカスを借りていないときは、カーソルを動かしても帯は出ない
    for _ in 0..3 {
        view.handle(press('j'));
    }
    assert!(screen(&mut view, 20, 32).selected.is_empty(), "no cursor band without the borrowed focus");

    // フォーカスを借りると、カーソルは今のタブ t1 に置かれ、帯はカーソルの色になるが、棒は残る
    focus(&mut view);
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.selected.len(), 1, "{:?}", shown.lines);
    assert!(shown.lines[shown.selected[0]].contains("t1"), "{:?}", shown.lines);
    let cursor = &shown.raw[shown.selected[0]];
    assert!(cursor.starts_with(&bg(SELECTED)) && cursor.contains('\u{258c}'), "{cursor:?}");
    // 反転（`\x1b[7m`）は使わない
    assert!(shown.raw.iter().all(|line| !line.contains("\x1b[7m")));
}

#[test]
fn every_tab_row_starts_with_its_faint_state_mark_and_a_space_and_a_parent_ends_with_its_fold_marker_in_the_accent_colour() {
    let mut view = running(View::default(), 1);
    // タブ 1 は `/r/proj` のメインのチェックアウト（親）、タブ 2 はその linked worktree `/t/x`（子）、タブ 3 はリポジトリの外
    let places = [(1u64, Place { repo: "/r/proj".into(), worktree: None }), (2, Place { repo: "/r/proj".into(), worktree: Some("/t/x".into()) })];
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.into_iter().collect(), ..Default::default() })));
    let shown = screen(&mut view, 20, 32);
    let raw = |text: &str| shown.raw[shown.line_of(text)].clone();
    let plain = |text: &str| strip_ansi(&raw(text));
    // Claude のいないタブの印は薄い `·`。そのあとに空白 1 つで名前
    assert!(plain("t1").contains(&format!("{NO_AGENT} proj")), "{:?}", plain("t1"));
    assert!(plain("t2").contains(&format!("{CHILD_LAST}{NO_AGENT} x")), "{:?}", plain("t2"));
    assert!(plain("t3").contains(&format!("{NO_AGENT} t3")), "{:?}", plain("t3"));
    for tab in ["t1", "t2", "t3"] {
        assert!(raw(tab).contains(&format!("{}{NO_AGENT}", fg(MUTED))), "{tab}: {:?}", raw(tab));
    }
    // 畳む印は親の行の最後の桁で、アクセントの色
    assert!(plain("t1").ends_with(FOLD_OPEN), "{:?}", plain("t1"));
    assert!(raw("t1").contains(&format!("{}{FOLD_OPEN}", fg(FOAM))), "{:?}", raw("t1"));
    assert!(!plain("t2").contains(FOLD_OPEN) && !plain("t3").contains(FOLD_OPEN), "only the parent folds");
}

#[test]
fn a_list_of_agents_is_painted_to_the_exact_size_too_and_the_cursor_on_one_is_a_band_over_both_its_rows() {
    // 全角のタブ名（1 行目）と作業のタイトル（2 行目）
    let mut cjk = agent("main", 2, 7, AgentState::Working);
    (cjk.tab_name, cjk.title) = ("日本語のタブ".into(), "サイドバーを塗る".into());
    let agents = [cjk, agent("main", 3, 1, AgentState::Idle)];
    for (rows, cols) in [(20, 32), (1, 32), (3, 10), (40, 60)] {
        let mut view = sidebar();
        show(&mut view, &agents);
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "list");
        view.handle(Event::Sidebar(SidebarCmd::Collapse));
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "collapsed");
    }
    let mut view = sidebar();
    show(&mut view, &agents);
    // カーソルは反転ではなく、帯
    let line = screen(&mut view, 20, 32).line_of("サイドバーを塗る");
    view.handle(left_click(line, 1000));
    assert!(screen(&mut view, 20, 32).selected.is_empty(), "a click leaves no band while the focus is not borrowed");
    focus(&mut view);
    view.handle(left_click(line, 5000));
    let shown = screen(&mut view, 20, 32);
    // 2 行目を押しても、同じ Claude の 2 行に帯が出る
    assert_eq!(shown.selected, [line - 1, line], "{:?}", shown.lines);
    assert!(shown.lines[line - 1].contains("日本語のタブ"), "{:?}", shown.lines);
    assert!(shown.raw.iter().all(|line| !line.contains("\x1b[7m")));
}
