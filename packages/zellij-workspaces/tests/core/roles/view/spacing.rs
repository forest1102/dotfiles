//! 余白: 左端の 1 桁の余白と、グループの間の空行。描画とクリックの当たり判定が同じ桁・同じ行を使うこと。

use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::event::{Event, Mouse};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::press;
use zellij_workspaces::core::roles::view::{View, ARROW_COLS, PAD_COLS};
use zellij_workspaces::core::model::{Place, Repos};
use zellij_workspaces::core::{Ev, Fx, Incoming};
use zellij_workspaces::presentation::roles::view::{REPO_ICON, TAB_ICON, WORKTREE_ICON};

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

#[test]
fn every_row_starts_after_the_padding_and_the_name_of_a_group_starts_where_the_clicks_count_it() {
    let mut view = running(View::default(), 1);
    // 余白があるのは木の行と一覧の Claude の行（区切りの線は、余白なしで左端から。Claude の行は下の別のテストで見る）
    let shown = tree_screen(&mut view, 20, 32);
    // 矢印は余白の次の桁、名前はその `ARROW_COLS` 桁あと（クリックが名前として数え始める桁）
    let main = &shown.raw[shown.line_of("main")];
    assert_eq!(column_of(main, "\u{f078}"), PAD_COLS);
    assert_eq!(column_of(main, "main"), PAD_COLS + ARROW_COLS);
    // タブは、字下げの前に余白がある（今のタブでは、その余白の桁が棒になる）
    let tab = &shown.raw[shown.line_of("t2")];
    assert_eq!(column_of(tab, "\u{e725}"), PAD_COLS + 2, "{tab:?}");
    // ヒント以外の文字の行は、どれも余白で始まる
    for (line, raw) in shown.lines.iter().zip(&shown.raw) {
        if !line.is_empty() {
            assert!(strip_ansi(raw).chars().take(PAD_COLS).all(|c| c == ' ' || c == '\u{258c}'), "{raw:?}");
        }
    }
}

#[test]
fn the_padding_of_a_group_row_counts_as_its_arrow_and_only_the_name_adds_a_tab() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("main");
    // 余白（列 0）は、矢印と同じ開閉
    let adds_tab = |effects: Vec<Fx>| effects.iter().any(|fx| matches!(fx, Fx::NewTab { .. }));
    assert!(!adds_tab(view.handle(click(line, 0, 1000))));
    assert!(!screen(&mut view, 20, 32).shows("t1"), "the click on the padding folded the group");
    // 矢印とそのあとの空白（列 1 と 2）も開閉
    view.handle(click(line, PAD_COLS, 5000));
    assert!(screen(&mut view, 20, 32).shows("t1"), "the arrow opens it again");
    view.handle(click(line, PAD_COLS + ARROW_COLS - 1, 9000));
    assert!(!screen(&mut view, 20, 32).shows("t1"), "the blank after the arrow folds it too");
    // 名前の最初の桁と最後の桁はタブの追加、そのすぐ右は開閉
    let first = PAD_COLS + ARROW_COLS;
    assert!(adds_tab(view.handle(click(line, first, 20000))));
    assert!(adds_tab(view.handle(click(line, first + "main".width() - 1, 30000))));
    assert!(!adds_tab(view.handle(click(line, first + "main".width(), 40000))));
}

#[test]
fn groups_are_told_apart_by_a_blank_row_that_cannot_be_selected_or_clicked() {
    let mut view = running(View::default(), 1);
    let shown = screen(&mut view, 20, 32);
    let main = shown.line_of("main");
    let other = shown.line_of("other");
    let gap = other - 1;
    assert!(gap > main && shown.lines[gap].is_empty(), "a blank row between the groups: {:?}", shown.lines);
    // その行は、パネルの色のまま（文字がない）
    assert_eq!(strip_ansi(&shown.raw[gap]).trim(), "");

    // 空行を押しても何も起きず、選択も動かない
    for col in [0, PAD_COLS, 5, 31] {
        assert!(view.handle(click(gap, col, 1000 + col as u64 * 1000)).is_empty());
    }
    assert!(screen(&mut view, 20, 32).selected.is_empty(), "the click did not select anything");
    assert!(view.handle(Event::Mouse(Mouse::RightClick { line: gap })).is_empty(), "and it has no menu");

    // キーボードの移動は、空行に止まらない
    crate::common::focus_top(&mut view);
    let mut visited = Vec::new();
    for _ in 0..8 {
        view.handle(press('j'));
        let now = screen(&mut view, 20, 32);
        visited.extend(now.selected_line().map(str::to_string));
        assert!(now.selected.iter().all(|line| *line != gap), "the cursor stopped on the gap: {:?}", now.lines);
    }
    assert!(visited.iter().any(|line| line.contains("main")) && visited.iter().any(|line| line.contains("other")), "{visited:?}");
    for _ in 0..8 {
        view.handle(press('k'));
        assert!(screen(&mut view, 20, 32).selected.iter().all(|line| *line != gap));
    }
}

#[test]
fn every_row_of_the_agent_list_starts_after_the_padding_in_the_raw_drawing_and_the_separator_does_not() {
    // `common::screen` は先頭の余白を落とすので、余白は、落とさない kit の `screen` の描画で確かめる
    let raw = |view: &mut View| zellij_plugin_kit::testing::screen(view, 20, 40);
    let mut view = sidebar();
    let shown = raw(&mut view);
    assert_eq!(column_of(&shown.raw[shown.line_of("(no agents)")], "(no agents)"), PAD_COLS, "the empty list");

    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("other", 5, 1, AgentState::Idle)]);
    let shown = raw(&mut view);
    for (glyph, place) in [("●", "proj7"), ("○", "proj1")] {
        let line = &shown.raw[shown.line_of(place)];
        assert_eq!(column_of(line, glyph), PAD_COLS, "{place}: the state mark comes after the padding: {line:?}");
        assert!(strip_ansi(line).starts_with(&" ".repeat(PAD_COLS)), "{place}: {line:?}");
    }
    let separator = shown.line_of("───");
    assert_eq!(column_of(&shown.raw[separator], "─"), 0, "the line between the areas is not padded");

    failed(&mut view, "exit 1: down");
    let shown = raw(&mut view);
    assert_eq!(column_of(&shown.raw[shown.line_of("exit 1: down")], "zellij list-panes"), PAD_COLS, "the hint row");
}

#[test]
fn a_worktree_row_is_indented_one_step_under_its_repository_and_its_tabs_one_step_further() {
    let mut view = running(View::default(), 1);
    let places = [(1u64, Place { repo: "/r/a".into(), worktree: None }), (2, Place { repo: "/r/a".into(), worktree: Some("/t/x".into()) })];
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.into_iter().collect() })));
    let shown = screen(&mut view, 20, 32);
    // 一段は 2 桁。リポジトリは今のグループの一段下、worktree はその次の段（メインのタブと同じ段）、worktree のタブはもう一段下
    let repo = column_of(&shown.raw[shown.line_of("  a")], REPO_ICON);
    assert_eq!(repo, PAD_COLS + 2);
    assert_eq!(column_of(&shown.raw[shown.line_of("t1")], TAB_ICON), repo + 2);
    assert_eq!(column_of(&shown.raw[shown.line_of("⎇ x")], WORKTREE_ICON), repo + 2);
    assert_eq!(column_of(&shown.raw[shown.line_of("t2")], TAB_ICON), repo + 4);
}
