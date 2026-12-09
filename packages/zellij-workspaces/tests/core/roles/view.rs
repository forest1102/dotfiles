mod agents;
mod list_machine;
mod machine;
mod paint;
mod spacing;
mod survey;

use std::collections::BTreeMap;

use crate::common::{arrange, clock, focus, focus_top, fold_other, is_ask, running, screen, session_update, sessions, standard_sessions, tree_screen, URL};
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::PaneRef;
use zellij_plugin_kit::core::popup::{Kind, MenuResult, MenuSpec, Out, PopupState};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{
    assert_effects, choose, left_click, opened_menu, panes, place, plugin, press, right_click, tab, tabs, terminal,
};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Fold, Folds, Group, Place, Repos, SavedFolds, SavedSidebar, SessionTab};
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::Popup;
use zellij_workspaces::core::worktree::Job;
use zellij_workspaces::core::{pipes, Ev, Fx, Incoming, Outgoing};

/// 開き具合を配る・保存する効果を除いた、実際の操作。
fn acts(effects: Vec<Fx>) -> Vec<Fx> {
    effects
        .into_iter()
        .filter(|fx| !matches!(fx, Fx::Ext(Outgoing::Push { name: pipes::FOLDS, .. } | Outgoing::SetFold { .. } | Outgoing::RefreshSessions)))
        .collect()
}

fn refresh() -> Fx {
    Fx::Ext(Outgoing::RefreshSessions)
}

/// 自分の操作で開き具合を変えたとして保存を頼まれた、（group、開いたか）。
fn saved(effects: &[Fx]) -> Vec<(String, Fold)> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::SetFold { name, fold }) => Some((name.clone(), *fold)),
            _ => None,
        })
        .collect()
}

fn fold(name: &str, open: bool) -> (String, Fold) {
    (name.to_string(), if open { Fold::Open } else { Fold::Closed })
}

fn names(list: &[&str]) -> std::collections::BTreeSet<String> {
    list.iter().map(|n| n.to_string()).collect()
}

fn repos(list: &[(u64, &str)]) -> Ev {
    let place = |repo: &str| zellij_workspaces::core::model::Place { repo: repo.into(), worktree: None };
    Event::Ext(Incoming::Repos(Repos { places: list.iter().map(|(id, repo)| (*id, place(repo))).collect() }))
}

fn badges(source: &str, tabs: &[(u64, &str)]) -> Ev {
    Event::Ext(Incoming::Badges(Badges {
        source: source.into(),
        tabs: tabs.iter().map(|(id, glyph)| (*id, glyph.to_string())).collect::<BTreeMap<_, _>>(),
        bar: String::new(),
    }))
}

fn with_other_expanded(view: &mut View) {
    let line = screen(view, 20, 32).line_of("▶ other");
    assert!(acts(view.handle(left_click(line, 1000))).is_empty());
}

fn menu_at(view: &mut View, text: &str) -> MenuSpec {
    let line = screen(view, 20, 32).line_of(text);
    opened_menu(&view.handle(right_click(line))).unwrap_or_else(|| panic!("no menu on {text:?}"))
}

fn pick(view: &mut View, text: &str, label: &str, input: Option<&str>) -> Vec<Fx> {
    let result = choose(&menu_at(view, text), label, input).unwrap_or_else(|| panic!("no such item: {label}"));
    view.handle(Event::MenuResult(result))
}

fn labels(spec: &MenuSpec) -> Vec<&str> {
    spec.items.iter().map(|item| item.label.as_str()).collect()
}

fn key(key: Key) -> Ev {
    Event::Key(key)
}

/// Claude の一覧の問い合わせを除いた効果（タイマーの鎖と走査の見方は、一覧の問い合わせから切り離す）。
fn without_asks(effects: Vec<Fx>) -> Vec<Fx> {
    effects.into_iter().filter(|fx| !is_ask(fx)).collect()
}

#[test]
fn the_view_scans_the_sessions_on_start_on_a_timer_in_the_active_tab_and_when_its_tab_comes_to_the_front() {
    let mut view = View::default();
    // 一覧の問い合わせも同じタイマーに乗る（`agents.rs` が見る）。ここは走査だけ
    assert_eq!(without_asks(view.handle(Event::Granted)), [Fx::SetSelectable(false), refresh(), Fx::SetTimeout(TICK_SECS)]);

    let mut background = View::default();
    arrange(&mut background, 2);
    assert_eq!(without_asks(background.handle(Event::Timer)), [Fx::SetTimeout(TICK_SECS)], "not in the background");
    assert_eq!(without_asks(background.handle(Event::Tabs(tabs(1)))), [refresh()], "it scans at once when its tab comes to the front");
    // 走査は前の走査から 5 秒以上たってから
    clock(&mut background, 5_000);
    assert_eq!(without_asks(background.handle(Event::Timer)), [refresh(), Fx::SetTimeout(TICK_SECS)]);
    assert!(background.handle(Event::Tabs(tabs(1))).is_empty(), "and not again while it stays there");
}

#[test]
fn a_session_update_before_the_first_scan_is_kept_but_not_drawn_and_after_the_scan_it_is_ignored() {
    let mut view = View::default();
    arrange(&mut view, 1);
    fold_other(&mut view);
    // サーバーが持つ古い一覧かもしれない
    view.handle(session_update(&[("main", true), ("stale", false)], &[("stale", &[(1, "x")])]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty));
    view.take_dirty();
    view.handle(standard_sessions());
    assert!(view.take_dirty());
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▶ other") && !shown.shows("stale"), "the scan replaced it: {:?}", shown.lines);

    // 最初の走査のあとは、`SessionUpdate` は使わない（自分の走査と、他の view が配る一覧のほうが新しい）
    let before = shown.lines;
    view.take_dirty();
    for update in [
        session_update(&[("main", true), ("other", false), ("fresh", false)], &[]),
        session_update(&[("main", true)], &[]),
        standard_sessions_echo(),
    ] {
        assert!(view.handle(update).is_empty());
        assert!(!view.take_dirty());
        assert_eq!(screen(&mut view, 20, 32).lines, before);
    }
}

#[test]
fn the_tree_is_drawn_only_when_the_scan_the_tabs_and_a_current_group_are_all_there() {
    let drawn = |view: &mut View| screen(view, 20, 32).lines.iter().any(|l| !l.is_empty());
    let mut view = View::default();
    view.handle(Event::Granted);
    view.handle(standard_sessions());
    assert!(!drawn(&mut view), "the scan came before the tabs");
    assert!(acts(view.handle(left_click(1, 1000))).is_empty());
    view.handle(Event::Tabs(tabs(1)));
    assert!(drawn(&mut view), "the scan and the tabs are there");

    // 作ったばかりのセッションは走査にない。名前が分かる（`Mode`）まで描かない
    let mut view = View::default();
    view.handle(Event::Granted);
    view.handle(Event::Tabs(tabs(1)));
    view.handle(sessions(&[("other", false)], &[("other", &[(9, "remote")])]));
    assert!(!drawn(&mut view));
    view.take_dirty();
    view.handle(Event::Mode { session: Some("fresh".into()), keymap: Default::default() });
    assert!(view.take_dirty());
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..3], ["Groups", "▼ fresh", "  ◆ t1"], "{:?}", shown.lines);
    // 名前が変わったら、補い直す
    view.handle(Event::Mode { session: Some("renamed".into()), keymap: Default::default() });
    assert!(screen(&mut view, 20, 32).shows("▼ renamed"));
}

#[test]
fn a_failed_scan_starts_the_tree_from_the_last_update_and_waits_when_there_is_none() {
    let mut view = View::default();
    view.handle(Event::Tabs(tabs(1)));
    fold_other(&mut view);
    assert!(view.handle(Event::Ext(Incoming::SessionScanFailed)).is_empty());
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "nothing to draw from");
    view.handle(session_update(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "an update alone is not enough");
    view.handle(Event::Ext(Incoming::SessionScanFailed));
    assert!(screen(&mut view, 20, 32).shows("▶ other"), "the failure lets the last update stand in");
}

#[test]
fn after_a_tab_was_added_to_another_group_the_sessions_are_scanned_again_a_little_later_and_the_timer_chain_stays_single() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, NAME_COL, 1000));
    let done = Event::CmdDone { cmd: Cmd::NewTabIn { session: "other".into() }, result: Ok("5\n".into()) };
    clock(&mut view, 1000);
    let effects = view.handle(done.clone());
    assert_eq!(effects.iter().filter(|fx| **fx == refresh()).count(), 1, "an immediate scan");
    assert_eq!(effects.iter().filter(|fx| **fx == Fx::SetTimeout(1.5)).count(), 1, "and one more a little later");
    // 周期のタイマー（起動のときの）が、追加の予定（2500 ミリ秒）より先に鳴っても、追加の分にはならない（前の走査から 5 秒たっていないので走査しない）
    clock(&mut view, 2400);
    assert_eq!(without_asks(view.handle(Event::Timer)), [Fx::SetTimeout(TICK_SECS)], "a periodic tick before the extra one");
    clock(&mut view, 2500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the extra scan, without re-arming");
    // 周期のタイマーは、前の走査から 5 秒たっていれば走査する
    clock(&mut view, 8000);
    assert_eq!(without_asks(view.handle(Event::Timer)), [refresh(), Fx::SetTimeout(TICK_SECS)], "the periodic chain goes on");
    // 2 回続けて足しても、追加の分は足した数だけ
    clock(&mut view, 10000);
    view.handle(done.clone());
    view.handle(done);
    let timers: Vec<Vec<Fx>> = [11500, 11500, 13500, 15500]
        .into_iter()
        .map(|ms| {
            clock(&mut view, ms);
            view.handle(Event::Timer)
        })
        .collect();
    let rearmed = timers.iter().filter(|fx| fx.contains(&Fx::SetTimeout(TICK_SECS))).count();
    assert_eq!(rearmed, 2, "of four timers, two were the extra ones: {timers:?}");
}

#[test]
fn a_list_without_the_current_session_keeps_the_current_group_so_its_tabs_never_vanish() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Mode { session: Some("main".into()), keymap: Default::default() });
    // 作ったばかりのセッションは、走査が読むメタデータにまだない
    view.handle(sessions(&[("other", false)], &[("other", &[(9, "remote")])]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..7], ["Groups", "▼ main", "  ◆ t1", "  ◇ t2", "  ◇ t3", "", "▶ other"], "{:?}", shown.lines);
    view.handle(session_update(&[], &[]));
    assert!(screen(&mut view, 20, 32).shows("◆ t1"), "also for an update with nothing in it");

    // 名前が分からなくても、前の一覧にあった今のセッションで補う
    let mut view = running(View::default(), 1);
    view.handle(sessions(&[("other", false)], &[]));
    assert!(screen(&mut view, 20, 32).shows("▼ main"));
}

#[test]
fn renaming_the_current_session_opens_the_new_name_by_default() {
    let mut view = running(View::default(), 1);
    let mut effects = view.handle(Event::Mode { session: Some("home".into()), keymap: Default::default() });
    effects.extend(view.handle(sessions(&[("home", true), ("other", false)], &[("other", &[(9, "remote")])])));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..3], ["Groups", "▼ home", "  ◆ t1"], "{:?}", shown.lines);
}

#[test]
fn nothing_is_drawn_until_the_sessions_are_known_and_then_the_whole_tree_appears_at_once() {
    let mut view = View::default();
    arrange(&mut view, 1);
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "no tab rows, no `(no tabs)`, no `+ New`");
    view.handle(Event::Tabs(tabs(2)));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "a tab update alone draws nothing");

    // 何も描いていないので、押しても動いても何も起きない
    for event in [left_click(0, 1000), left_click(19, 1100), right_click(1), Event::Mouse(Mouse::ScrollDown), key(Key::Enter), press('j'), press('m')] {
        assert!(acts(view.handle(event.clone())).is_empty(), "{event:?}");
    }
    assert!(view.handle(Event::Sidebar(SidebarCmd::NewGroup)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None);

    view.take_dirty();
    view.handle(standard_sessions());
    assert!(view.take_dirty());
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..7], ["Groups", "▼ main", "  ◇ t1", "  ◆ t2", "  ◇ t3", "", "▼ other"], "every group is open until it is folded");
    assert_eq!(tree_screen(&mut view, 20, 32).lines[19], "+ New");
}

#[test]
fn the_same_sessions_again_do_not_ask_for_a_redraw_and_a_change_does() {
    let mut view = running(View::default(), 1);
    view.take_dirty();
    view.handle(standard_sessions());
    assert!(!view.take_dirty());
    view.handle(sessions(&[("main", true), ("other", false)], &[("other", &[(9, "renamed")])]));
    assert!(view.take_dirty(), "the tabs of another session changed");
    view.handle(sessions(&[("main", true), ("other", false), ("new", false)], &[]));
    assert!(view.take_dirty(), "a group appeared");
}

#[test]
fn a_failed_command_shows_the_reason_and_the_next_key_clears_it() {
    let mut view = running(View::default(), 1);
    view.handle(Event::CmdDone { cmd: Cmd::NewTabIn { session: "other".into() }, result: Err("exit 1: zellij is gone".into()) });
    assert!(screen(&mut view, 20, 60).shows("exit 1: zellij is gone"));
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 60).shows("zellij is gone"));
}

#[test]
fn the_tree_lists_the_groups_with_the_current_one_open_and_the_active_tab_marked() {
    let view = &mut running(View::default(), 1);
    let shown = tree_screen(view, 20, 32);
    assert_eq!(shown.lines[..7], ["Groups", "▼ main", "  ◆ t1", "  ◇ t2", "  ◇ t3", "", "▶ other"]);
    assert_eq!(shown.lines.len(), 20);
    assert!(shown.lines[7..19].iter().all(String::is_empty), "the rows between the tree and `+ New` are blank");
    assert_eq!(shown.lines[19], "+ New", "`+ New` is pinned to the bottom row");
}

#[test]
fn tabs_are_grouped_under_their_repository_and_loose_tabs_go_under_other() {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    view.handle(repos(&[(1, "/r/a"), (3, "/r/a")]));
    let shown = screen(&mut view, 20, 32);
    // 一覧が空でも、今のセッション（`Mode` の名前）は補われる
    assert_eq!(shown.lines[..7], ["Groups", "▼ main", "  a", "    ◆ t1", "    ◇ t3", "  other", "    ◇ t2"]);
}

#[test]
fn repositories_with_the_same_name_are_told_apart_by_their_parent_directory() {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    view.handle(repos(&[(1, "/x/app"), (2, "/y/app")]));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("app (x)") && shown.shows("app (y)"));
}

#[test]
fn marks_sent_by_other_programs_are_shown_after_the_tab_name_in_the_order_of_their_names_and_clear_when_a_source_sends_nothing() {
    let mut view = running(View::default(), 1);
    view.handle(badges("b", &[(2, "+")]));
    view.handle(badges("a", &[(2, "●"), (99, "?")]));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.line("t2").ends_with("●+") && !shown.shows("?"), "{:?}", shown.lines);
    assert!(!shown.line("t1").contains('●'));

    view.handle(badges("a", &[]));
    assert!(screen(&mut view, 20, 32).line("t2").ends_with("+"));
    view.handle(badges("b", &[]));
    assert_eq!(screen(&mut view, 20, 32).line("t2"), "  ◇ t2");
}

#[test]
fn an_empty_session_list_without_a_current_session_draws_nothing() {
    let mut view = View::default();
    view.handle(Event::Tabs(tabs(1)));
    view.handle(sessions(&[], &[]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty));
}

#[test]
fn clicking_a_group_expands_it_and_shows_its_tabs_and_clicking_again_folds_it() {
    let mut view = running(View::default(), 1);
    with_other_expanded(&mut view);
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ other") && shown.line("remote").contains('◆'));

    let line = shown.line_of("▼ other");
    assert!(acts(view.handle(left_click(line, 5000))).is_empty());
    let folded = screen(&mut view, 20, 32);
    assert!(folded.shows("▶ other") && !folded.shows("remote"));
}

#[test]
fn double_clicking_a_group_switches_to_it_without_leaving_it_expanded() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(left_click(line, 1000));
    assert_eq!(acts(view.handle(left_click(line, 1100))), [Fx::SwitchSession { name: "other".into() }]);
    assert!(screen(&mut view, 20, 32).shows("▶ other"));
}

#[test]
fn a_click_selects_a_tab_and_a_double_click_goes_to_it_and_to_a_tab_of_another_session() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(left_click(line, 1000)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the band is only for the time the focus is borrowed");
    assert_eq!(view.handle(left_click(line, 1100)), [Fx::FocusTab { position: 1 }]);
    assert!(view.handle(left_click(line, 1100 + 401)).is_empty(), "a click after the double-click time is a first click");

    with_other_expanded(&mut view);
    let remote = screen(&mut view, 20, 32).line_of("remote");
    view.handle(left_click(remote, 9000));
    assert_eq!(view.handle(left_click(remote, 9100)), [Fx::SwitchSessionTab { name: "other".into(), position: 0 }]);
}

#[test]
fn rows_that_are_not_selectable_ignore_clicks_and_scrolling_moves_between_the_selectable_ones() {
    let mut view = running(View::default(), 1);
    view.handle(repos(&[(1, "/r/a"), (3, "/r/a")]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..9], ["Groups", "▼ main", "  a", "    ◆ t1", "    ◇ t3", "  other", "    ◇ t2", "", "▶ other"]);
    assert!(view.handle(left_click(shown.line_of("  other"), 1000)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the `other` heading cannot be selected");

    // 選択の帯が出るのは、フォーカスを借りているあいだ（借りた直後は今のタブの行）
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("    ◆ t1"));
    for _ in 0..4 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("Groups"));
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▼ main"), "the current group can be selected too");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  a"), "so can the repository row");
    for _ in 0..3 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("    ◇ t2"), "the `other` heading is skipped");
    for _ in 0..5 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("Groups"));
}

/// リポジトリとリンクした worktree を、タブ id ごとに知らせる。`worktree` が `None` ならメインのチェックアウト。
fn places(list: &[(u64, &str, Option<&str>)]) -> Ev {
    let place = |repo: &str, worktree: Option<&str>| zellij_workspaces::core::model::Place { repo: repo.into(), worktree: worktree.map(Into::into) };
    Event::Ext(Incoming::Repos(Repos { places: list.iter().map(|(id, repo, worktree)| (*id, place(repo, *worktree))).collect() }))
}

#[test]
fn a_worktree_tab_is_drawn_under_its_worktree_row() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    let shown = screen(&mut view, 20, 32);
    // メインのタブはリポジトリの直下、worktree のタブは worktree の行の下にもう一段下げて出る
    assert_eq!(shown.lines[..8], ["Groups", "▼ main", "  a", "    ◆ t1", "    ⎇ x", "      ◇ t2", "  other", "    ◇ t3"]);
}

#[test]
fn enter_on_a_repository_or_worktree_row_opens_its_menu_and_the_worktree_menu_opens_a_tab_there() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    screen(&mut view, 20, 32);
    focus_top(&mut view);
    for _ in 0..2 {
        view.handle(press('j'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  a"));
    let repo_menu = opened_menu(&view.handle(key(Key::Enter))).expect("Enter opens the menu of the repository");
    assert_eq!(labels(&repo_menu), ["New tab in this repo", "New worktree"]);
    view.handle(press('j'));
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("    ⎇ x"));
    let worktree_menu = opened_menu(&view.handle(key(Key::Enter))).expect("Enter opens the menu of the worktree");
    assert_eq!(worktree_menu.title, "x");
    assert_eq!(labels(&worktree_menu), ["New tab here", "New worktree", "Delete worktree"]);
    let result = choose(&worktree_menu, "New tab here", None).unwrap();
    assert_effects(view.handle(Event::MenuResult(result)), vec![Fx::NewTab { cwd: Some("/t/x".into()) }, Fx::SetSelectable(false)]);
    // 右クリックでも同じメニュー
    assert_eq!(labels(&menu_at(&mut view, "⎇ x")), ["New tab here", "New worktree", "Delete worktree"]);
}

#[test]
fn folding_the_current_group_moves_a_selected_repository_or_worktree_row_to_the_group_row() {
    for (steps, row) in [(3, "  a"), (5, "    ⎇ x")] {
        let mut view = running(View::default(), 1);
        view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
        screen(&mut view, 20, 32);
        focus_top(&mut view);
        for _ in 1..steps {
            view.handle(press('j'));
        }
        assert_eq!(screen(&mut view, 20, 32).selected_line(), Some(row));
        let line = screen(&mut view, 20, 32).line_of("▼ main");
        view.handle(click_col(line, 0, 1000));
        assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▶ main"), "from {row:?}");
    }
}

#[test]
fn j_and_k_move_through_the_selectable_rows_and_enter_acts_on_the_selected_one() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    focus_top(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("Groups"));
    for _ in 0..3 {
        view.handle(press('j'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◇ t2"));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 1 }, Fx::SetSelectable(false)]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the focus went back, and so did the selection");
    focus(&mut view);
    for _ in 0..4 {
        view.handle(press('k'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("Groups"), "it stops at the first row");
    for _ in 0..9 {
        view.handle(key(Key::Down));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▶ other"), "and at the last");
    assert!(acts(view.handle(key(Key::Enter))).is_empty());
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ other") && shown.shows("remote"), "Enter expands a group");
}

#[test]
fn right_clicking_a_tab_opens_its_menu_beside_the_sidebar_at_that_row() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    let effects = view.handle(right_click(line));
    let [Fx::OpenPopup { spec, origin, url, line: at, column, width, height }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((*origin, url.as_str(), *column), (9, URL, 32));
    assert_eq!((*width, *height), spec.popup_size());
    assert_eq!(*at, 1 + line, "the sidebar starts one row down");
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "no band without the borrowed focus");

    assert!(view.handle(right_click(40)).is_empty(), "nothing below the last row");
}

#[test]
fn a_menu_near_the_bottom_is_moved_up_to_fit() {
    let mut view = running(View::default(), 1);
    // 選ぶと、その行が木の領域に見えるところまでスクロールする
    focus(&mut view);
    for _ in 0..12 {
        view.handle(key(Key::Down));
    }
    for rows in 8..17 {
        let line_of_other = screen(&mut view, rows, 32).line_of("▶ other");
        let Some(Fx::OpenPopup { line, height, .. }) = view.handle(right_click(line_of_other)).into_iter().next() else {
            panic!("no popup")
        };
        // ペインの先頭（y = 1）から数えて、押した行のところに開くか、収まらなければ下端をペインの下端に合わせる
        assert!(line >= 1 && line + height <= 1 + rows, "{rows} rows: the menu is at {line}, {height} high");
        assert!(line == 1 + line_of_other || line + height == 1 + rows, "{rows} rows: at the row, or ending where the sidebar ends: {line}, {height}");
    }
}

#[test]
fn the_menu_of_a_background_tab_can_switch_rename_and_close_and_the_active_tab_has_no_switch() {
    let mut view = running(View::default(), 1);
    assert_eq!(labels(&menu_at(&mut view, "t2")), ["Switch", "Rename tab", "Close tab"]);
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["Rename tab", "Close tab"]);
    assert_eq!(pick(&mut view, "t2", "Switch", None), [Fx::FocusTab { position: 1 }]);
    assert_eq!(pick(&mut view, "t2", "Rename tab", Some("docs")), [Fx::RenameTab { tab_id: 2, name: "docs".into() }]);
    assert_eq!(pick(&mut view, "t2", "Close tab", None), [Fx::CloseTab { tab_id: 2 }]);
}

#[test]
fn closing_the_active_tab_first_moves_to_the_tab_used_before_it() {
    let mut view = running(View::default(), 2);
    view.handle(Event::Tabs(tabs(3)));
    view.handle(Event::Tabs(tabs(1)));
    assert_effects(pick(&mut view, "t1", "Close tab", None), vec![Fx::FocusTab { position: 2 }, Fx::CloseTab { tab_id: 1 }]);
}

#[test]
fn a_menu_result_for_a_tab_that_vanished_does_nothing() {
    let mut view = running(View::default(), 1);
    let result = choose(&menu_at(&mut view, "t2"), "Switch", None).unwrap();
    view.handle(Event::Tabs(vec![tab(0, 1, "t1", true)]));
    assert!(view.handle(Event::MenuResult(result)).is_empty());
    let garbled = MenuResult { target: "not json".into(), item: "switch".into(), text: None, next: None };
    assert!(view.handle(Event::MenuResult(garbled)).is_empty());
}

#[test]
fn a_new_tab_in_this_repo_is_offered_where_the_repository_is_known() {
    let mut view = running(View::default(), 1);
    assert!(!labels(&menu_at(&mut view, "t1")).contains(&"New tab in this repo"));
    view.handle(repos(&[(1, "/work/proj")]));
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["Rename tab", "Close tab", "New tab in this repo"]);
    assert_eq!(pick(&mut view, "t1", "New tab in this repo", None), [Fx::NewTab { cwd: Some("/work/proj".into()) }]);
    let repo_row = screen(&mut view, 20, 32).lines.iter().position(|l| l.trim() == "proj").expect("the repository row");
    let repo_menu = opened_menu(&view.handle(right_click(repo_row))).expect("a menu");
    assert_eq!(labels(&repo_menu), ["New tab in this repo", "New worktree"]);
    let result = choose(&repo_menu, "New tab in this repo", None).unwrap();
    assert_eq!(view.handle(Event::MenuResult(result)), [Fx::NewTab { cwd: Some("/work/proj".into()) }]);
}

#[test]
fn the_group_menu_renames_the_current_session_and_switches_to_or_kills_the_others() {
    let mut view = running(View::default(), 1);
    assert_eq!(labels(&menu_at(&mut view, "▼ main")), ["Rename session"]);
    assert_eq!(pick(&mut view, "▼ main", "Rename session", Some("home")), [Fx::RenameSession { name: "home".into() }]);
    assert_eq!(labels(&menu_at(&mut view, "▶ other")), ["Switch", "Kill session"]);
    assert_eq!(pick(&mut view, "▶ other", "Switch", None), [Fx::SwitchSession { name: "other".into() }]);
    assert_eq!(pick(&mut view, "▶ other", "Kill session", None), [Fx::Run(Cmd::KillSession { name: "other".into() })]);
    let done = Event::CmdDone { cmd: Cmd::KillSession { name: "other".into() }, result: Ok(String::new()) };
    assert_eq!(view.handle(done), [refresh(), Fx::SetTimeout(1.5)], "the sessions are scanned again, and once more a little later");
}

#[test]
fn the_menu_of_a_tab_in_another_session_goes_renames_and_closes_it_there() {
    let mut view = running(View::default(), 1);
    with_other_expanded(&mut view);
    assert_eq!(labels(&menu_at(&mut view, "remote")), ["Go to tab", "Rename tab", "Close tab"]);
    assert_eq!(pick(&mut view, "remote", "Go to tab", None), [Fx::SwitchSessionTab { name: "other".into(), position: 0 }]);
    assert_eq!(
        pick(&mut view, "remote", "Rename tab", Some("n")),
        [Fx::Run(Cmd::RenameTabIn { session: "other".into(), tab_id: 9, name: "n".into() })]
    );
    assert_eq!(pick(&mut view, "remote", "Close tab", None), [Fx::Run(Cmd::CloseTabIn { session: "other".into(), tab_id: 9 })]);
}

#[test]
fn when_the_menu_cannot_open_the_view_says_so_and_stops_trying() {
    let mut view = running(View::default(), 1);
    view.handle(Event::MenuFailed);
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
    view.handle(press('x'));
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(right_click(line)).is_empty());
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
}

fn ask_for_a_group(view: &mut View, name: &str) -> Vec<Fx> {
    let spec = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewGroup))).expect("an input menu");
    let result = choose(&spec, "New group", Some(name)).expect("an input item");
    view.handle(Event::MenuResult(result))
}

fn creates(name: &str, cwd: Option<&str>, layout: &str) -> Vec<Fx> {
    vec![Fx::Ext(Outgoing::SwitchSessionWithLayout { name: name.into(), cwd: cwd.map(Into::into), layout: layout.into() })]
}

#[test]
fn a_new_group_gets_the_typed_name_the_active_repo_and_the_default_layout_or_the_configured_one() {
    let mut view = running(View::default(), 1);
    assert_eq!(ask_for_a_group(&mut view, "dev"), creates("dev", None, "workspace"));
    view.handle(repos(&[(1, "/work/proj"), (2, "/work/other")]));
    assert_eq!(ask_for_a_group(&mut view, "dev"), creates("dev", Some("/work/proj"), "workspace"), "the repo of the active tab");

    let config = [("layout".to_string(), "mine".to_string())].into();
    let mut configured = running(View::new(&config), 1);
    assert_eq!(ask_for_a_group(&mut configured, "dev"), creates("dev", None, "mine"));
}

#[test]
fn the_name_asked_for_a_new_group_starts_as_the_directory_of_the_active_repo() {
    let mut view = running(View::default(), 1);
    view.handle(repos(&[(1, "/work/proj")]));
    let spec = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewGroup))).unwrap();
    assert_eq!(spec.items[0].kind, zellij_plugin_kit::core::popup::Kind::Input { prefill: "proj".into() });
    let bare = opened_menu(&running(View::default(), 1).handle(Event::Sidebar(SidebarCmd::NewGroup))).unwrap();
    assert_eq!(bare.items[0].kind, zellij_plugin_kit::core::popup::Kind::Input { prefill: String::new() });
}

#[test]
fn a_name_that_is_already_a_session_switches_to_it_instead_of_creating() {
    let mut view = running(View::default(), 1);
    for name in ["main", "other"] {
        assert_eq!(ask_for_a_group(&mut view, name), [Fx::SwitchSession { name: name.into() }]);
    }
}

#[test]
fn an_invalid_group_name_is_explained_and_runs_nothing() {
    let mut view = running(View::default(), 1);
    for name in ["-x", "a/b", " "] {
        assert!(ask_for_a_group(&mut view, name).is_empty(), "{name}");
        assert!(screen(&mut view, 20, 60).shows("invalid group name"), "{name}");
        view.handle(press('x'));
    }
}

#[test]
fn the_keybind_opens_the_name_input_directly_while_enter_on_the_header_opens_the_menu_and_only_the_active_tab_reacts() {
    let mut view = running(View::default(), 1);
    let by_keybind = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewGroup))).unwrap();
    screen(&mut view, 20, 32);
    view.handle(press('j'));
    let by_enter = opened_menu(&view.handle(key(Key::Enter))).expect("a menu");
    assert!(by_keybind.dialog && !by_enter.dialog);
    assert_eq!(MenuSpec { dialog: true, ..by_enter }, by_keybind);
    assert_eq!(labels(&by_keybind), ["New group"]);
    let (width, height) = by_keybind.popup_size();
    let dialog = screen(&mut Popup::new(by_keybind.clone(), 9), height, width);
    assert!(dialog.shows("new group") && dialog.shows("↵ save"), "the dialog says what it is for: {:?}", dialog.lines);

    let mut background = running(View::default(), 2);
    assert!(background.handle(Event::Sidebar(SidebarCmd::NewGroup)).is_empty());
}

/// view が配った、サイドバーの開閉（宛先と、畳んだか）。
fn sidebar_pushed(effects: &[Fx]) -> Vec<(Vec<u32>, String)> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::Push { to, name: pipes::SIDEBAR, json }) => Some((to.clone(), json.clone())),
            _ => None,
        })
        .collect()
}

/// 保存するよう頼まれた、サイドバーの開閉。
fn sidebar_saved(effects: &[Fx]) -> Vec<bool> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::SaveSidebar { collapsed }) => Some(*collapsed),
            _ => None,
        })
        .collect()
}

/// 配られた開閉の本文を、受け取る側の view へ届く形にする。
fn sidebar_told(json: &str) -> Ev {
    Event::Ext(Incoming::Sidebar(serde_json::from_str(json).expect("the body of the pipe")))
}

#[test]
fn the_collapse_keybind_is_decided_by_the_active_tabs_view_saved_and_sent_to_the_others_as_the_new_value() {
    let (mut first, mut second) = pair();
    // keybind は、セッションの全 view に届く。決めるのは、アクティブなタブ（タブ 1）の view だけ
    let collapsed = first.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_eq!(collapsed[0], Fx::SetCollapsed(true));
    assert_eq!(sidebar_saved(&collapsed), [true], "so that every view that starts later is collapsed too");
    assert_eq!(sidebar_pushed(&collapsed), [(vec![8], r#"{"collapsed":true}"#.to_string())], "the new value, not a toggle");
    assert!(screen(&mut first, 20, 32).is_blank());
    assert!(second.handle(Event::Sidebar(SidebarCmd::Collapse)).is_empty(), "a view in a background tab does not decide");
    assert!(screen(&mut second, 20, 32).shows("Groups"));

    // 他のタブの view は、配られた値にそろえる。もう一度同じ値が届いても何も起きない（反転ではない）
    assert_eq!(second.handle(sidebar_told(r#"{"collapsed":true}"#)), [Fx::SetCollapsed(true)]);
    assert!(screen(&mut second, 20, 32).is_blank());
    assert!(second.handle(sidebar_told(r#"{"collapsed":true}"#)).is_empty());
    assert!(!second.handle(Event::Sidebar(SidebarCmd::Collapse)).iter().any(|fx| matches!(fx, Fx::SetCollapsed(_))));

    // 開くときも同じ
    let opened = first.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_eq!((opened[0].clone(), sidebar_saved(&opened)), (Fx::SetCollapsed(false), vec![false]));
    assert_eq!(sidebar_pushed(&opened), [(vec![8], r#"{"collapsed":false}"#.to_string())]);
    assert_eq!(second.handle(sidebar_told(r#"{"collapsed":false}"#)), [Fx::SetCollapsed(false)]);
    assert!(screen(&mut second, 20, 32).shows("Groups"));
}

#[test]
fn the_collapse_state_that_arrives_in_either_order_leaves_every_view_the_same() {
    // 2 つの view に配る値は絶対値なので、届く順が違っても最後に決めた値になる
    let (mut first, mut second) = pair();
    let closed = first.handle(Event::Sidebar(SidebarCmd::Collapse));
    let opened = first.handle(Event::Sidebar(SidebarCmd::Collapse));
    for effects in [&closed, &opened] {
        for (_, json) in sidebar_pushed(effects) {
            second.handle(sidebar_told(&json));
        }
    }
    assert!(screen(&mut first, 20, 32).shows("Groups") && screen(&mut second, 20, 32).shows("Groups"));
}

#[test]
fn a_view_that_starts_from_the_saved_collapse_is_collapsed_once_it_may_resize_itself_and_what_the_session_says_wins() {
    let saved = |collapsed| Event::Ext(Incoming::SavedSidebar(SavedSidebar { collapsed }));
    let mut view = View::default();
    assert!(view.handle(saved(true)).is_empty(), "nothing can be done before the permission");
    let effects = view.handle(Event::Granted);
    assert!(effects.contains(&Fx::SetCollapsed(true)), "{effects:?}");
    arrange(&mut view, 1);
    view.handle(standard_sessions());
    assert!(screen(&mut view, 20, 32).is_blank(), "collapsed from the start, in every tab and every session");
    // 開いていたなら、何もしない
    let mut view = View::default();
    view.handle(saved(false));
    assert!(!view.handle(Event::Granted).contains(&Fx::SetCollapsed(true)));

    // 起動のあとにセッションの view が決めた値が届いていれば、遅れて読んだ保存済みの値は使わない
    let mut view = View::default();
    view.handle(sidebar_told(r#"{"collapsed":false}"#));
    view.handle(saved(true));
    assert!(!view.handle(Event::Granted).contains(&Fx::SetCollapsed(true)));
}

#[test]
fn borrowing_the_focus_ends_with_escape_back_to_the_previous_pane_or_with_an_action_that_moves_focus() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetSelectable(true), Fx::FocusSelf]);
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert!(view.handle(key(Key::Esc)).is_empty());

    // 借りると、今のタブ（t1）の行が選ばれている
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 0 }, Fx::SetSelectable(false)]);

    view.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_effects(
        view.handle(Event::Sidebar(SidebarCmd::Focus)),
        vec![Fx::SetCollapsed(false), Fx::SetSelectable(true), Fx::FocusSelf, Fx::Ext(Outgoing::SaveSidebar { collapsed: false })],
    );
}

#[test]
fn borrowing_the_focus_again_while_the_sidebar_has_it_still_gives_it_back_to_the_first_pane() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    // Zellij が、フォーカスがサイドバーに移ったことを知らせる
    let mut own = plugin(9, URL);
    (own.y, own.is_focused) = (1, true);
    let alone = |id| vec![terminal(id, 32, 0, false)];
    place(&mut view, "main", 9, tabs(1), panes(vec![(0, vec![own, terminal(10, 32, 0, false)]), (1, alone(11)), (2, alone(12))]));
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
}

#[test]
fn borrowing_the_focus_again_after_it_moved_to_another_terminal_gives_it_back_to_that_terminal() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    // Esc を押さずに、クリックなどで同じタブの別の端末にフォーカスが移った
    let mut own = plugin(9, URL);
    own.y = 1;
    let alone = |id| vec![terminal(id, 32, 0, false)];
    let tab = vec![own, terminal(10, 32, 0, false), terminal(13, 32, 5, true)];
    place(&mut view, "main", 9, tabs(1), panes(vec![(0, tab), (1, alone(11)), (2, alone(12))]));
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 13 }]);
}

#[test]
fn a_tab_in_a_worktree_offers_a_new_tab_in_that_worktree() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", Some("/t/x")), (2, "/r/a", None)]));
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["Rename tab", "Close tab", "Delete worktree", "New tab here"]);
    assert_eq!(pick(&mut view, "t1", "New tab here", None), [Fx::NewTab { cwd: Some("/t/x".into()) }]);
    // メインのチェックアウトのタブは、これまでどおりリポジトリに開く
    assert_eq!(pick(&mut view, "t2", "New tab in this repo", None), [Fx::NewTab { cwd: Some("/r/a".into()) }]);
}

fn job(src: &str, repo: &str, branch: &str) -> Job {
    Job { src: src.into(), repo: repo.into(), branch: branch.into() }
}

fn done(view: &mut View, cmd: Cmd, result: Result<&str, &str>) -> Vec<Fx> {
    view.handle(Event::CmdDone { cmd, result: result.map(str::to_string).map_err(str::to_string) })
}

/// 木で、表示がちょうど `text`（前後の空白を除く）の行を右クリックして開くメニュー。
fn row_menu(view: &mut View, text: &str) -> MenuSpec {
    let line = screen(view, 20, 32).lines.iter().position(|l| l.trim() == text).unwrap_or_else(|| panic!("no row {text:?}"));
    opened_menu(&view.handle(right_click(line))).unwrap_or_else(|| panic!("no menu on {text:?}"))
}

fn new_worktree(view: &mut View, menu: &MenuSpec, branch: &str) -> Vec<Fx> {
    let result = choose(menu, "New worktree", Some(branch)).expect("an input item");
    view.handle(Event::MenuResult(result))
}

#[test]
fn new_worktree_from_a_repo_row_runs_the_steps_and_opens_a_tab() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None)]));
    let menu = row_menu(&mut view, "a");
    assert_eq!(menu.items[1].kind, zellij_plugin_kit::core::popup::Kind::Input { prefill: String::new() });
    let job = job("/r/a", "/r/a", "feat");
    let path = std::path::PathBuf::from("/h/.worktrees/a/feat");
    assert_eq!(new_worktree(&mut view, &menu, "feat"), [Fx::Run(Cmd::Home { job: job.clone() })]);
    assert_eq!(
        done(&mut view, Cmd::Home { job: job.clone() }, Ok("/h\n")),
        [Fx::Run(Cmd::WorktreeList { job: job.clone(), path: path.clone() })],
        "the place is fixed, so the next step follows the home at once"
    );
    let listing = "worktree /r/a\nHEAD aaa\nbranch refs/heads/main\n";
    assert_eq!(
        done(&mut view, Cmd::WorktreeList { job: job.clone(), path: path.clone() }, Ok(listing)),
        [Fx::Run(Cmd::BranchKnown { job: job.clone(), path: path.clone() })]
    );
    assert_eq!(
        done(&mut view, Cmd::BranchKnown { job: job.clone(), path: path.clone() }, Ok("")),
        [Fx::Run(Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: false })]
    );
    assert_eq!(
        done(&mut view, Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing: false }, Ok("")),
        [Fx::NewTab { cwd: Some(path) }]
    );
    // ホームは覚えていて、次は聞き直さない
    let menu = row_menu(&mut view, "a");
    assert_eq!(new_worktree(&mut view, &menu, "feat"), [Fx::Run(Cmd::WorktreeList { job, path: "/h/.worktrees/a/feat".into() })]);
}

#[test]
fn new_worktree_from_a_worktree_row_starts_from_that_worktree_and_places_it_by_the_main_repository() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    let menu = row_menu(&mut view, "⎇ x");
    assert_eq!(new_worktree(&mut view, &menu, "feat"), [Fx::Run(Cmd::Home { job: job("/t/x", "/r/a", "feat") })]);
}

#[test]
fn an_already_checked_out_branch_opens_a_tab_there() {
    let mut view = running(View::default(), 1);
    let job = job("/r/a", "/r/a", "feat");
    let listing = "worktree /r/a\nHEAD aaa\nbranch refs/heads/main\n\nworktree /t/feat\nHEAD bbb\nbranch refs/heads/feat\n";
    assert_eq!(
        done(&mut view, Cmd::WorktreeList { job, path: "/h/.worktrees/a/feat".into() }, Ok(listing)),
        [Fx::NewTab { cwd: Some("/t/feat".into()) }]
    );
}

#[test]
fn a_local_or_origin_branch_is_checked_out_without_b() {
    let mut view = running(View::default(), 1);
    let job = job("/r/a", "/r/a", "feat");
    let path = std::path::PathBuf::from("/h/.worktrees/a/feat");
    for (refs, existing) in [
        ("refs/heads/feat\n", true),
        ("refs/remotes/origin/feat\n", true),
        ("refs/heads/feat\nrefs/remotes/origin/feat\n", true),
        // `refs/heads/feat` を問うと、その下の `feat/login` も並ぶ。それは別のブランチ
        ("refs/heads/feat/login\n", false),
    ] {
        assert_eq!(
            done(&mut view, Cmd::BranchKnown { job: job.clone(), path: path.clone() }, Ok(refs)),
            [Fx::Run(Cmd::WorktreeAdd { job: job.clone(), path: path.clone(), existing })],
            "{refs:?}"
        );
    }
}

#[test]
fn the_place_of_a_new_worktree_is_fixed_under_the_home_by_the_repository_name_and_the_branch() {
    let mut view = running(View::default(), 1);
    done(&mut view, Cmd::Home { job: job("/r/a", "/r/a", "feat") }, Ok("/h"));
    for (src, repo, branch, place) in [
        ("/r/a", "/r/a", "feat", "/h/.worktrees/a/feat"),
        ("/r/a", "/r/a", "feat/login", "/h/.worktrees/a/feat-login"),
        // worktree の行から作っても、置き場所はメインのリポジトリの名前で決まる
        ("/t/x", "/w/app", "fix", "/h/.worktrees/app/fix"),
    ] {
        let job = job(src, repo, branch);
        let step = Cmd::Home { job: job.clone() };
        assert_eq!(done(&mut view, step, Ok("/h")), [Fx::Run(Cmd::WorktreeList { job, path: place.into() })], "{branch}");
    }
}

#[test]
fn a_home_that_cannot_be_told_stops_with_a_hint() {
    for answer in [Err("exit 1: boom"), Ok(""), Ok("relative/home\n")] {
        let mut view = running(View::default(), 1);
        assert!(done(&mut view, Cmd::Home { job: job("/r/a", "/r/a", "feat") }, answer).is_empty(), "{answer:?}");
        let shown = screen(&mut view, 20, 60);
        assert!(shown.shows("boom") || shown.shows("cannot tell the home directory"), "{answer:?}: {:?}", shown.lines);
    }
}

#[test]
fn an_existing_place_is_reported_and_nothing_is_removed() {
    let refused = "fatal: '/h/.worktrees/a/feat' already exists";
    // テストの書き方そのままの理由と、kit が失敗を伝える形（`exit <code>: <stderr の最初の行>`）
    for error in [refused.to_string(), format!("exit 128: {refused}")] {
        let mut view = running(View::default(), 1);
        let add = Cmd::WorktreeAdd { job: job("/r/a", "/r/a", "feat"), path: "/h/.worktrees/a/feat".into(), existing: false };
        assert!(done(&mut view, add, Err(&error)).is_empty(), "{error}");
        let shown = screen(&mut view, 20, 60);
        assert!(shown.shows(refused) && !shown.shows("exit 128"), "{error}: {:?}", shown.lines);
    }
}

#[test]
fn a_failed_step_is_explained_and_stops() {
    let mut view = running(View::default(), 1);
    let job = job("/r/a", "/r/a", "feat");
    let path = std::path::PathBuf::from("/h/.worktrees/a/feat");
    for step in [Cmd::WorktreeList { job: job.clone(), path: path.clone() }, Cmd::BranchKnown { job: job.clone(), path: path.clone() }] {
        assert!(done(&mut view, step.clone(), Err("exit 128: fatal: not a git repository")).is_empty(), "{step:?}");
        assert!(screen(&mut view, 20, 60).shows("not a git repository"), "{step:?}");
    }
}

#[test]
fn ctrl_b_g_asks_for_a_branch_from_the_place_of_the_active_tab() {
    for (place, src) in [((1, "/r/a", None), "/r/a"), ((1, "/r/a", Some("/t/x")), "/t/x")] {
        let mut view = running(View::default(), 1);
        view.handle(places(&[place]));
        let dialog = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewWorktree))).expect("an input dialog");
        assert!(dialog.dialog, "it opens straight into the name");
        assert_eq!(labels(&dialog), ["New worktree"]);
        assert_eq!(new_worktree(&mut view, &dialog, "feat"), [Fx::Run(Cmd::Home { job: job(src, "/r/a", "feat") })], "{src}");
    }
    // アクティブなタブの view だけが答える
    let mut background = running(View::default(), 2);
    background.handle(places(&[(1, "/r/a", None), (2, "/r/a", None)]));
    assert!(background.handle(Event::Sidebar(SidebarCmd::NewWorktree)).is_empty());
}

#[test]
fn ctrl_b_g_outside_a_repository_only_hints() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(2, "/r/a", None)]));
    assert!(view.handle(Event::Sidebar(SidebarCmd::NewWorktree)).is_empty());
    assert!(screen(&mut view, 20, 60).shows("no repository known for this tab yet"));
}

#[test]
fn an_invalid_branch_name_is_refused_before_git_runs() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None)]));
    for name in ["-x", "a b", " feat"] {
        let menu = row_menu(&mut view, "a");
        assert!(new_worktree(&mut view, &menu, name).is_empty(), "{name:?}");
        assert!(screen(&mut view, 20, 60).shows("invalid branch name"), "{name:?}");
        view.handle(press('x'));
    }
}

/// worktree `/t/x`（メインは `/r/a`）の中にタブ 2 があり、タブ 1 はメインのチェックアウトにある。
fn with_worktree() -> View {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    view
}

fn remove(repo: &str, path: &str, force: bool, close: &[u32]) -> Cmd {
    Cmd::WorktreeRemove { repo: repo.into(), path: path.into(), force, close: close.to_vec() }
}

/// 浮動メニューで `label`（`Kind::Confirm` の項目）を選び、浮動メニューが渡す続きを view に返して、view が開いた確認を返す。
/// （`choose` は確認を浮動メニューの中だけで済ませ、view が確認を組み直すところを通らない。）
fn confirmation(view: &mut View, menu: &MenuSpec, label: &str) -> MenuSpec {
    let at = menu.items.iter().position(|item| item.label == label).unwrap_or_else(|| panic!("no such item: {label}"));
    assert_eq!(menu.items[at].kind, Kind::Confirm, "{label}");
    let mut popup = PopupState::new(menu.clone());
    for _ in 0..at {
        popup.key(Key::Down);
    }
    let handed = popup.key(Key::Enter).into_iter().find_map(|out| match out {
        Out::Result(result) => Some(result),
        _ => None,
    });
    let effects = acts(view.handle(Event::MenuResult(handed.expect("the popup hands the confirmation over"))));
    let [Fx::OpenPopup { spec, .. }] = effects.as_slice() else { panic!("only the confirmation opens, nothing runs: {effects:?}") };
    spec.clone()
}

/// worktree `x` の行から `Delete worktree` を選んで確かめる。そのあとの効果。
fn delete_x(view: &mut View) -> Vec<Fx> {
    let menu = row_menu(view, "⎇ x");
    let confirm = confirmation(view, &menu, "Delete worktree");
    view.handle(Event::MenuResult(choose(&confirm, "Delete worktree", None).unwrap()))
}

fn query(root: &str, pane_ids: &[u32]) -> Vec<Fx> {
    vec![Fx::Ext(Outgoing::QueryPaneCwds { root: root.into(), pane_ids: pane_ids.to_vec(), force: false })]
}

/// `--force` で消す前の問い。
fn forced_query(root: &str, pane_ids: &[u32]) -> Vec<Fx> {
    vec![Fx::Ext(Outgoing::QueryPaneCwds { root: root.into(), pane_ids: pane_ids.to_vec(), force: true })]
}

fn answer(root: &str, cwds: &[(u32, &str)], force: bool) -> Ev {
    let cwds = cwds.iter().map(|(id, cwd)| (*id, std::path::PathBuf::from(cwd))).collect();
    Event::Ext(Incoming::PaneCwds { root: root.into(), cwds, force })
}

fn pane_cwds(root: &str, cwds: &[(u32, &str)]) -> Ev {
    answer(root, cwds, false)
}

fn closes(pane_ids: &[u32]) -> Vec<Fx> {
    vec![Fx::Ext(Outgoing::ClosePanes { pane_ids: pane_ids.to_vec() })]
}

#[test]
fn the_main_checkout_has_no_delete_item() {
    let mut view = with_worktree();
    assert!(!labels(&row_menu(&mut view, "a")).contains(&"Delete worktree"), "the repository row");
    assert!(!labels(&menu_at(&mut view, "t1")).contains(&"Delete worktree"), "a tab on the main checkout");
    assert!(labels(&row_menu(&mut view, "⎇ x")).contains(&"Delete worktree"));
    // 他のセッションのタブは、どこにあるかを知らない
    with_other_expanded(&mut view);
    assert!(!labels(&menu_at(&mut view, "remote")).contains(&"Delete worktree"));
}

#[test]
fn a_tab_in_a_worktree_offers_delete_worktree_right_below_close_tab() {
    let mut view = with_worktree();
    let tab_menu = menu_at(&mut view, "t2");
    assert_eq!(labels(&tab_menu), ["Switch", "Rename tab", "Close tab", "Delete worktree", "New tab here"]);
    let from_tab = confirmation(&mut view, &tab_menu, "Delete worktree");
    let row = row_menu(&mut view, "⎇ x");
    let from_row = confirmation(&mut view, &row, "Delete worktree");
    assert_eq!(from_tab, from_row, "the same confirmation as from the worktree row");
}

#[test]
fn deleting_asks_first_then_removes_without_force() {
    let mut view = with_worktree();
    let menu = row_menu(&mut view, "⎇ x");
    let confirm = confirmation(&mut view, &menu, "Delete worktree");
    assert_eq!(confirm.title, "Delete worktree x?");
    assert_eq!(confirm.notes, ["Removes x and closes the panes inside it.", "The branch stays; ignored files are deleted."]);
    assert_eq!(labels(&confirm), ["Cancel", "Delete worktree"], "Cancel comes first");
    let result = choose(&confirm, "Delete worktree", None).unwrap();
    // 消すと cwd を答えられなくなるペインがあるので、消す前にペインの cwd を問い、その答えで消す
    assert_eq!(view.handle(Event::MenuResult(result.clone())), query("/t/x", &[10, 11, 12]));
    let cwds = [(10, "/r/a"), (11, "/t/x"), (12, "/r/a")];
    assert_eq!(view.handle(pane_cwds("/t/x", &cwds)), [Fx::Run(remove("/r/a", "/t/x", false, &[11]))]);

    // 確認のあいだに worktree のタブがなくなったら、メインのリポジトリが分からないので消さない
    view.handle(places(&[(1, "/r/a", None)]));
    assert!(view.handle(Event::MenuResult(result)).is_empty());
    assert!(screen(&mut view, 20, 60).shows("the worktree is no longer open"));
    view.handle(press('x'));
    assert!(view.handle(pane_cwds("/t/x", &cwds)).is_empty(), "nor when the answer comes after the tab closed");
    assert!(screen(&mut view, 20, 60).shows("the worktree is no longer open"));
}

#[test]
fn the_note_of_the_confirmation_is_shown_whole_even_for_a_long_name() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/feature-login-page-redesign-v2"))]));
    let menu = menu_at(&mut view, "⎇ feature");
    let confirm = confirmation(&mut view, &menu, "Delete worktree");
    assert_eq!(
        confirm.notes.join(" "),
        "Removes feature-login-page-redesign-v2 and closes the panes inside it. The branch stays; ignored files are deleted."
    );
    let (width, height) = confirm.popup_size();
    let shown = screen(&mut Popup::new(confirm.clone(), 9), height, width);
    for note in &confirm.notes {
        assert!(shown.shows(note), "{note:?} is cut: {:?}", shown.lines);
    }
}

#[test]
fn a_refusal_for_changes_asks_again_before_forcing() {
    let refused = "exit 128: fatal: '/t/x' contains modified or untracked files, use --force to delete it";
    let mut view = with_worktree();
    let effects = acts(done(&mut view, remove("/r/a", "/t/x", false, &[11]), Err(refused)));
    let [Fx::OpenPopup { spec: ask, .. }] = effects.as_slice() else { panic!("a second question, and nothing runs or closes: {effects:?}") };
    // 1 つの確認で済む（浮動メニューの `Kind::Confirm` と同じ形。既定は先頭の Cancel）
    assert_eq!(ask.title, "Force delete x?");
    assert_eq!(ask.notes, ["x has modified or untracked files.", "Force delete discards them. The branch stays."]);
    assert_eq!(labels(ask), ["Cancel", "Force delete (discard changes)"], "Cancel comes first");
    assert_eq!(choose(ask, "Cancel", None), None, "cancelling hands nothing back");
    // `--force` の前にも、ペインの cwd を問い直す（確かめているあいだに、ペインが worktree に出入りしているかもしれない）
    let result = choose(ask, "Force delete (discard changes)", None).unwrap();
    assert_eq!(view.handle(Event::MenuResult(result)), forced_query("/t/x", &[10, 11, 12]));
    let now = [(10, "/t/x"), (11, "/r/a"), (12, "/t/x/sub")];
    assert_eq!(view.handle(answer("/t/x", &now, true)), [Fx::Run(remove("/r/a", "/t/x", true, &[10, 12]))], "the panes inside now");
    assert_eq!(done(&mut view, remove("/r/a", "/t/x", true, &[10, 12]), Ok("")), closes(&[10, 12]));

    // 他の理由の失敗と、`--force` でも断られたときは、確かめずに理由だけを出し、何も閉じない
    for (cmd, error) in [
        (remove("/r/a", "/t/x", false, &[11]), "exit 128: fatal: cannot remove a locked working tree"),
        (remove("/r/a", "/t/x", true, &[11]), refused),
    ] {
        let mut view = with_worktree();
        assert!(done(&mut view, cmd.clone(), Err(error)).is_empty(), "{cmd:?}");
        let shown = screen(&mut view, 20, 100);
        assert!(shown.shows(error.trim_start_matches("exit 128: ")) && !shown.shows("exit 128"), "{cmd:?}: {:?}", shown.lines);
    }
}

#[test]
fn only_the_panes_whose_process_is_inside_the_removed_worktree_are_closed() {
    let mut view = with_worktree();
    // 浮いているペインも数える。隠れているペインは数えない
    let mut own = plugin(9, URL);
    own.y = 1;
    let floating = PaneRef { is_floating: true, ..terminal(13, 0, 0, false) };
    let hidden = PaneRef { is_suppressed: true, ..terminal(14, 0, 0, false) };
    view.handle(Event::Panes(panes(vec![
        (0, vec![own, terminal(10, 32, 0, true), floating]),
        (1, vec![terminal(11, 32, 0, false), hidden]),
        (2, vec![terminal(12, 32, 0, false)]),
    ])));
    let removes = |close: &[u32]| vec![Fx::Run(remove("/r/a", "/t/x", false, close))];

    // 消す前に問う
    assert_eq!(delete_x(&mut view), query("/t/x", &[10, 11, 12, 13]));
    let cwds = [(10, "/r/a"), (11, "/r/a"), (12, "/t/x/sub"), (13, "/t/x")];
    assert_eq!(view.handle(pane_cwds("/t/x", &cwds)), removes(&[12, 13]));
    // プロセスの cwd が分からなかったペインは、中にいるとは数えない
    assert_eq!(view.handle(pane_cwds("/t/x", &[(12, "/t/x/sub"), (13, "/t/x")])), removes(&[12, 13]));
    assert_eq!(view.handle(pane_cwds("/t/x", &[(12, "/t/x/sub")])), removes(&[12]));
    // 消せたら、そのペインを閉じる。断られたら、何も閉じない
    assert_eq!(done(&mut view, remove("/r/a", "/t/x", false, &[12, 13]), Ok("")), closes(&[12, 13]));
    assert!(done(&mut view, remove("/r/a", "/t/x", false, &[12, 13]), Err("exit 128: fatal: boom")).is_empty());

    // 中に誰もいなければ、消したあとに閉じるものはない
    assert_eq!(view.handle(pane_cwds("/t/x", &[(12, "/r/b")])), removes(&[]));
    assert!(done(&mut view, remove("/r/a", "/t/x", false, &[]), Ok("")).is_empty());
}

/// 列を指定したクリック。左の余白（1 桁）と矢印の領域は列 0 から 2、名前は列 3 から。
fn click_col(line: usize, col: usize, at_ms: u64) -> Ev {
    Event::Mouse(Mouse::LeftClick { line, col, at_ms })
}

const NAME_COL: usize = 4;

#[test]
fn clicking_the_name_of_the_current_group_adds_a_tab_to_it_and_a_quick_second_click_adds_no_more() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    assert_eq!(acts(view.handle(click_col(line, NAME_COL, 1000))), [Fx::NewTab { cwd: None }]);
    assert!(acts(view.handle(click_col(line, NAME_COL, 1100))).is_empty(), "the second click of a double click does nothing");
    assert_eq!(acts(view.handle(click_col(line, NAME_COL, 5000))), [Fx::NewTab { cwd: None }], "a later click adds another");
    assert!(screen(&mut view, 20, 32).shows("▼ main"), "the group is not folded by the click");
}

#[test]
fn clicking_the_name_of_another_group_adds_a_tab_there_without_switching_and_then_opens_it() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    let new_tab = Cmd::NewTabIn { session: "other".into() };
    assert_eq!(view.handle(click_col(line, NAME_COL, 1000)), [Fx::Run(new_tab.clone())]);
    assert!(view.handle(click_col(line, NAME_COL, 1100)).is_empty(), "no second tab, and no switching either");
    assert!(screen(&mut view, 20, 32).shows("▶ other"), "it opens only once the tab exists");

    let done = Event::CmdDone { cmd: new_tab, result: Ok("5\n".into()) };
    assert_eq!(view.handle(done).iter().filter(|fx| **fx == refresh()).count(), 1, "it scans again to find the new tab");
    assert!(screen(&mut view, 20, 32).shows("▼ other"), "the group is open now");
    // 足したタブは、その走査で届く
    let two: &[(u64, &str)] = &[(9, "remote"), (5, "Tab #2")];
    view.handle(sessions(&[("main", true), ("other", false)], &[("other", two)]));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ other") && shown.shows("remote") && shown.shows("Tab #2"), "{:?}", shown.lines);
}

#[test]
fn a_tab_that_could_not_be_added_to_another_group_is_explained_and_the_group_stays_closed() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, NAME_COL, 1000));
    let failed = Event::CmdDone { cmd: Cmd::NewTabIn { session: "other".into() }, result: Err("exit 1: no such session".into()) };
    assert!(view.handle(failed).is_empty());
    let shown = screen(&mut view, 20, 60);
    assert!(shown.shows("no such session") && shown.shows("▶ other"));
}

#[test]
fn clicking_the_arrow_of_the_current_group_folds_it_and_clicking_again_restores_its_tabs() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    assert!(acts(view.handle(click_col(line, 0, 1000))).is_empty());
    let folded = screen(&mut view, 20, 32);
    assert_eq!(folded.lines[..4], ["Groups", "▶ main", "", "▶ other"]);
    assert!(acts(view.handle(click_col(line, 1, 5000))).is_empty());
    assert_eq!(screen(&mut view, 20, 32).lines[..7], ["Groups", "▼ main", "  ◆ t1", "  ◇ t2", "  ◇ t3", "", "▶ other"]);
}

#[test]
fn double_clicking_the_arrow_of_the_current_group_leaves_it_as_it_was_and_does_not_switch() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(click_col(line, 1, 1000));
    assert!(acts(view.handle(click_col(line, 1, 1100))).is_empty());
    assert!(screen(&mut view, 20, 32).shows("◆ t1"));
}

#[test]
fn enter_on_the_current_group_folds_it_too() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    focus_top(&mut view);
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▼ main"));
    assert!(acts(view.handle(key(Key::Enter))).is_empty());
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▶ main") && !shown.shows("t1"));
    view.handle(key(Key::Enter));
    assert!(screen(&mut view, 20, 32).shows("◆ t1"));
}

#[test]
fn a_click_on_a_tab_row_is_not_split_by_column() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(click_col(line, 0, 1000)).is_empty());
    assert_eq!(view.handle(click_col(line, NAME_COL, 1100)), [Fx::FocusTab { position: 1 }]);
}

fn new_row_dialog(view: &mut View, line: usize) -> MenuSpec {
    opened_menu(&view.handle(click_col(line, 0, 1000))).unwrap_or_else(|| panic!("no dialog at line {line}"))
}

#[test]
fn new_is_the_last_row_and_opens_the_name_input_for_a_new_group() {
    let mut view = running(View::default(), 1);
    let shown = tree_screen(&mut view, 20, 32);
    assert_eq!(shown.line_of("+ New"), 19);
    let spec = new_row_dialog(&mut view, 19);
    assert!(spec.dialog && labels(&spec) == ["New group"]);
    let by_keybind = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewGroup))).unwrap();
    assert_eq!(spec, by_keybind, "the same dialog as the keybind");
    let result = choose(&spec, "New group", Some("dev")).unwrap();
    assert_eq!(view.handle(Event::MenuResult(result)), creates("dev", None, "workspace"));
    assert!(view.handle(click_col(18, 0, 9000)).is_empty(), "the blank rows above it do nothing");
}

#[test]
fn new_follows_the_tree_when_the_height_is_unknown_and_is_the_only_row_when_it_is_one() {
    let mut view = running(View::default(), 1);
    let shown = screen(&mut view, 0, 32);
    assert_eq!(shown.lines[..8], ["Groups", "▼ main", "  ◆ t1", "  ◇ t2", "  ◇ t3", "", "▶ other", "+ New"]);
    assert_eq!(shown.lines[8..], ["─".repeat(32), "(no agents)".to_string()], "the line and the list follow it");
    assert!(new_row_dialog(&mut view, 7).dialog);

    let shown = screen(&mut view, 1, 32);
    assert_eq!(shown.lines, ["+ New"]);
    assert!(new_row_dialog(&mut view, 0).dialog);
}

#[test]
fn new_is_not_offered_without_groups_or_while_collapsed_and_is_never_selected() {
    let mut view = View::default();
    assert!(!screen(&mut view, 20, 32).shows("+ New"), "the sessions are not known yet");
    let mut view = running(View::default(), 1);
    focus(&mut view);
    for _ in 0..12 {
        view.handle(key(Key::Down));
    }
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.selected_line(), Some("▶ other"), "the keys stop at the last group");
    view.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert!(screen(&mut view, 20, 32).is_blank());
}

#[test]
fn in_a_short_pane_the_selected_row_stays_visible_above_new_and_the_rows_answer_to_clicks() {
    let mut view = running(View::default(), 1);
    focus(&mut view);
    for rows in 2..=8 {
        for _ in 0..12 {
            view.handle(key(Key::Down));
        }
        let shown = tree_screen(&mut view, rows, 32);
        assert_eq!(shown.lines.len(), rows);
        assert_eq!(shown.lines[rows - 1], "+ New", "{rows} rows");
        assert_eq!(shown.selected_line(), Some("▶ other"), "{rows} rows: {:?}", shown.lines);
        let menu = opened_menu(&view.handle(right_click(shown.line_of("▶ other")))).unwrap_or_else(|| panic!("{rows} rows"));
        assert_eq!(menu.title, "other", "{rows} rows: the click lands on the row that is drawn");
        assert!(view.handle(right_click(rows - 1)).is_empty(), "{rows} rows: `+ New` has no menu");
    }
}

fn arrange_pair(view: &mut View, own: u32, active: u64) {
    let (mut a, mut b) = (plugin(9, URL), plugin(8, URL));
    (a.y, b.y) = (1, 1);
    place(
        view,
        "main",
        own,
        tabs(active),
        panes(vec![
            (0, vec![a, terminal(10, 32, 0, true)]),
            (1, vec![b, terminal(11, 32, 0, false)]),
            (2, vec![terminal(12, 32, 0, false)]),
        ]),
    );
}

/// タブ 1 の view（plugin 9）とタブ 2 の view（plugin 8）。どちらも、もう片方の存在を知っている。
fn pair() -> (View, View) {
    let (mut first, mut second) = (View::default(), View::default());
    for (view, own, active) in [(&mut first, 9, 1), (&mut second, 8, 1)] {
        view.handle(Event::Granted);
        arrange_pair(view, own, active);
        fold_other(view);
        view.handle(standard_sessions());
    }
    (first, second)
}

fn pushed(effects: &[Fx]) -> Vec<(Vec<u32>, Folds)> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::Push { to, name: pipes::FOLDS, json }) => Some((to.clone(), serde_json::from_str(json).expect("folds json"))),
            _ => None,
        })
        .collect()
}

fn folds_of(effects: &[Fx]) -> Ev {
    let (_, folds) = pushed(effects).pop().expect("a push");
    Event::Ext(Incoming::Folds(folds))
}

#[test]
fn what_one_view_opens_or_folds_is_sent_to_the_others_and_shown_the_same_there() {
    let (mut first, mut second) = pair();
    assert!(pushed(&first.handle(Event::Timer)).is_empty(), "nothing has changed yet");
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    let opened = first.handle(left_click(line, 1000));
    assert_eq!(acts(opened.clone()), []);
    let sent = pushed(&opened);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.clone(), sent[0].1.seq, sent[0].1.closed.clone()), (vec![8], 1, names(&[])), "nothing is closed now");
    assert!(second.handle(folds_of(&opened)).is_empty(), "the receiver does not send it back, and does not save it either");
    let shown = screen(&mut second, 20, 32);
    assert!(shown.shows("▼ other") && shown.shows("remote"), "{:?}", shown.lines);

    let line = screen(&mut first, 20, 32).line_of("▼ main");
    let folded = first.handle(click_col(line, 0, 5000));
    assert!(second.handle(folds_of(&folded)).is_empty());
    let shown = screen(&mut second, 20, 32);
    assert!(shown.shows("▶ main") && !shown.shows("t1") && shown.shows("remote"), "{:?}", shown.lines);

    // 受け取った側の操作も、そこから先の番号で配る
    let line = shown.line_of("▼ other");
    let back = second.handle(left_click(line, 9000));
    let sent = pushed(&back);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.clone(), sent[0].1.seq), (vec![9], 3));
    first.handle(folds_of(&back));
    assert!(screen(&mut first, 20, 32).shows("▶ other"));
}

#[test]
fn an_older_set_of_folds_is_ignored_and_the_same_content_is_not_sent_twice() {
    let (mut first, mut second) = pair();
    let line = screen(&mut first, 20, 32).line_of("▼ main");
    let older = folds_of(&first.handle(click_col(line, 0, 1000)));
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    let newer = folds_of(&first.handle(left_click(line, 5000)));
    second.handle(newer);
    second.handle(older);
    let shown = screen(&mut second, 20, 32);
    assert!(shown.shows("▼ other") && shown.shows("▶ main"), "the older one did not take over: {:?}", shown.lines);

    let mut own = plugin(9, URL);
    own.y = 1;
    let same = Event::Panes(panes(vec![(0, vec![own.clone(), terminal(10, 32, 0, true)]), (1, vec![plugin(8, URL)])]));
    assert!(pushed(&first.handle(same.clone())).is_empty(), "the same panes and the same content");
    let effects = first.handle(Event::Panes(panes(vec![(0, vec![own, plugin(7, URL)]), (1, vec![plugin(8, URL)])])));
    let sent = pushed(&effects);
    assert_eq!(sent.iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![7]], "only the newcomer is told");
    assert_eq!(sent[0].1.seq, 2);
}

#[test]
fn a_view_that_has_never_been_touched_shares_nothing_and_its_collapse_stays_its_own() {
    let (mut first, mut second) = pair();
    assert!(pushed(&first.handle(Event::Panes(Default::default()))).is_empty());
    first.handle(Event::Sidebar(SidebarCmd::Collapse));
    let line = screen(&mut second, 20, 32).line_of("▶ other");
    let opened = second.handle(left_click(line, 1000));
    first.handle(folds_of(&opened));
    assert!(screen(&mut first, 20, 32).is_blank(), "it is still collapsed");
    first.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert!(screen(&mut first, 20, 32).shows("▼ other"));
}

fn same_tree(first: &mut View, second: &mut View) {
    let (a, b) = (screen(first, 20, 32), screen(second, 20, 32));
    assert_eq!(a.lines, b.lines, "both views draw the same tree");
}

#[test]
fn two_views_that_change_things_at_the_same_time_end_with_the_same_tree_and_the_answer_does_not_bounce() {
    let (mut first, mut second) = pair();
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    let from_first = first.handle(left_click(line, 1000));
    let line = screen(&mut second, 20, 32).line_of("▼ main");
    let from_second = second.handle(click_col(line, 0, 1000));

    let answer = first.handle(folds_of(&from_second));
    let replies = pushed(&answer);
    assert_eq!(replies.iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]], "the loser is answered, and only the loser");
    assert!(second.handle(folds_of(&from_first)).is_empty(), "the one that wins is simply adopted, with no answer");
    assert!(second.handle(folds_of(&answer)).is_empty(), "the one who adopts the answer says nothing more");
    assert!(first.handle(folds_of(&answer)).is_empty(), "the same content is not answered");
    same_tree(&mut first, &mut second);
    assert!(screen(&mut second, 20, 32).shows("▼ other"));
}

#[test]
fn a_view_that_missed_a_push_is_brought_up_to_date_by_the_answer_to_its_own_change() {
    let (mut first, mut second) = pair();
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    first.handle(left_click(line, 1000));
    let line = screen(&mut first, 20, 32).line_of("▼ main");
    first.handle(click_col(line, 0, 5000));
    // second は、どちらの配信も受け取れなかった
    let line = screen(&mut second, 20, 32).line_of("▶ other");
    let from_second = second.handle(left_click(line, 1000));
    let answer = first.handle(folds_of(&from_second));
    assert_eq!(pushed(&answer).len(), 1);
    assert!(second.handle(folds_of(&answer)).is_empty());
    same_tree(&mut first, &mut second);
    assert!(screen(&mut second, 20, 32).shows("▶ main"), "it took the newer state");
}

#[test]
fn folding_the_current_group_moves_a_selection_inside_it_to_the_group_row() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    focus_top(&mut view);
    for _ in 0..3 {
        view.handle(press('j'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◇ t2"));
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(click_col(line, 0, 1000));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▶ main"));

    // 別の view が畳んだときも
    let (mut first, mut second) = pair();
    focus_top(&mut first);
    for _ in 0..3 {
        first.handle(press('j'));
    }
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("  ◇ t2"));
    let line = screen(&mut second, 20, 32).line_of("▼ main");
    let folded = second.handle(click_col(line, 0, 1000));
    first.handle(folds_of(&folded));
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("▶ main"), "also when another view folds it");
}

#[test]
fn only_the_name_itself_adds_a_tab_and_the_blank_to_its_right_folds_like_the_arrow() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    assert_eq!(view.handle(click_col(line, 6, 1000)), [Fx::NewTab { cwd: None }], "the last column of `main`");
    assert!(acts(view.handle(click_col(line, 7, 5000))).is_empty());
    assert!(!screen(&mut view, 20, 32).shows("◆ t1"), "the first column after the name folds the group");

    let line = screen(&mut view, 20, 32).line_of("▶ other");
    assert_eq!(view.handle(click_col(line, 7, 1000)), [Fx::Run(Cmd::NewTabIn { session: "other".into() })]);
    assert!(acts(view.handle(click_col(line, 8, 5000))).is_empty());
    assert!(screen(&mut view, 20, 32).shows("▼ other"));
}

#[test]
fn a_quick_click_in_the_other_part_of_the_row_is_a_first_click_and_not_a_double_click() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, 0, 1000));
    assert_eq!(view.handle(click_col(line, NAME_COL, 1100)), [Fx::Run(Cmd::NewTabIn { session: "other".into() })], "arrow, then name");

    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, NAME_COL, 1000));
    assert!(acts(view.handle(click_col(line, 0, 1100))).is_empty(), "name, then arrow: it only opens");
    assert!(screen(&mut view, 20, 32).shows("▼ other"));
}

#[test]
fn a_right_click_or_enter_in_between_makes_the_next_click_a_first_click() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, 0, 1000));
    view.handle(right_click(line));
    assert!(acts(view.handle(click_col(line, 0, 1100))).is_empty(), "the arrow again folds: it is not a double click that switches");
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, NAME_COL, 1000));
    view.handle(key(Key::Enter));
    assert_eq!(view.handle(click_col(line, NAME_COL, 1100)), [Fx::Run(Cmd::NewTabIn { session: "other".into() })]);
}

#[test]
fn with_a_hint_on_top_new_stays_on_the_last_row_and_the_clicks_land_on_the_rows_drawn() {
    let mut view = running(View::default(), 1);
    assert!(ask_for_a_group(&mut view, "-x").is_empty());
    for rows in 4..=9 {
        let shown = tree_screen(&mut view, rows, 32);
        assert!(shown.lines[0].contains("invalid group name"), "{rows} rows: {:?}", shown.lines);
        assert_eq!(shown.lines[rows - 1], "+ New", "{rows} rows");
        if shown.shows("▶ other") {
            let menu = opened_menu(&view.handle(right_click(shown.line_of("▶ other")))).expect("a menu");
            assert_eq!(menu.title, "other", "{rows} rows");
            assert!(ask_for_a_group(&mut view, "-x").is_empty());
        }
    }
    let rows = 6;
    tree_screen(&mut view, rows, 32);
    assert!(opened_menu(&view.handle(click_col(rows - 1, 0, 1000))).is_some_and(|spec| spec.dialog));
}

fn panes_of(ids: &[u32]) -> std::collections::BTreeMap<usize, Vec<zellij_plugin_kit::core::layout::PaneRef>> {
    let list = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let mut own = plugin(*id, URL);
            own.y = 1;
            (i, vec![own, terminal(10 + i as u32, 32, 0, i == 0)])
        })
        .collect();
    panes(list)
}

/// plugin `own` の view。`plugins` の plugin ペインが、順に各タブにある。
fn view_with(own: u32, plugins: &[u32]) -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    place(&mut view, "main", own, tabs(1), panes_of(plugins));
    fold_other(&mut view);
    view.handle(standard_sessions());
    view
}

#[test]
fn an_old_view_answers_the_one_that_sent_the_stale_content_and_not_the_one_that_made_it() {
    let mut a = view_with(9, &[9, 8, 7]);
    let mut b = view_with(8, &[9, 8]);
    let mut c = view_with(7, &[9, 8, 7]);
    let line = screen(&mut a, 20, 32).line_of("▶ other");
    let opened = a.handle(left_click(line, 1000));
    let line = screen(&mut a, 20, 32).line_of("▼ main");
    let folded = a.handle(click_col(line, 0, 5000));
    b.handle(folds_of(&opened));
    b.handle(folds_of(&folded));

    // c は、a の配信を受け取れないまま、自分で 3 回操作した
    let line = screen(&mut c, 20, 32).line_of("▶ other");
    c.handle(click_col(line, 0, 1000));
    let line = screen(&mut c, 20, 32).line_of("▼ main");
    c.handle(click_col(line, 0, 5000));
    let line = screen(&mut c, 20, 32).line_of("▶ main");
    c.handle(click_col(line, 0, 9000));

    // b に c が現れて、b が持っている（a が作った）内容を c に送る
    let resent = b.handle(Event::Panes(panes_of(&[9, 8, 7])));
    assert_eq!(pushed(&resent).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![7]]);
    let reply = c.handle(folds_of(&resent));
    assert_eq!(pushed(&reply).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]], "to the one that sent it, not to a");
    assert!(b.handle(folds_of(&reply)).is_empty(), "and nothing goes back");
    same_tree(&mut b, &mut c);
    assert!(screen(&mut b, 20, 32).shows("◆ t1"), "the newer state of c");
}

#[test]
fn content_that_came_from_the_view_itself_is_not_answered() {
    let mut view = view_with(9, &[9, 8]);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(left_click(line, 1000));
    let line = screen(&mut view, 20, 32).line_of("▼ other");
    view.handle(left_click(line, 5000));
    let older = Folds { seq: 1, from: 8, sender: 9, ..Default::default() };
    assert!(view.handle(Event::Ext(Incoming::Folds(older))).is_empty(), "sent by itself: no answer to itself");
}

#[test]
fn a_set_of_folds_that_nobody_ever_changed_does_not_override_the_state_of_a_view() {
    let (mut first, mut second) = pair();
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    second.handle(folds_of(&first.handle(left_click(line, 1000))));
    let untouched = Folds { seq: 0, from: 9, sender: 9, closed: names(&["main"]) };
    second.handle(Event::Ext(Incoming::Folds(untouched)));
    let shown = screen(&mut second, 20, 32);
    assert!(shown.shows("▼ main") && shown.shows("▼ other"), "{:?}", shown.lines);
}

#[test]
fn a_view_that_does_not_know_its_own_id_neither_shares_nor_answers() {
    let mut view = View::default();
    view.handle(Event::Panes(panes_of(&[8])));
    view.handle(Event::Tabs(tabs(1)));
    fold_other(&mut view);
    view.handle(standard_sessions());
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    assert!(pushed(&view.handle(left_click(line, 1000))).is_empty());
    let newer = Folds { seq: 5, from: 8, sender: 8, closed: names(&["main"]) };
    assert!(pushed(&view.handle(Event::Ext(Incoming::Folds(newer)))).is_empty(), "nothing is sent");
    let older = Folds { seq: 2, from: 8, sender: 8, ..Default::default() };
    assert!(view.handle(Event::Ext(Incoming::Folds(older))).is_empty(), "there is nobody to answer as");
}

#[test]
fn a_new_view_asks_the_others_by_sending_its_empty_content_and_is_caught_up_without_a_storm() {
    let mut old = view_with(9, &[9, 8]);
    let line = screen(&mut old, 20, 32).line_of("▶ other");
    old.handle(left_click(line, 1000));
    let line = screen(&mut old, 20, 32).line_of("▼ main");
    old.handle(click_col(line, 0, 5000));

    let mut fresh = View::default();
    fresh.handle(Event::Granted);
    let arrived = place(&mut fresh, "main", 8, tabs(1), panes_of(&[9, 8]));
    fresh.handle(standard_sessions());
    let asked = pushed(&arrived);
    assert_eq!(asked.iter().map(|(to, f)| (to.clone(), f.seq)).collect::<Vec<_>>(), [(vec![9], 0)]);
    let answer = old.handle(folds_of(&arrived));
    assert_eq!(pushed(&answer).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]]);
    assert!(fresh.handle(folds_of(&answer)).is_empty());
    same_tree(&mut old, &mut fresh);

    // 新しい view どうしは、空の内容を送り合っても何も返さない
    let mut one = View::default();
    let mut two = View::default();
    let from_one = place(&mut one, "main", 9, tabs(1), panes_of(&[9, 8]));
    let from_two = place(&mut two, "main", 8, tabs(1), panes_of(&[9, 8]));
    assert!(one.handle(folds_of(&from_two)).is_empty() && two.handle(folds_of(&from_one)).is_empty());
}

#[test]
fn folding_another_session_from_another_view_moves_a_selection_in_it_to_the_group_row() {
    let (mut first, mut second) = pair();
    let line = screen(&mut second, 20, 32).line_of("▶ other");
    let opened = second.handle(left_click(line, 1000));
    first.handle(folds_of(&opened));
    focus_top(&mut first);
    for _ in 0..6 {
        first.handle(press('j'));
    }
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("  ◆ remote"));
    let line = screen(&mut second, 20, 32).line_of("▼ other");
    let closed = second.handle(left_click(line, 5000));
    first.handle(folds_of(&closed));
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("▶ other"));
}

#[test]
fn an_arrow_then_two_name_clicks_add_one_tab_and_a_name_then_two_arrow_clicks_switch() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    assert!(acts(view.handle(click_col(line, 0, 1000))).is_empty());
    assert_eq!(acts(view.handle(click_col(line, NAME_COL, 1100))), [Fx::Run(Cmd::NewTabIn { session: "other".into() })]);
    assert!(acts(view.handle(click_col(line, NAME_COL, 1200))).is_empty(), "the second name click is the double click");

    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    assert_eq!(view.handle(click_col(line, NAME_COL, 1000)), [Fx::Run(Cmd::NewTabIn { session: "other".into() })]);
    assert!(acts(view.handle(click_col(line, 0, 1100))).is_empty());
    assert_eq!(
        acts(view.handle(click_col(line, 0, 1200))),
        [Fx::SwitchSession { name: "other".into() }],
        "the second arrow click is the double click"
    );
    assert!(screen(&mut view, 20, 32).shows("▶ other"), "its toggle was undone");
}

#[test]
fn adding_a_tab_by_the_name_ends_a_borrowed_focus_like_other_actions_that_move_it() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(click_col(line, NAME_COL, 1000)), vec![Fx::NewTab { cwd: None }, Fx::SetSelectable(false)]);
    assert!(view.handle(key(Key::Esc)).is_empty(), "the loan is over");
}

#[test]
fn every_group_is_open_until_the_user_folds_it_whichever_session_is_the_current_one() {
    for current in ["main", "other"] {
        let mut view = View::default();
        view.handle(Event::Granted);
        arrange(&mut view, 1);
        let groups = [("main", current == "main"), ("other", current == "other")];
        let first = view.handle(sessions(&groups, &[(if current == "main" { "other" } else { "main" }, &[(9, "remote")])]));
        assert!(saved(&first).is_empty(), "nothing is written down for a default: {first:?}");
        assert!(view.handle(sessions(&groups, &[(if current == "main" { "other" } else { "main" }, &[(9, "remote")])])).is_empty());
        let shown = screen(&mut view, 30, 32);
        assert!(shown.shows("▼ main") && shown.shows("▼ other") && !shown.shows("▶"), "{current} is the current one: {:?}", shown.lines);
        assert!(shown.shows("remote"), "the tabs of the other session are listed too: {:?}", shown.lines);
    }

    // 番号は動いていない。最初の操作が 1 になる
    let (mut a, mut b) = (View::default(), View::default());
    for (view, own) in [(&mut a, 9), (&mut b, 8)] {
        view.handle(Event::Granted);
        arrange_pair(view, own, 1);
        view.handle(standard_sessions());
    }
    let line = screen(&mut a, 20, 32).line_of("▼ other");
    assert_eq!(pushed(&a.handle(left_click(line, 1000)))[0].1.seq, 1);
}

#[test]
fn a_group_drawn_open_is_folded_by_a_toggle_and_a_folded_one_is_opened_and_each_change_is_saved() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    let folded = view.handle(click_col(line, 0, 1000));
    assert_eq!(saved(&folded), [fold("main", false)], "the current group goes to `closed`");
    let opened = view.handle(click_col(line, 0, 5000));
    assert_eq!(saved(&opened), [fold("main", true)]);

    let line = screen(&mut view, 20, 32).line_of("▶ other");
    let opened = view.handle(click_col(line, 0, 9000));
    assert_eq!(saved(&opened), [fold("other", true)]);
    let line = screen(&mut view, 20, 32).line_of("▼ other");
    let folded = view.handle(click_col(line, 0, 13000));
    assert_eq!(saved(&folded), [fold("other", false)]);

    // 何も変えないクリック（今のセッションの名前のクリックで、すでに開いている）は保存しない
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    assert!(saved(&view.handle(click_col(line, NAME_COL, 20000))).is_empty());
}

#[test]
fn adding_a_tab_to_a_folded_current_group_opens_it_and_the_group_a_tab_was_added_to_is_remembered_as_open() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(click_col(line, 0, 1000));
    let added = view.handle(click_col(line, NAME_COL, 5000));
    assert!(added.contains(&Fx::NewTab { cwd: None }));
    assert_eq!(saved(&added), [fold("main", true)]);

    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, NAME_COL, 9000));
    let done = Event::CmdDone { cmd: Cmd::NewTabIn { session: "other".into() }, result: Ok("5\n".into()) };
    let effects = view.handle(done);
    assert_eq!(saved(&effects), [fold("other", true)]);
}

#[test]
fn what_another_view_sent_is_adopted_without_being_saved_or_sent_on() {
    let (mut first, mut second) = pair();
    let line = screen(&mut first, 20, 32).line_of("▶ other");
    let opened = first.handle(left_click(line, 1000));
    assert_eq!(saved(&opened).len(), 1, "the view that was clicked saves");
    let adopted = second.handle(folds_of(&opened));
    assert!(adopted.is_empty(), "{adopted:?}");
    assert!(screen(&mut second, 20, 32).shows("▼ other"));
}

/// 保存済みの開き具合を、起動のとおり、グループが分かる前に渡す。
fn started_with(saved: SavedFolds, own: u32, plugins: &[u32]) -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    assert!(view.handle(Event::Ext(Incoming::SavedFolds(saved))).is_empty());
    place(&mut view, "main", own, tabs(1), panes_of(plugins));
    view
}

#[test]
fn the_saved_folds_are_the_starting_point_and_a_newer_state_from_the_session_wins() {
    let saved_folds = SavedFolds { closed: names(&["main"]) };
    let mut view = started_with(saved_folds.clone(), 9, &[9, 8]);
    let effects = view.handle(standard_sessions());
    assert!(saved(&effects).is_empty(), "the saved state is not written back: {effects:?}");
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..6], ["Groups", "▶ main", "", "▼ other", "  ◆ remote", ""], "{:?}", shown.lines);

    // 番号 0 の保存済みの内容は、番号 1 以上の配信に負ける
    let newer = Folds { seq: 1, from: 8, sender: 8, closed: names(&["other"]) };
    view.handle(Event::Ext(Incoming::Folds(newer)));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ main") && shown.shows("▶ other"), "{:?}", shown.lines);

    // 配信を採用したあとに、保存済みの内容は戻ってこない
    assert!(view.handle(Event::Ext(Incoming::SavedFolds(saved_folds.clone()))).is_empty());
    assert!(screen(&mut view, 20, 32).shows("▼ main"));

    // 保存済みの内容を採用しただけでは、番号は動かない（最初の操作が 1）
    let mut fresh = started_with(saved_folds, 9, &[9, 8]);
    fresh.handle(standard_sessions());
    let line = screen(&mut fresh, 20, 32).line_of("▶ main");
    assert_eq!(pushed(&fresh.handle(click_col(line, 0, 1000)))[0].1.seq, 1);
}

#[test]
fn a_view_that_acted_does_not_take_the_saved_folds_late() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(left_click(line, 1000));
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: names(&["main", "other"]) })));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ main") && shown.shows("▼ other"), "{:?}", shown.lines);
}

#[test]
fn after_moving_to_another_session_the_new_view_draws_the_same_groups_open_as_the_old_one() {
    let sessions_in = |current: &str| {
        let groups: Vec<(&str, bool)> = ["a", "b", "x"].iter().map(|name| (*name, *name == current)).collect();
        sessions(&groups, &[("a", &[(1, "t")]), ("b", &[(2, "t")]), ("x", &[(3, "t")])])
    };
    let marks = |view: &mut View| -> Vec<(String, bool)> {
        screen(view, 30, 32)
            .lines
            .iter()
            .filter_map(|l| l.strip_prefix("▼ ").map(|n| (n.to_string(), true)).or_else(|| l.strip_prefix("▶ ").map(|n| (n.to_string(), false))))
            .collect()
    };
    for closed_x in [false, true] {
        // グループ a の view。x を畳んだかどうかだけが違う
        let mut in_a = View::default();
        in_a.handle(Event::Granted);
        arrange(&mut in_a, 1);
        let mut written = SavedFolds::default();
        in_a.handle(sessions_in("a"));
        if closed_x {
            let line = screen(&mut in_a, 30, 32).line_of("▼ x");
            let toggled = saved(&in_a.handle(left_click(line, 1000)));
            assert_eq!(toggled, [fold("x", false)], "a toggle is written down");
            for (name, fold) in toggled {
                written.set_fold(&name, fold);
            }
        }
        let before = marks(&mut in_a);

        // セッションを b へ移した。新しい view は、a の view が書いた内容を読んで起動する
        let mut in_b = View::default();
        in_b.handle(Event::Granted);
        in_b.handle(Event::Ext(Incoming::SavedFolds(written)));
        arrange(&mut in_b, 1);
        in_b.handle(sessions_in("b"));
        assert_eq!(marks(&mut in_b), before, "closed x: {closed_x}");
        assert_eq!(before, [("a".to_string(), true), ("b".to_string(), true), ("x".to_string(), !closed_x)]);
    }
}

#[test]
fn a_group_that_was_folded_before_stays_folded_when_it_becomes_the_current_one_and_an_old_file_is_read_for_closed_only() {
    let mut view = View::default();
    view.handle(Event::Granted);
    // 古い形のファイルを、起動のとおりに読んで渡す（`open` と `visited` は読み捨てる）
    let old = r#"{"open":["a"],"closed":["b"],"visited":["a","b"]}"#;
    view.handle(Event::Ext(Incoming::SavedFolds(serde_json::from_str(old).unwrap())));
    arrange(&mut view, 1);
    let effects = view.handle(sessions(&[("a", false), ("b", true)], &[("a", &[(1, "t")])]));
    assert!(saved(&effects).is_empty(), "it is already decided: {effects:?}");
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..5], ["Groups", "▼ a", "  ◆ t", "", "▶ b"], "{:?}", shown.lines);
}

/// 保存済みの内容へ、view が頼んだ保存（差分）を、ファイルと同じように当てる。
fn apply_to_file(file: &mut SavedFolds, effects: &[Fx]) {
    for fx in effects {
        match fx {
            Fx::Ext(Outgoing::SetFold { name, fold }) => {
                file.set_fold(name, *fold);
            }
            Fx::Ext(Outgoing::ForgetFolds { names }) => {
                file.forget(names);
            }
            _ => {}
        }
    }
}

#[test]
fn double_clicking_the_arrow_restores_the_fold_it_had_before_the_first_click_and_switches() {
    let mut view = running(View::default(), 1);
    // `running` で `other` は畳まれている（保存済みの内容から）
    let mut file = SavedFolds { closed: names(&["other"]) };
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    let first = view.handle(click_col(line, 0, 1000));
    assert_eq!(saved(&first), [fold("other", true)]);
    apply_to_file(&mut file, &first);
    let second = view.handle(click_col(line, 0, 1100));
    assert_eq!(saved(&second), [fold("other", false)], "back to what it was before the first click");
    assert!(second.contains(&Fx::SwitchSession { name: "other".into() }));
    apply_to_file(&mut file, &second);
    assert_eq!(file, SavedFolds { closed: names(&["other"]) }, "the file is as if nothing was clicked");

    // 今のグループの矢印も、ダブルクリックで元の状態に戻る
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(click_col(line, 0, 1000));
    let second = view.handle(click_col(line, 0, 1100));
    assert_eq!(saved(&second), [fold("main", true)]);
    assert!(screen(&mut view, 20, 32).shows("▼ main"));
}

#[test]
fn names_that_a_scan_no_longer_lists_are_forgotten_in_memory_and_on_disk_and_a_recreated_session_starts_fresh() {
    let stored = SavedFolds { closed: names(&["gone", "gone2", "other"]) };
    let mut view = View::default();
    view.handle(Event::Granted);
    view.handle(Event::Ext(Incoming::SavedFolds(stored.clone())));
    arrange(&mut view, 1);
    // `SessionUpdate` では忘れない（権威のある一覧ではない）
    view.handle(session_update(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])]));
    // 1 回の走査では忘れない。続けて 2 回なかったときに、消えたと確かめる
    let first = view.handle(standard_sessions());
    assert!(!first.iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::ForgetFolds { .. }))));
    let effects = view.handle(standard_sessions());
    let forgotten: Vec<&Vec<String>> = effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::ForgetFolds { names }) => Some(names),
            _ => None,
        })
        .collect();
    assert_eq!(forgotten, [&vec!["gone".to_string(), "gone2".to_string()]]);
    let mut file = stored;
    apply_to_file(&mut file, &effects);
    assert_eq!(file, SavedFolds { closed: names(&["other"]) });
    assert!(screen(&mut view, 20, 32).shows("▶ other"), "what is still listed is kept");

    // 同じ名前で作り直しても、古い開き具合を引き継がない
    view.handle(sessions(&[("main", true), ("other", false), ("gone", false)], &[]));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ gone"), "{:?}", shown.lines);
    assert!(view.handle(sessions(&[("main", true), ("other", false), ("gone", false)], &[])).is_empty());
}

#[test]
fn a_changed_scan_is_pushed_to_the_other_views_and_they_show_it_without_waiting_for_their_own_scan() {
    let mut a = view_with(9, &[9, 8]);
    let mut b = view_with(8, &[9, 8]);
    let fresh = || sessions(&[("main", true), ("other", false), ("new", false)], &[("other", &[(9, "remote")])]);
    let effects = a.handle(fresh());
    let pushes: Vec<(Vec<u32>, String)> = effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Ext(Outgoing::Push { to, name: pipes::SESSIONS, json }) => Some((to.clone(), json.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(pushes.len(), 1);
    assert_eq!(pushes[0].0, [8]);
    // 同じ一覧の走査は配らない
    assert!(!a.handle(fresh()).iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::Push { name: pipes::SESSIONS, .. }))));

    // 受け取る側（走査の結果が戻ってくるのを待っていない view）は、`SessionUpdate` と同じに取り込む
    let (groups, tabs): (Vec<zellij_workspaces::core::model::Group>, std::collections::BTreeMap<String, Vec<zellij_workspaces::core::model::SessionTab>>) =
        serde_json::from_str(&pushes[0].1).expect("the pushed listing");
    b.handle(Event::Ext(Incoming::SessionPush { groups, tabs }));
    assert!(screen(&mut b, 20, 32).shows("▼ new"));
}

fn standard_sessions_echo() -> Ev {
    session_update(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])])
}

fn gone() -> Ev {
    sessions(&[("main", true)], &[])
}

fn forgot(effects: &[Fx]) -> bool {
    effects.iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::ForgetFolds { .. })))
}

#[test]
fn a_live_group_that_one_scan_misses_stays_as_it_was_and_nothing_is_forgotten() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, 0, 1000));
    let before = screen(&mut view, 20, 32).lines;
    assert!(before.iter().any(|l| l.contains("remote")));
    view.take_dirty();
    // 書き込み中のメタデータは、セッションがないように見える
    for (i, transient) in [gone(), gone()].into_iter().enumerate() {
        clock(&mut view, 1500 * i as u64);
        let effects = view.handle(transient);
        assert_eq!(screen(&mut view, 20, 32).lines, before, "the tree does not change");
        assert!(!view.take_dirty());
        assert!(effects.contains(&Fx::SetTimeout(1.5)), "a confirming scan is scheduled: {effects:?}");
        assert!(!forgot(&effects));
        assert!(!effects.iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::Push { name: pipes::SESSIONS, .. }))), "nothing is pushed to the others");
        // 予約した確かめの走査（1.5 秒後）では、生きている
        clock(&mut view, 1500 * (i as u64 + 1));
        assert_eq!(view.handle(Event::Timer), [refresh()], "the confirming scan is the extra timer");
        let effects = view.handle(standard_sessions());
        assert_eq!(screen(&mut view, 20, 32).lines, before);
        assert!(!forgot(&effects));
    }
    // 取り違えが続けて 2 回は起きない前提でも、2 回続けて消えなければ消えない（ここまでの 2 回は、間に生きている走査がある）
    view.handle(gone());
    view.handle(standard_sessions());
    view.handle(gone());
    assert!(screen(&mut view, 20, 32).shows("remote"));
}

#[test]
fn two_scans_in_a_row_that_agree_remove_a_group_and_a_second_pair_forgets_its_state() {
    // `other` は畳まれている（畳んだ印が、忘れる対象）
    let mut view = running(View::default(), 1);
    view.handle(gone());
    assert!(screen(&mut view, 20, 32).shows("▶ other"));
    let second = view.handle(gone());
    let shown = screen(&mut view, 20, 32);
    assert!(!shown.shows("other") && !shown.shows("remote"), "{:?}", shown.lines);
    assert!(forgot(&second), "the second scan that agrees also forgets the name: {second:?}");
    assert!(!second.contains(&Fx::SetTimeout(1.5)), "nothing is left to confirm");
}

#[test]
fn only_a_push_from_another_view_changes_the_groups_after_the_first_scan_and_a_push_may_remove_one() {
    let mut view = running(View::default(), 1);
    let group = |name: &str, current| zellij_workspaces::core::model::Group { name: name.into(), current };
    let push = |groups| Event::Ext(Incoming::SessionPush { groups, tabs: Default::default() });
    view.handle(push(vec![group("main", true), group("other", false), group("fresh", false)]));
    assert!(screen(&mut view, 20, 32).shows("▼ fresh"), "a new group from another view is shown at once");
    view.handle(push(vec![group("main", true)]));
    let shown = screen(&mut view, 20, 32);
    assert!(!shown.shows("other") && !shown.shows("fresh"), "the sender had confirmed it: {:?}", shown.lines);
}

#[test]
fn after_a_kill_the_extra_scan_confirms_the_removal() {
    let mut view = running(View::default(), 1);
    let done = Event::CmdDone { cmd: Cmd::KillSession { name: "other".into() }, result: Ok(String::new()) };
    clock(&mut view, 0);
    assert_eq!(view.handle(done), [refresh(), Fx::SetTimeout(1.5)]);
    let kept = view.handle(gone());
    assert!(screen(&mut view, 20, 32).shows("▶ other"), "one scan is not enough");
    assert!(!kept.contains(&Fx::SetTimeout(1.5)), "the kill already scheduled the confirming scan: {kept:?}");
    clock(&mut view, 1500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the only extra timer");
    view.handle(gone());
    assert!(!screen(&mut view, 20, 32).shows("other"));
    clock(&mut view, 7000);
    assert_eq!(without_asks(view.handle(Event::Timer)), [refresh(), Fx::SetTimeout(TICK_SECS)], "then the periodic chain goes on, once");
}

#[test]
fn forgetting_a_name_is_shared_with_the_other_views_and_a_later_toggle_does_not_bring_it_back() {
    let mut a = view_with(9, &[9, 8]);
    let mut b = view_with(8, &[9, 8]);
    // `other` は畳んである。a が `main` も畳んで、配る
    let line = screen(&mut a, 20, 32).line_of("▼ main");
    let folded = a.handle(click_col(line, 0, 1000));
    b.handle(folds_of(&folded));
    a.handle(standard_sessions_echo());
    b.handle(standard_sessions_echo());
    // a が 2 回の走査で、消えたと確かめて配る。b は、一覧の配信だけを受け取って（開き具合の配信は取りこぼして）、同じ一覧を走査する
    a.handle(gone());
    let confirmed = a.handle(gone());
    assert!(forgot(&confirmed));
    let (_, pruned) = pushed(&confirmed).pop().expect("the pruned folds are shared");
    assert!(!pruned.closed.contains("other") && pruned.closed.contains("main"), "{pruned:?}");
    let listing = confirmed
        .iter()
        .find_map(|fx| match fx {
            Fx::Ext(Outgoing::Push { name: pipes::SESSIONS, json, .. }) => Some(json.clone()),
            _ => None,
        })
        .expect("the confirmed listing is pushed");
    let (groups, tabs) = serde_json::from_str(&listing).unwrap();
    b.handle(Event::Ext(Incoming::SessionPush { groups, tabs }));
    b.handle(gone());
    let from_b = b.handle(gone());
    assert!(forgot(&from_b), "b prunes on its own scans even though its listing did not change: {from_b:?}");
    // b の次の操作が、忘れた名前を a に戻さない
    let line = screen(&mut b, 20, 32).line_of("▶ main");
    let toggled = b.handle(click_col(line, 0, 5000));
    let (_, sent) = pushed(&toggled).pop().expect("a push");
    assert!(!sent.closed.contains("other"), "{sent:?}");
    a.handle(folds_of(&toggled));
    // 同じ名前で作り直しても、どちらも古い開き具合を引き継がない
    a.handle(standard_sessions());
    b.handle(standard_sessions());
    assert!(screen(&mut a, 20, 32).shows("▼ other") && screen(&mut b, 20, 32).shows("▼ other"));
}

#[test]
fn right_after_a_rename_neither_the_new_names_update_nor_a_stale_scan_nor_the_old_name_in_the_kept_groups_shows_a_ghost() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Mode { session: Some("main".into()), keymap: Default::default() });
    let expected = ["Groups", "▼ home", "  ◆ t1", "  ◇ t2", "  ◇ t3", "", "▶ other"];
    let tree = |view: &mut View| screen(view, 20, 32);
    let check = |view: &mut View, step: &str| {
        let shown = tree(view);
        assert_eq!(shown.lines[..7], expected, "{step}: {:?}", shown.lines);
        assert!(!shown.shows("main") && shown.lines.iter().filter(|l| l.contains("◆ t1")).count() == 1, "{step}: {:?}", shown.lines);
    };
    // 名前を変えると、サーバーはすぐ新しい名前の `SessionUpdate` を配るが、最初の走査のあとは使わない
    view.handle(Event::Mode { session: Some("home".into()), keymap: Default::default() });
    check(&mut view, "mode");
    view.handle(session_update(&[("home", true), ("other", false)], &[("other", &[(9, "remote")])]));
    check(&mut view, "update");
    // メタデータはまだ古い名前を持っている（今のでないセッションとして載る）
    let tabs: &[(u64, &str)] = &[(1, "t1"), (2, "t2"), (3, "t3")];
    let stale = || sessions(&[("main", false), ("other", false)], &[("main", tabs), ("other", &[(9, "remote")])]);
    let effects = view.handle(stale());
    check(&mut view, "stale scan");
    assert!(!effects.contains(&Fx::SetTimeout(1.5)), "the old name is dropped, not kept for confirmation: {effects:?}");
    view.handle(stale());
    check(&mut view, "stale scan again");
    // 新しい名前を報告する走査。そのあと古い名前が戻っても、残されない
    view.handle(sessions(&[("home", true), ("other", false)], &[("other", &[(9, "remote")])]));
    check(&mut view, "good scan");
    view.handle(sessions(&[("home", true), ("other", false)], &[("other", &[(9, "remote")])]));
    check(&mut view, "second good scan");
}


#[test]
fn a_group_that_is_kept_while_its_removal_is_unconfirmed_keeps_its_fold_state() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(click_col(line, 0, 1000));
    let group = |name: &str, current| zellij_workspaces::core::model::Group { name: name.into(), current };
    let tab = zellij_workspaces::core::model::SessionTab { position: 0, tab_id: 9, name: "remote".into(), active: true, place: None };
    for _ in 0..3 {
        // 2 回の走査が見失っても、間に配られた一覧（生きている）があれば、続けて見失ったことにはならない
        let effects = view.handle(gone());
        assert!(!forgot(&effects));
        view.handle(Event::Ext(Incoming::SessionPush {
            groups: vec![group("main", true), group("other", false)],
            tabs: [("other".to_string(), vec![tab.clone()])].into(),
        }));
        let shown = screen(&mut view, 20, 32);
        assert!(shown.shows("▼ other") && shown.shows("remote"), "{:?}", shown.lines);
    }
}

fn pushes_sessions(effects: &[Fx]) -> bool {
    effects.iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::Push { name: pipes::SESSIONS, .. })))
}

#[test]
fn the_first_scan_of_a_new_view_is_not_pushed_so_it_cannot_remove_a_group_the_others_confirmed() {
    let mut confirmed = view_with(9, &[9, 8]);
    let mut newcomer = View::default();
    newcomer.handle(Event::Granted);
    place(&mut newcomer, "main", 8, tabs(1), panes_of(&[9, 8]));
    // 書き込み中のメタデータを読んで、`other` を見失った最初の走査
    let first = newcomer.handle(gone());
    assert!(!pushes_sessions(&first), "an unconfirmed scan is not sent: {first:?}");
    assert!(screen(&mut confirmed, 20, 32).shows("▶ other"));
    // 最初のあとの走査は、変わったときに配る
    let second = newcomer.handle(standard_sessions());
    assert!(pushes_sessions(&second));
}

#[test]
fn renaming_or_closing_a_tab_of_another_session_scans_now_and_once_more_a_little_later() {
    let mut view = running(View::default(), 1);
    for (i, cmd) in [Cmd::RenameTabIn { session: "other".into(), tab_id: 9, name: "n".into() }, Cmd::CloseTabIn { session: "other".into(), tab_id: 9 }]
        .into_iter()
        .enumerate()
    {
        clock(&mut view, 10_000 * i as u64);
        let effects = view.handle(Event::CmdDone { cmd, result: Ok(String::new()) });
        assert_eq!(effects, [refresh(), Fx::SetTimeout(1.5)]);
        clock(&mut view, 10_000 * i as u64 + 1500);
        assert_eq!(view.handle(Event::Timer), [refresh()], "the extra scan");
    }
}

/// 保存済みの場所（リポジトリ、linked worktree ならそのルート）。
type SavedPlace<'a> = (&'a str, Option<&'a str>);

/// 他のセッション `other` のタブ（タブ id、名前、保存済みの場所）を、場所を付けて走査したもの。
fn scan_with_places(tabs: &[(u64, &str, Option<SavedPlace>)]) -> Ev {
    let tabs = tabs
        .iter()
        .enumerate()
        .map(|(position, (tab_id, name, place))| SessionTab {
            position,
            tab_id: *tab_id,
            name: name.to_string(),
            active: position == 0,
            place: place.map(|(repo, worktree)| Place { repo: repo.into(), worktree: worktree.map(Into::into) }),
        })
        .collect();
    let group = |name: &str, current| Group { name: name.into(), current };
    let groups = vec![group("main", true), group("other", false)];
    Event::Ext(Incoming::SessionScan { groups, tabs: BTreeMap::from([("other".to_string(), tabs)]) })
}

/// 保存済みの、セッションごとのタブ（タブ id、リポジトリ、linked worktree）の場所。
type SessionPlaces<'a> = (&'a str, &'a [(u64, &'a str, Option<&'a str>)]);

fn saved_places(list: &[SessionPlaces]) -> Ev {
    let place = |repo: &str, worktree: Option<&str>| Place { repo: repo.into(), worktree: worktree.map(Into::into) };
    let session = |tabs: &[(u64, &str, Option<&str>)]| Repos { places: tabs.iter().map(|(id, repo, wt)| (*id, place(repo, *wt))).collect() };
    Event::Ext(Incoming::SavedPlaces(list.iter().map(|(name, tabs)| (name.to_string(), session(tabs))).collect()))
}

#[test]
fn another_sessions_tabs_are_drawn_under_their_repository_and_worktree_like_the_current_sessions() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    view.handle(scan_with_places(&[(7, "w1", Some(("/r/a", None))), (8, "w2", Some(("/r/a", Some("/t/x")))), (9, "loose", None)]));
    with_other_expanded(&mut view);
    let shown = screen(&mut view, 30, 32);
    let at = shown.lines.iter().position(|line| line == "▼ other").unwrap();
    // 今のセッションと同じ、リポジトリ → worktree → タブの形
    assert_eq!(shown.lines[2..6], ["  a", "    ◆ t1", "    ⎇ x", "      ◇ t2"]);
    assert_eq!(shown.lines[at..at + 7], ["▼ other", "  a", "    ◆ w1", "    ⎇ x", "      ◇ w2", "  other", "    ◇ loose"]);

    // 他のセッションのリポジトリと worktree の行は選べない（j / k で飛ばし、メニューも開かない）
    let line = shown.line_of("    ⎇ x");
    let below = shown.lines[at..].iter().position(|l| l == "    ⎇ x").map(|i| i + at).unwrap();
    assert_ne!(line, below);
    assert!(opened_menu(&view.handle(right_click(below))).is_none());
    assert!(opened_menu(&view.handle(right_click(at + 1))).is_none());
}

#[test]
fn a_restarted_view_groups_the_tabs_by_the_saved_places_until_the_daemon_tells_its_own() {
    // Zellij はセッションに入るたびに plugin を起動し直す。git に問い直すあいだも、前と同じ形で描く
    let mut view = View::default();
    view.handle(saved_places(&[("main", &[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]), ("other", &[(1, "/r/zzz", None)])]));
    view.handle(Event::Granted);
    arrange(&mut view, 1);
    view.handle(standard_sessions());
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..8], ["Groups", "▼ main", "  a", "    ◆ t1", "    ⎇ x", "      ◇ t2", "  other", "    ◇ t3"]);

    // daemon が配った内容が勝つ（それ以降、保存済みの内容は使わない）
    view.handle(repos(&[(3, "/r/b")]));
    view.handle(saved_places(&[("main", &[(1, "/r/a", None)])]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..6], ["Groups", "▼ main", "  b", "    ◇ t3", "  other", "    ◆ t1"]);
}

#[test]
fn the_saved_places_of_a_session_missing_from_two_scans_in_a_row_are_forgotten() {
    let forgotten = |effects: &[Fx]| -> Vec<String> {
        effects
            .iter()
            .flat_map(|fx| match fx {
                Fx::Ext(Outgoing::ForgetPlaces { names }) => names.clone(),
                _ => Vec::new(),
            })
            .collect()
    };
    let mut view = running(View::default(), 1);
    view.handle(saved_places(&[("main", &[(1, "/r/a", None)]), ("other", &[(9, "/r/o", None)]), ("gone", &[(1, "/r/g", None)])]));
    assert!(forgotten(&view.handle(standard_sessions())).is_empty(), "once is not enough");
    let effects = view.handle(standard_sessions());
    assert_eq!(forgotten(&effects), ["gone"]);
    assert!(!effects.iter().any(|fx| matches!(fx, Fx::Ext(Outgoing::ForgetFolds { .. }))), "it had no folds to forget");
    assert!(forgotten(&view.handle(standard_sessions())).is_empty(), "and only once");
}

#[test]
fn before_the_mode_tells_its_name_the_view_groups_its_tabs_by_the_places_saved_for_the_scanned_current_session() {
    let mut view = View::default();
    view.handle(saved_places(&[("main", &[(1, "/r/a", None)])]));
    view.handle(Event::Granted);
    let mut own = plugin(9, URL);
    own.y = 1;
    view.layout_mut().own_id = Some(9);
    view.handle(Event::Tabs(tabs(1)));
    view.handle(Event::Panes(panes(vec![(0, vec![own, terminal(10, 32, 0, true)]), (1, vec![terminal(11, 32, 0, false)])])));
    view.handle(standard_sessions());
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..4], ["Groups", "▼ main", "  a", "    ◆ t1"]);
}

#[test]
fn the_selection_band_is_only_for_the_time_the_focus_is_borrowed_and_every_loan_starts_at_the_current_tab() {
    let mut view = running(View::default(), 1);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "no band at first");
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"), "the loan starts at the current tab");
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◇ t2"));
    // Esc で返すと、選択は消える
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the band goes with the loan");
    // 次に借りるときは、前に選んでいた行ではなく、また今のタブの行から
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    // 操作でフォーカスが移ったときも消える
    view.handle(press('j'));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 1 }, Fx::SetSelectable(false)]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None);

    // 今のタブの帯と棒は、借りていなくても出る
    let shown = screen(&mut view, 20, 32);
    assert!(shown.raw[shown.line_of("t1")].contains('\u{258c}'));
}

#[test]
fn a_clicked_or_scrolled_row_is_forgotten_when_the_view_comes_to_the_front_and_the_pane_shows_the_current_tab_again() {
    let mut view = running(View::default(), 1);
    assert!(tree_screen(&mut view, 3, 32).shows("◆ t1"));
    // 押した行や、ホイールで動かした行（帯は出ない）に合わせて、表示は動く
    for _ in 0..3 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
    }
    let moved = tree_screen(&mut view, 3, 32);
    assert!(!moved.shows("◆ t1") && moved.selected_line().is_none(), "{:?}", moved.lines);
    // 別のタブへ移って戻ってくると、また今のタブの行が見える
    view.handle(Event::Tabs(tabs(2)));
    view.handle(Event::Tabs(tabs(1)));
    assert!(tree_screen(&mut view, 3, 32).shows("◆ t1"));
}

#[test]
fn scrolling_without_the_focus_moves_the_tree_by_one_row_per_notch_from_the_current_tab_and_stops_at_the_ends() {
    let rows = |view: &mut View| tree_screen(view, 3, 32).lines;
    let mut view = running(View::default(), 1);
    let mut seen = vec![rows(&mut view)];
    assert!(seen[0].iter().any(|l| l.contains("◆ t1")), "it starts at the current tab: {seen:?}");
    for _ in 0..8 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
        seen.push(rows(&mut view));
    }
    assert!(seen[1].iter().any(|l| l.contains("t2")) && !seen[1].iter().any(|l| l == "Groups"), "one notch, one row, no jump: {:?}", seen[1]);
    assert!(seen.windows(2).take(3).all(|w| w[0] != w[1]), "every notch moves the view until the end: {seen:?}");
    assert!(seen.last().unwrap().iter().any(|l| l.contains("other")) && seen[seen.len() - 1] == seen[seen.len() - 2], "it stops at the end");
    for _ in 0..10 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert!(rows(&mut view).iter().any(|l| l == "Groups"), "and back to the top");
}

/// 自分のペイン（9）に `own_focused`、端末 10 に `terminal_focused` のフォーカスがある配置。
fn focus_layout(own_focused: bool, terminal_focused: bool) -> Ev {
    let mut own = plugin(9, URL);
    (own.y, own.is_focused) = (1, own_focused);
    let alone = |id| vec![terminal(id, 32, 0, false)];
    Event::Panes(panes(vec![(0, vec![own, terminal(10, 32, 0, terminal_focused)]), (1, alone(11)), (2, alone(12))]))
}

#[test]
fn the_loan_ends_when_the_focus_moves_to_a_terminal_by_other_means_than_escape() {
    let mut view = running(View::default(), 1);
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    // `FocusSelf` の直後の、まだ端末にフォーカスがある `PaneUpdate` では終わらない
    assert!(view.handle(focus_layout(false, true)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    // サイドバーにフォーカスが移った。メニューなど、端末でないペインに移っても続ける
    assert!(view.handle(focus_layout(true, false)).is_empty());
    assert!(view.handle(focus_layout(false, false)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    // `ctrl+b h` / `l` や、別のペインのクリックで、端末にフォーカスが移った
    assert_eq!(view.handle(focus_layout(false, true)), [Fx::SetSelectable(false)]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the band goes too");
    assert!(view.handle(key(Key::Esc)).is_empty(), "the loan is over");
    assert!(view.handle(focus_layout(false, true)).is_empty(), "and it does not end twice");
}

#[test]
fn borrowing_a_collapsed_sidebar_tells_the_other_views_it_is_open() {
    let (mut first, mut second) = pair();
    first.handle(Event::Sidebar(SidebarCmd::Collapse));
    second.handle(sidebar_told(r#"{"collapsed":true}"#));
    let effects = focus(&mut first);
    assert_eq!(sidebar_saved(&effects), [false]);
    let pushed = sidebar_pushed(&effects);
    assert_eq!(pushed, [(vec![8], r#"{"collapsed":false}"#.to_string())]);
    assert_eq!(second.handle(sidebar_told(&pushed[0].1)), [Fx::SetCollapsed(false)]);
    assert!(screen(&mut second, 20, 32).shows("Groups"));
}

#[test]
fn without_a_selection_a_short_pane_scrolls_to_the_current_tab_in_every_view() {
    for active in 1..=3u64 {
        let mut view = running(View::default(), active);
        let shown = tree_screen(&mut view, 3, 32);
        assert!(shown.lines.iter().any(|line| line.contains(&format!("◆ t{active}"))), "tab {active}: {:?}", shown.lines);
        assert_eq!(shown.selected_line(), None);
    }
    // 今のタブのグループが畳まれていれば、そのグループの行が見える
    let mut view = running(View::default(), 3);
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(click_col(line, 0, 1000));
    let shown = tree_screen(&mut view, 3, 32);
    assert!(shown.shows("▶ main"), "{:?}", shown.lines);
}

#[test]
fn a_loan_started_right_after_escape_is_not_ended_by_the_stale_pane_update_of_the_old_one() {
    let mut view = running(View::default(), 1);
    focus(&mut view);
    view.handle(focus_layout(true, false));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    // Esc の `PaneUpdate` が届く前に、もう一度借りる。古いレイアウトでは、まだサイドバーにフォーカスがある
    focus(&mut view);
    // 古い `PaneUpdate`（端末にフォーカス）が届いても、新しい借りは続く
    assert!(view.handle(focus_layout(false, true)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    // サイドバーにフォーカスが移ってから端末へ移ったときは、終わる
    view.handle(focus_layout(true, false));
    assert_eq!(view.handle(focus_layout(false, true)), [Fx::SetSelectable(false)]);
}
