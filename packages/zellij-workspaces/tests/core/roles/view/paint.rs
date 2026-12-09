//! 色: ペイン全体の塗り、今のタブの帯と棒、カーソルの帯。文字の並びは `view.rs` が見る。

use zellij_plugin_kit::core::event::{Event, Mouse, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette::{bg, fg, Rgb, CURRENT, FOAM, PANEL, SELECTED};
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::{assert_painted, press};
use zellij_workspaces::core::roles::view::{split_height, View};
use zellij_workspaces::core::Incoming;
use zellij_workspaces::presentation::roles::view::{REPO_ICON, TAB_ICON};

use zellij_workspaces::core::agents::AgentState;
use zellij_plugin_kit::testing::left_click;

use crate::common::{agent, focus, running, screen, sessions, show, sidebar};

fn click(line: usize, col: usize, at_ms: u64) -> zellij_workspaces::core::Ev {
    Event::Mouse(Mouse::LeftClick { line, col, at_ms })
}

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
        // 木と一覧と区切りの線（`+ New` は木の領域の一番下）
        let mut tree = running(View::default(), 1);
        let shown = screen(&mut tree, rows, cols);
        assert_painted(&shown.raw, rows, cols, PAINTED, "tree");
        // `+ New` は木の領域の一番下の行
        let tree_rows = split_height(rows).map_or(0, |split| split.tree);
        assert_eq!(shown.line_of("+ New"), tree_rows - 1, "{rows} rows: {:?}", shown.lines);
    }
    // 高さが分からない（0）ときは、描ける行だけを幅いっぱいに塗る
    let mut tree = running(View::default(), 1);
    let shown = screen(&mut tree, 0, 32);
    assert_painted(&shown.raw, shown.raw.len(), 32, PAINTED, "unknown height");
    assert!(shown.raw.len() > 1 && shown.line_of("+ New") == 7, "right after the tree's 7 rows: {:?}", shown.lines);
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
    let places = [(1u64, "/r/proj"), (3, "/r/proj")]
        .iter()
        .map(|(id, repo)| (*id, zellij_workspaces::core::model::Place { repo: (*repo).into(), worktree: None }))
        .collect();
    view.handle(Event::Ext(Incoming::Repos(zellij_workspaces::core::model::Repos { places })));
    let shown = screen(&mut view, 20, 32);
    let plain = |text: &str| strip_ansi(&shown.raw[shown.line_of(text)]);
    assert!(REPO_ICON.ends_with(' ') && TAB_ICON.ends_with(' '));
    assert!(plain("proj").contains(&format!("{REPO_ICON}proj")), "{:?}", plain("proj"));
    for tab in ["t1", "t3", "t2"] {
        assert!(plain(tab).contains(&format!("{TAB_ICON}{tab}")), "{:?}", plain(tab));
    }
}

/// 今のセッション、`other`、全角の名前のセッション（一覧の問い合わせは、生きているセッションにだけ行く）。
fn wide_sessions() -> zellij_workspaces::core::Ev {
    sessions(&[("main", true), ("other", false), ("日本語のセッション", false)], &[])
}

#[test]
fn a_list_of_agents_is_painted_to_the_exact_size_too_and_the_cursor_on_one_is_a_band() {
    let mut cjk = agent("日本語のセッション", 2, 7, AgentState::Working);
    cjk.title = "サイドバーを塗る".into();
    let agents = [cjk, agent("other", 5, 1, AgentState::Idle)];
    for (rows, cols) in [(20, 32), (1, 32), (3, 10), (40, 60)] {
        let mut view = sidebar();
        view.handle(wide_sessions());
        show(&mut view, &agents);
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "list");
        view.handle(Event::Sidebar(SidebarCmd::Collapse));
        assert_painted(&screen(&mut view, rows, cols).raw, rows, cols, PAINTED, "collapsed");
    }
    let mut view = sidebar();
    view.handle(wide_sessions());
    show(&mut view, &agents);
    // カーソルは反転ではなく、帯
    let line = screen(&mut view, 20, 32).line_of("サイドバーを塗る");
    view.handle(left_click(line, 1000));
    assert!(screen(&mut view, 20, 32).selected.is_empty(), "a click leaves no band while the focus is not borrowed");
    focus(&mut view);
    view.handle(left_click(line, 5000));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.selected, [line], "{:?}", shown.lines);
    assert!(shown.raw.iter().all(|line| !line.contains("\x1b[7m")));
}
