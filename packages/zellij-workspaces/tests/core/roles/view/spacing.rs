//! 余白: 左端の 1 桁の余白と字下げ。描画とクリックの当たり判定が同じ桁・同じ行を使うこと。

use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::event::{Event, Mouse};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_workspaces::core::model::{Branch, Place, Repos};
use zellij_workspaces::core::roles::view::{on_fold, View, FOLD_CLOSED, FOLD_COLS, FOLD_OPEN, PAD_COLS};
use zellij_workspaces::core::{Ev, Fx, Incoming};
use zellij_workspaces::presentation::roles::view::{CHILD_LAST, CHILD_MID, NO_AGENT};

use crate::common::{agent, failed, running, screen, show, sidebar, tree_screen};
use zellij_workspaces::core::agents::AgentState;

fn click(line: usize, col: usize, at_ms: u64) -> Ev {
    Event::Mouse(Mouse::LeftClick { line, col, at_ms })
}

/// 描かれた行で、`text` が始まる桁。
fn column_of(raw: &str, text: &str) -> usize {
    let plain = strip_ansi(raw);
    let at = plain.find(text).unwrap_or_else(|| panic!("{text:?} is not in {plain:?}"));
    plain[..at].width()
}

/// タブ 1 は `/r/proj` のメインのチェックアウト（親）、タブ 2 はその linked worktree `/t/x`（子）、タブ 3 はリポジトリの外。
fn with_repo() -> View {
    let mut view = running(View::default(), 1);
    let places = [(1u64, Place { repo: "/r/proj".into(), worktree: None }), (2, Place { repo: "/r/proj".into(), worktree: Some("/t/x".into()) })];
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.into_iter().collect(), ..Default::default() })));
    view
}

#[test]
fn every_row_starts_after_the_padding_and_the_fold_marker_sits_on_the_last_column_where_the_clicks_count_it() {
    let mut view = with_repo();
    let cols = 32;
    // 余白があるのは木の行と一覧の Claude の行（区切りの線は、余白なしで左端から。Claude の行は下の別のテストで見る）
    let shown = tree_screen(&mut view, 20, cols);
    // 親の行は、余白のすぐ右に状態の印、最後の桁に畳む印（クリックが畳む印として数えるのは、最後の `FOLD_COLS` 桁）
    let parent = &shown.raw[shown.line_of("t1")];
    assert_eq!(column_of(parent, NO_AGENT), PAD_COLS, "{parent:?}");
    assert_eq!(column_of(parent, FOLD_OPEN), cols - 1, "{parent:?}");
    assert!(on_fold(column_of(parent, FOLD_OPEN), cols));
    // 子の行は、余白のすぐ右に枝、そのあとに状態の印
    let child = &shown.raw[shown.line_of("t2")];
    assert_eq!(column_of(child, CHILD_LAST), PAD_COLS, "{child:?}");
    assert_eq!(column_of(child, NO_AGENT), PAD_COLS + CHILD_LAST.width(), "{child:?}");
    // ヒント以外の文字の行は、どれも余白で始まる（今のタブでは、その余白の桁が棒になる）
    for (line, raw) in shown.lines.iter().zip(&shown.raw) {
        if !line.is_empty() {
            assert!(strip_ansi(raw).chars().take(PAD_COLS).all(|c| c == ' ' || c == '\u{258c}'), "{raw:?}");
        }
    }
}

#[test]
fn only_the_last_fold_cols_of_a_parent_row_fold_it_and_the_padding_and_the_name_do_not() {
    let mut view = with_repo();
    let cols = 32;
    let line = screen(&mut view, 20, cols).line_of("t1");
    let folded = |view: &mut View| screen(view, 20, cols).shows(FOLD_CLOSED);
    // 畳む印の上の 2 桁は開閉で、タブへは移らない
    let moves = |effects: Vec<Fx>| effects.iter().any(|fx| matches!(fx, Fx::FocusTab { .. } | Fx::NewTab { .. }));
    assert!(!moves(view.handle(click(line, cols - 1, 1000))));
    assert!(folded(&mut view), "the marker folds");
    assert!(!moves(view.handle(click(line, cols - FOLD_COLS, 1100))));
    assert!(!folded(&mut view), "the blank before the marker opens it again");
    // その左（名前と余白）は、開閉しない（選ぶだけ。間を空けて押すので、ダブルクリックにもならない）
    let name = PAD_COLS + NO_AGENT.width() + 1;
    for (i, col) in [cols - FOLD_COLS - 1, name, 0].into_iter().enumerate() {
        assert!(!moves(view.handle(click(line, col, 20000 + i as u64 * 10000))), "column {col}");
        assert!(!folded(&mut view), "column {col} is not the marker");
    }
}

#[test]
fn every_row_of_the_agent_list_starts_after_the_padding_in_the_raw_drawing_and_the_separator_does_not() {
    // `common::screen` は先頭の余白を落とすので、余白は、落とさない kit の `screen` の描画で確かめる
    let raw = |view: &mut View| zellij_plugin_kit::testing::screen(view, 20, 40);
    let mut view = sidebar();
    let shown = raw(&mut view);
    assert_eq!(column_of(&shown.raw[shown.line_of("(no agents)")], "(no agents)"), PAD_COLS, "the empty list");

    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 3, 1, AgentState::Idle)]);
    let shown = raw(&mut view);
    for (glyph, place) in [("●", "proj7"), ("○", "proj1")] {
        let at = shown.line_of(place);
        let line = &shown.raw[at];
        assert_eq!(column_of(line, glyph), PAD_COLS, "{place}: the state mark comes after the padding: {line:?}");
        assert!(strip_ansi(line).starts_with(&" ".repeat(PAD_COLS)), "{place}: {line:?}");
        // 2 行目（エージェントの行）は、印の右（場所の頭）にそろう
        let second = &shown.raw[at + 1];
        assert_eq!(column_of(second, "claude"), PAD_COLS + glyph.width() + 1, "{place}: {second:?}");
    }
    let separator = shown.line_of("───");
    assert_eq!(column_of(&shown.raw[separator], "─"), 0, "the line between the areas is not padded");

    failed(&mut view, "exit 1: down");
    let shown = raw(&mut view);
    assert_eq!(column_of(&shown.raw[shown.line_of("exit 1: down")], "zellij list-panes"), PAD_COLS, "the hint row");
}

#[test]
fn a_child_hangs_on_a_branch_right_of_its_parent_and_the_branch_row_of_a_parent_lines_up_with_its_name() {
    let mut view = running(View::default(), 1);
    let places = [(1u64, Place { repo: "/r/a".into(), worktree: None }), (2, Place { repo: "/r/a".into(), worktree: Some("/t/x".into()) }), (3, Place { repo: "/r/a".into(), worktree: Some("/t/y".into()) })];
    let branches = [("/r/a".into(), Branch { name: "main".into(), ahead: 0, behind: 0 })].into();
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.into_iter().collect(), branches })));
    let shown = screen(&mut view, 20, 32);
    // 親の印は余白のすぐ右、子の印は枝（`├─` / `└─`）の右
    let parent = column_of(&shown.raw[shown.line_of("t1")], NO_AGENT);
    assert_eq!(parent, PAD_COLS);
    let (mid, last) = (&shown.raw[shown.line_of("t2")], &shown.raw[shown.line_of("t3")]);
    assert_eq!((column_of(mid, CHILD_MID), column_of(last, CHILD_LAST)), (PAD_COLS, PAD_COLS));
    assert_eq!(column_of(mid, NO_AGENT), parent + CHILD_MID.width(), "{mid:?}");
    assert_eq!(column_of(last, NO_AGENT), parent + CHILD_LAST.width(), "{last:?}");
    // 親のブランチの行は、親の名前の頭にそろう
    let name = column_of(&shown.raw[shown.line_of("t1")], "a");
    assert_eq!(column_of(&shown.raw[shown.line_of("t1") + 1], "main"), name);
}
