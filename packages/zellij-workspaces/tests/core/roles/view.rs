mod agents;
mod list_machine;
mod machine;
mod paint;
mod spacing;
mod survey;

use std::collections::BTreeMap;

use crate::common::{arrange, clock, focus, focus_top, is_ask, running, screen, session_update, sessions, standard_sessions, tree_screen, URL};
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::{PaneRef, TabRef};
use zellij_plugin_kit::core::popup::{Kind, MenuResult, MenuSpec, Out, PopupState};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{
    assert_effects, choose, left_click, opened_menu, panes, place, plugin, press, right_click, tab, tabs, terminal,
};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Branch, Fold, Folds, Place, Repos, SavedFolds, SavedSidebar};
use zellij_workspaces::core::roles::view::{View, FOLD_CLOSED, FOLD_COLS, FOLD_OPEN};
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

/// 自分の操作で開き具合を変えたとして保存を頼まれた、（リポジトリのルートのパス、開いたか）。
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
    Event::Ext(Incoming::Repos(Repos { places: list.iter().map(|(id, repo)| (*id, place(repo))).collect(), ..Default::default() }))
}

fn badges(source: &str, tabs: &[(u64, &str)]) -> Ev {
    Event::Ext(Incoming::Badges(Badges {
        source: source.into(),
        tabs: tabs.iter().map(|(id, glyph)| (*id, glyph.to_string())).collect::<BTreeMap<_, _>>(),
        bar: String::new(),
    }))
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
    // サーバーが持つ古い一覧かもしれない
    view.handle(session_update(&[("main", true), ("stale", false)], &[("stale", &[(1, "x")])]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty));
    view.take_dirty();
    view.handle(standard_sessions());
    assert!(view.take_dirty());
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▌· t1") && !shown.shows("stale"), "the scan lets the tree be drawn: {:?}", shown.lines);

    // 最初の走査のあとは、`SessionUpdate` は使わない（自分の走査のほうが新しい）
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
fn the_tree_is_drawn_only_when_the_scan_the_tabs_and_the_name_of_the_current_session_are_all_there() {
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
    assert_eq!(shown.lines[..4], ["▌· t1", "· t2", "· t3", ""], "{:?}", shown.lines);
    assert!(!shown.shows("fresh") && !shown.shows("remote"), "neither the session nor another session is a row: {:?}", shown.lines);
}

#[test]
fn a_failed_scan_starts_the_tree_from_the_last_update_and_waits_when_there_is_none() {
    let mut view = View::default();
    view.handle(Event::Tabs(tabs(1)));
    assert!(view.handle(Event::Ext(Incoming::SessionScanFailed)).is_empty());
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "nothing to draw from");
    view.handle(session_update(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "an update alone is not enough");
    view.handle(Event::Ext(Incoming::SessionScanFailed));
    assert!(screen(&mut view, 20, 32).shows("▌· t1"), "the failure lets the last update stand in");
}

#[test]
fn a_scan_without_the_current_session_still_draws_the_tabs_of_the_current_session() {
    let mut view = running(View::default(), 1);
    // 作ったばかりのセッションは、走査が読むメタデータにまだない
    view.handle(sessions(&[("other", false)], &[("other", &[(9, "remote")])]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..4], ["▌· t1", "· t2", "· t3", ""], "{:?}", shown.lines);
    view.handle(session_update(&[], &[]));
    assert!(screen(&mut view, 20, 32).shows("▌· t1"), "also for an update with nothing in it");
}

#[test]
fn nothing_is_drawn_until_the_sessions_are_known_and_then_the_whole_tree_appears_at_once() {
    let mut view = View::default();
    arrange(&mut view, 1);
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "no tab rows and no `(no tabs)`");
    view.handle(Event::Tabs(tabs(2)));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty), "a tab update alone draws nothing");

    // 何も描いていないので、押しても動いても何も起きない
    for event in [left_click(0, 1000), left_click(19, 1100), right_click(1), Event::Mouse(Mouse::ScrollDown), key(Key::Enter), press('j'), press('m')] {
        assert!(acts(view.handle(event.clone())).is_empty(), "{event:?}");
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None);

    view.take_dirty();
    view.handle(standard_sessions());
    assert!(view.take_dirty());
    let shown = tree_screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..3], ["· t1", "▌· t2", "· t3"], "{:?}", shown.lines);
    assert!(shown.lines[3..].iter().all(String::is_empty), "only the tabs of the current session: {:?}", shown.lines);
}

#[test]
fn after_the_first_scan_the_scans_ask_for_no_redraw_since_only_the_current_session_is_drawn() {
    let mut view = running(View::default(), 1);
    let before = screen(&mut view, 20, 32).lines;
    view.take_dirty();
    for scan in [
        standard_sessions(),
        sessions(&[("main", true), ("other", false)], &[("other", &[(9, "renamed")])]),
        sessions(&[("main", true), ("other", false), ("new", false)], &[]),
    ] {
        view.handle(scan);
        assert!(!view.take_dirty(), "another session is not drawn");
        assert_eq!(screen(&mut view, 20, 32).lines, before);
    }
}

#[test]
fn a_failed_command_shows_the_reason_and_the_next_key_clears_it() {
    let mut view = running(View::default(), 1);
    view.handle(Event::CmdDone { cmd: Cmd::GitRoot { cwd: "/w".into() }, result: Err("exit 1: zellij is gone".into()) });
    assert!(screen(&mut view, 20, 60).shows("exit 1: zellij is gone"));
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 60).shows("zellij is gone"));
}

#[test]
fn the_tree_lists_only_the_tabs_of_the_current_session_with_the_active_tab_marked() {
    let view = &mut running(View::default(), 1);
    let shown = tree_screen(view, 20, 32);
    // リポジトリが分からないタブは、枝なしで並ぶ。行の頭は状態の印（Claude がいなければ `·`）、今のタブは左端が棒
    assert_eq!(shown.lines[..3], ["▌· t1", "· t2", "· t3"]);
    assert_eq!(shown.lines.len(), 20);
    assert!(shown.lines[3..].iter().all(String::is_empty), "no group rows, no other session and no `+ New`: {:?}", shown.lines);
}

#[test]
fn the_main_checkout_tabs_of_a_repository_are_parents_and_its_worktree_tabs_hang_under_them_where_the_first_tab_is() {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    // タブ 1（今のタブ）は `/r/a` の linked worktree、タブ 3 はそのメインのチェックアウト、タブ 2 はリポジトリの外
    view.handle(places(&[(1, "/r/a", Some("/t/x")), (3, "/r/a", None)]));
    let shown = screen(&mut view, 20, 32);
    // 一覧が空でも、今のセッション（`Mode` の名前）で描く。まとまりは最初のタブ（タブ 1）の場所に出て、親が先、子があと
    assert_eq!(shown.lines[..4], ["· a · t3 ▾", "▌  └─ · x · t1", "· t2", ""], "{:?}", shown.lines);
    // メインのチェックアウトのタブしかないリポジトリは、まとまらず、畳む印もない
    view.handle(places(&[(1, "/r/a", None), (3, "/r/a", None)]));
    assert_eq!(screen(&mut view, 20, 32).lines[..4], ["▌· a · t1", "· t2", "· a · t3", ""]);
}

#[test]
fn repositories_with_the_same_name_are_told_apart_by_their_parent_directory() {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(sessions(&[], &[]));
    view.handle(repos(&[(1, "/x/app"), (2, "/y/app")]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..2], ["▌· app (x) · t1", "· app (y) · t2"], "{:?}", shown.lines);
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
    assert_eq!(screen(&mut view, 20, 32).line("t2"), "· t2");
}

#[test]
fn an_empty_session_list_without_a_current_session_draws_nothing() {
    let mut view = View::default();
    view.handle(Event::Tabs(tabs(1)));
    view.handle(sessions(&[], &[]));
    assert!(screen(&mut view, 20, 32).lines.iter().all(String::is_empty));
}

#[test]
fn a_click_selects_a_tab_and_a_double_click_goes_to_it() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(left_click(line, 1000)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the band is only for the time the focus is borrowed");
    assert_eq!(view.handle(left_click(line, 1100)), [Fx::FocusTab { position: 1 }]);
    assert!(view.handle(left_click(line, 1100 + 401)).is_empty(), "a click after the double-click time is a first click");
}

#[test]
fn the_branch_row_of_a_parent_is_not_a_stop_of_its_own_and_scrolling_moves_between_the_tab_rows() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Ext(Incoming::Repos(Repos {
        places: [(1, Place { repo: "/r/a".into(), worktree: None }), (2, Place { repo: "/r/a".into(), worktree: Some("/t/x".into()) })].into(),
        branches: [("/r/a".into(), Branch { name: "main".into(), ahead: 0, behind: 0 })].into(),
    })));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..5], ["▌· a · t1 ▾", "▌  main", "  └─ · x · t2", "· t3", ""], "{:?}", shown.lines);
    // 空の行を押しても、何も起きない
    assert!(view.handle(left_click(10, 1000)).is_empty());
    assert!(screen(&mut view, 20, 32).selected.is_empty());

    // 選択の帯が出るのは、フォーカスを借りているあいだ（借りた直後は今のタブの行）。親の帯は、ブランチの行にも続く
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected, [0, 1]);
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected, [2], "the branch row is skipped");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected, [3]);
    for _ in 0..5 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert_eq!(screen(&mut view, 20, 32).selected, [0, 1]);
}

/// リポジトリとリンクした worktree を、タブ id ごとに知らせる。`worktree` が `None` ならメインのチェックアウト。
fn places(list: &[(u64, &str, Option<&str>)]) -> Ev {
    let place = |repo: &str, worktree: Option<&str>| zellij_workspaces::core::model::Place { repo: repo.into(), worktree: worktree.map(Into::into) };
    Event::Ext(Incoming::Repos(Repos { places: list.iter().map(|(id, repo, worktree)| (*id, place(repo, *worktree))).collect(), ..Default::default() }))
}

#[test]
fn a_worktree_tab_hangs_under_the_main_checkout_tab_of_its_repository() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x"))]));
    let shown = screen(&mut view, 20, 32);
    // 親はリポジトリ名、子は worktree の名前（ブランチが分からないうち）。タブ名が違えば ` · <タブ名>` を添える
    assert_eq!(shown.lines[..4], ["▌· a · t1 ▾", "  └─ · x · t2", "· t3", ""]);
}

#[test]
fn m_on_a_parent_or_a_worktree_tab_opens_its_menu_and_the_worktree_tabs_menu_opens_a_tab_there() {
    let mut view = with_worktree();
    screen(&mut view, 20, 32);
    focus_top(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· a · t1 ▾"));
    let parent_menu = opened_menu(&view.handle(press('m'))).expect("m opens the menu of the parent tab");
    assert_eq!(parent_menu.title, "t1");
    assert_eq!(labels(&parent_menu), ["New tab", "Rename", "Close", "New worktree", "Open worktree...", "Collapse"]);
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  └─ · x · t2"));
    let worktree_menu = opened_menu(&view.handle(press('m'))).expect("m opens the menu of the worktree tab");
    assert_eq!(worktree_menu.title, "t2");
    assert_eq!(labels(&worktree_menu), ["Switch", "New tab", "Rename", "Close", "Delete worktree checkout..."]);
    let result = choose(&worktree_menu, "New tab", None).unwrap();
    assert_effects(view.handle(Event::MenuResult(result)), vec![Fx::NewTab { cwd: Some("/t/x".into()) }, Fx::SetSelectable(false)]);
    // 右クリックでも同じメニュー
    assert_eq!(labels(&menu_at(&mut view, "t2")), ["Switch", "New tab", "Rename", "Close", "Delete worktree checkout..."]);
}

#[test]
fn the_menus_follow_herdr_for_a_main_checkout_tab_a_worktree_tab_and_a_tab_outside_any_repository() {
    let mut view = with_worktree();
    // 今のタブ（メインのチェックアウト）には Switch がなく、worktree の子があるので Collapse が付く
    let main = menu_at(&mut view, "t1");
    assert_eq!((main.title.as_str(), labels(&main)), ("t1", vec!["New tab", "Rename", "Close", "New worktree", "Open worktree...", "Collapse"]));
    // linked worktree の中のタブには、最後に Delete worktree checkout... が付く
    assert_eq!(labels(&menu_at(&mut view, "t2")), ["Switch", "New tab", "Rename", "Close", "Delete worktree checkout..."]);
    // リポジトリの分からないタブには New tab がない
    assert_eq!(labels(&menu_at(&mut view, "t3")), ["Switch", "Rename", "Close"]);
    // 空の行にはメニューがない
    assert!(opened_menu(&view.handle(right_click(10))).is_none());
}

#[test]
fn folding_a_repository_moves_a_selection_on_a_hidden_worktree_tab_to_its_parent_tab() {
    let mut view = with_worktree();
    screen(&mut view, 20, 32);
    focus_top(&mut view);
    // メニューを先に開いておき（右クリックは親のタブの行を選ぶ）、選択を子の行へ動かしてから畳む
    let menu = menu_at(&mut view, "t1");
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  └─ · x · t2"));
    view.handle(Event::MenuResult(choose(&menu, "Collapse", None).unwrap()));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· a · t1 ▸"));
    // 外の行の選択は、そのまま
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("· t3"));
}

#[test]
fn a_folded_repository_keeps_the_active_worktree_tab_as_its_last_child_and_a_selection_on_a_hidden_one_goes_to_the_parent() {
    let mut view = running(View::default(), 1);
    // タブ 1（今のタブ）とタブ 3 は `/r/a` の linked worktree、タブ 2 はメインのチェックアウト（親）
    view.handle(places(&[(1, "/r/a", Some("/t/x")), (2, "/r/a", None), (3, "/r/a", Some("/t/y"))]));
    assert_eq!(screen(&mut view, 20, 32).lines[..3], ["· a · t2 ▾", "▌  ├─ · x · t1", "  └─ · y · t3"]);
    focus(&mut view);
    // 親のメニューを開いて（親が選ばれる）から、選択を隠れる子（タブ 3）へ動かして畳む
    let menu = menu_at(&mut view, "t2");
    view.handle(press('j'));
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  └─ · y · t3"));
    view.handle(Event::MenuResult(choose(&menu, "Collapse", None).unwrap()));
    let shown = screen(&mut view, 20, 32);
    // 今のタブは隠れず、最後の子（`└─`）になる。隠れた子にあった選択は、親へ移る
    assert_eq!(shown.lines[..3], ["· a · t2 ▸", "▌  └─ · x · t1", ""], "{:?}", shown.lines);
    assert_eq!(shown.selected_line(), Some("· a · t2 ▸"));
    // 見えている子（今のタブ）には、そのまま移れる
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌  └─ · x · t1"));
}

#[test]
fn j_and_k_move_through_the_selectable_rows_and_enter_acts_on_the_selected_one() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    focus_top(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("· t2"));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 1 }, Fx::SetSelectable(false)]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the focus went back, and so did the selection");
    focus(&mut view);
    for _ in 0..4 {
        view.handle(press('k'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"), "it stops at the first row");
    for _ in 0..9 {
        view.handle(key(Key::Down));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("· t3"), "and at the last");
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 2 }, Fx::SetSelectable(false)]);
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
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x")), (3, "/r/b", None)]));
    // 選ぶと、その行が木の領域に見えるところまでスクロールする
    focus(&mut view);
    for _ in 0..12 {
        view.handle(key(Key::Down));
    }
    // t3 のメニュー（メインのチェックアウトの 6 項目）は 10 行。それが収まる高さから
    for rows in 10..19 {
        let line_of_last = screen(&mut view, rows, 32).line_of("t3");
        let Some(Fx::OpenPopup { line, height, .. }) = view.handle(right_click(line_of_last)).into_iter().next() else {
            panic!("no popup")
        };
        // ペインの先頭（y = 1）から数えて、押した行のところに開くか、収まらなければ下端をペインの下端に合わせる
        assert!(line >= 1 && line + height <= 1 + rows, "{rows} rows: the menu is at {line}, {height} high");
        assert!(line == 1 + line_of_last || line + height == 1 + rows, "{rows} rows: at the row, or ending where the sidebar ends: {line}, {height}");
    }
}

#[test]
fn the_menu_of_a_background_tab_can_switch_rename_and_close_and_the_active_tab_has_no_switch() {
    let mut view = running(View::default(), 1);
    assert_eq!(labels(&menu_at(&mut view, "t2")), ["Switch", "Rename", "Close"]);
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["Rename", "Close"]);
    assert_eq!(pick(&mut view, "t2", "Switch", None), [Fx::FocusTab { position: 1 }]);
    assert_eq!(pick(&mut view, "t2", "Rename", Some("docs")), [Fx::RenameTab { tab_id: 2, name: "docs".into() }]);
    assert_eq!(pick(&mut view, "t2", "Close", None), [Fx::CloseTab { tab_id: 2 }]);
}

#[test]
fn closing_the_active_tab_first_moves_to_the_tab_used_before_it() {
    let mut view = running(View::default(), 2);
    view.handle(Event::Tabs(tabs(3)));
    view.handle(Event::Tabs(tabs(1)));
    assert_effects(pick(&mut view, "t1", "Close", None), vec![Fx::FocusTab { position: 2 }, Fx::CloseTab { tab_id: 1 }]);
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
fn a_new_tab_is_offered_on_a_tab_whose_repository_is_known_and_opens_in_its_checkout() {
    let mut view = running(View::default(), 1);
    assert!(!labels(&menu_at(&mut view, "t1")).contains(&"New tab"));
    view.handle(repos(&[(1, "/work/proj")]));
    // worktree の子がないので、Collapse は付かない
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["New tab", "Rename", "Close", "New worktree", "Open worktree..."]);
    assert_eq!(pick(&mut view, "t1", "New tab", None), [Fx::NewTab { cwd: Some("/work/proj".into()) }]);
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
    assert!(screen(&mut second, 20, 32).shows("t1"));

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
    assert!(screen(&mut second, 20, 32).shows("t1"));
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
    assert!(screen(&mut first, 20, 32).shows("t1") && screen(&mut second, 20, 32).shows("t1"));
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
    assert_eq!(labels(&menu_at(&mut view, "t1")), ["New tab", "Rename", "Close", "Delete worktree checkout..."]);
    assert_eq!(pick(&mut view, "t1", "New tab", None), [Fx::NewTab { cwd: Some("/t/x".into()) }]);
    // メインのチェックアウトのタブは、これまでどおりリポジトリに開く
    assert_eq!(pick(&mut view, "t2", "New tab", None), [Fx::NewTab { cwd: Some("/r/a".into()) }]);
}

fn job(src: &str, repo: &str, branch: &str) -> Job {
    Job { src: src.into(), repo: repo.into(), branch: branch.into() }
}

fn done(view: &mut View, cmd: Cmd, result: Result<&str, &str>) -> Vec<Fx> {
    view.handle(Event::CmdDone { cmd, result: result.map(str::to_string).map_err(str::to_string) })
}

fn new_worktree(view: &mut View, menu: &MenuSpec, branch: &str) -> Vec<Fx> {
    let result = choose(menu, "New worktree", Some(branch)).expect("an input item");
    view.handle(Event::MenuResult(result))
}

#[test]
fn new_worktree_from_a_main_checkout_tab_runs_the_steps_and_opens_a_tab() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None)]));
    let menu = menu_at(&mut view, "t1");
    let item = menu.items.iter().find(|item| item.label == "New worktree").expect("the item");
    assert_eq!(item.kind, zellij_plugin_kit::core::popup::Kind::Input { prefill: String::new() });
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
    let menu = menu_at(&mut view, "t1");
    assert_eq!(new_worktree(&mut view, &menu, "feat"), [Fx::Run(Cmd::WorktreeList { job, path: "/h/.worktrees/a/feat".into() })]);
}

#[test]
fn new_worktree_and_open_worktree_from_the_menu_of_a_tab_act_on_that_tabs_checkout_not_the_active_tabs() {
    let mut view = running(View::default(), 1);
    // 今のタブ 1 は `/r/a`、タブ 2 は `/r/b` のメインのチェックアウト
    view.handle(places(&[(1, "/r/a", None), (2, "/r/b", None)]));
    let menu = menu_at(&mut view, "t2");
    assert_eq!(new_worktree(&mut view, &menu, "feat"), [Fx::Run(Cmd::Home { job: job("/r/b", "/r/b", "feat") })]);
    let menu = menu_at(&mut view, "t2");
    assert_eq!(open_worktree(&mut view, &menu), [Fx::Run(Cmd::ListWorktrees { repo: "/r/b".into() })]);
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
        // worktree から作っても（`ctrl+b G`）、置き場所はメインのリポジトリの名前で決まる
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
    // 入力は、今のタブの行の高さに開く（今のタブが先頭の行でなくても）
    let mut view = with_background_parent();
    let active = screen(&mut view, 20, 32).line_of("t1");
    assert_eq!(active, 1);
    let effects = view.handle(Event::Sidebar(SidebarCmd::NewWorktree));
    let Some(Fx::OpenPopup { line, .. }) = effects.iter().find(|fx| matches!(fx, Fx::OpenPopup { .. })) else { panic!("{effects:?}") };
    assert_eq!(*line, 1 + active, "the sidebar starts one row down");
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
        let menu = menu_at(&mut view, "t1");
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

/// `with_worktree` と逆に、今のタブ 1 が worktree `/t/x` の中にあり、タブ 2 がメインのチェックアウト（今のタブでない親）。
/// 木は `· a · t2 ▾`、`▌  └─ · x · t1`、`· t3`。
fn with_background_parent() -> View {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", Some("/t/x")), (2, "/r/a", None)]));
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

/// worktree `x` の中のタブ 2 のメニューから `Delete worktree checkout...` を選んで確かめる。そのあとの効果。
fn delete_x(view: &mut View) -> Vec<Fx> {
    let menu = menu_at(view, "t2");
    let confirm = confirmation(view, &menu, "Delete worktree checkout...");
    view.handle(Event::MenuResult(choose(&confirm, "Delete", None).unwrap()))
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
    let delete = "Delete worktree checkout...";
    assert!(!labels(&menu_at(&mut view, "t1")).contains(&delete), "a tab on the main checkout");
    assert!(!labels(&menu_at(&mut view, "t3")).contains(&delete), "a tab outside any repository");
    assert!(labels(&menu_at(&mut view, "t2")).contains(&delete), "a tab in the worktree");
}

#[test]
fn a_tab_in_a_worktree_offers_delete_worktree_checkout_right_below_close_from_a_click_or_a_key_alike() {
    let mut view = with_worktree();
    let tab_menu = menu_at(&mut view, "t2");
    assert_eq!(labels(&tab_menu), ["Switch", "New tab", "Rename", "Close", "Delete worktree checkout..."]);
    let from_click = confirmation(&mut view, &tab_menu, "Delete worktree checkout...");
    // キーで開いたメニューからも、同じ確認
    focus(&mut view);
    view.handle(press('j'));
    let key_menu = opened_menu(&view.handle(press('m'))).expect("the menu of the selected tab");
    let from_key = confirmation(&mut view, &key_menu, "Delete worktree checkout...");
    assert_eq!(from_click, from_key);
    assert_eq!(from_click.title, "Delete worktree checkout x?", "it names the worktree, not the tab");
}

#[test]
fn deleting_asks_first_then_removes_without_force() {
    let mut view = with_worktree();
    let menu = menu_at(&mut view, "t2");
    let confirm = confirmation(&mut view, &menu, "Delete worktree checkout...");
    assert_eq!(confirm.title, "Delete worktree checkout x?");
    assert_eq!(confirm.notes, ["Removes x and closes the panes inside it.", "The branch stays; ignored files are deleted."]);
    assert_eq!(labels(&confirm), ["Cancel", "Delete"], "Cancel comes first");
    let result = choose(&confirm, "Delete", None).unwrap();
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
    let menu = menu_at(&mut view, "feature");
    let confirm = confirmation(&mut view, &menu, "Delete worktree checkout...");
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

/// 列を指定したクリック。左の余白（1 桁）、状態の印と空白（2 桁）のあと、名前は列 3 から。親の行の畳む印は、最後の `FOLD_COLS` 桁。
fn click_col(line: usize, col: usize, at_ms: u64) -> Ev {
    Event::Mouse(Mouse::LeftClick { line, col, at_ms })
}

const NAME_COL: usize = 4;

#[test]
fn clicking_the_fold_marker_of_a_parent_tab_hides_its_worktree_tabs_and_clicking_again_shows_them() {
    let mut view = with_worktree();
    let line = screen(&mut view, 20, 32).line_of("t1");
    // 印の上（最後の桁）
    assert!(acts(view.handle(click_col(line, 31, 1000))).is_empty());
    let folded = screen(&mut view, 20, 32);
    // リポジトリのないタブは畳めないので、そのまま出る
    assert_eq!(folded.lines[..3], ["▌· a · t1 ▸", "· t3", ""], "{:?}", folded.lines);
    // 印の前の空白（`FOLD_COLS` 桁の 1 桁目）も、印と同じ
    assert!(acts(view.handle(click_col(line, 32 - FOLD_COLS, 5000))).is_empty());
    assert_eq!(screen(&mut view, 20, 32).lines[..4], ["▌· a · t1 ▾", "  └─ · x · t2", "· t3", ""]);
    // そのすぐ左は、畳まない
    view.handle(click_col(line, 32 - FOLD_COLS - 1, 9000));
    assert!(screen(&mut view, 20, 32).shows("t2"), "the column left of the marker is the name's");
}

#[test]
fn two_quick_clicks_on_the_fold_marker_fold_and_unfold_each_saved_and_neither_goes_to_the_tab() {
    let mut view = with_worktree();
    let mut file = SavedFolds::default();
    let line = screen(&mut view, 20, 32).line_of("t1");
    let first = view.handle(click_col(line, 31, 1000));
    assert_eq!(saved(&first), [fold("/r/a", false)]);
    apply_to_file(&mut file, &first);
    assert!(screen(&mut view, 20, 32).line("t1").ends_with(FOLD_CLOSED));
    // 印にはダブルクリックの意味がない。2 回目も開閉するだけ
    let second = view.handle(click_col(line, 31, 1100));
    assert!(acts(second.clone()).is_empty(), "{second:?}");
    assert_eq!(saved(&second), [fold("/r/a", true)]);
    apply_to_file(&mut file, &second);
    assert!(screen(&mut view, 20, 32).shows("t2"));
    assert_eq!(file, SavedFolds::default(), "the file is as if nothing was clicked");
}

#[test]
fn a_double_click_on_the_name_of_a_parent_tab_goes_to_it_and_does_not_fold_it() {
    let mut view = with_background_parent();
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(acts(view.handle(click_col(line, NAME_COL, 1000))).is_empty(), "a first click only selects");
    assert_eq!(acts(view.handle(click_col(line, NAME_COL, 1100))), [Fx::FocusTab { position: 1 }], "the double click goes to the tab");
    assert!(screen(&mut view, 20, 32).line("t2").ends_with(FOLD_OPEN), "the name is not the marker");
}

#[test]
fn a_marker_then_two_name_clicks_go_to_the_tab_once_and_a_name_then_two_marker_clicks_only_fold_and_unfold() {
    let goes = |effects: &[Fx]| effects.iter().any(|fx| matches!(fx, Fx::FocusTab { .. }));
    let mut view = with_background_parent();
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(acts(view.handle(click_col(line, 31, 1000))).is_empty());
    assert!(acts(view.handle(click_col(line, NAME_COL, 1100))).is_empty(), "the marker is not the first click of a double click");
    assert!(goes(&view.handle(click_col(line, NAME_COL, 1200))), "the second name click is the double click");

    let mut view = with_background_parent();
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(acts(view.handle(click_col(line, NAME_COL, 1000))).is_empty());
    assert!(!goes(&view.handle(click_col(line, 31, 1100))));
    assert!(screen(&mut view, 20, 32).line("t2").ends_with(FOLD_CLOSED));
    assert!(!goes(&view.handle(click_col(line, 31, 1200))), "the second marker click toggles again");
    assert!(screen(&mut view, 20, 32).line("t2").ends_with(FOLD_OPEN));
}

#[test]
fn a_marker_click_between_two_name_clicks_makes_the_second_a_first_click_again() {
    // 名前、印、名前と素早く押しても、印のクリックが間に入れば、2 回目の名前のクリックはダブルクリックではない
    let mut view = with_background_parent();
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(acts(view.handle(click_col(line, NAME_COL, 1000))).is_empty());
    view.handle(click_col(line, 31, 1100));
    assert!(acts(view.handle(click_col(line, NAME_COL, 1200))).is_empty(), "no move after name, marker, name");
    assert!(screen(&mut view, 20, 32).line("t2").ends_with(FOLD_CLOSED), "the marker folded it");
}

#[test]
fn a_click_at_the_right_edge_of_a_parents_branch_row_selects_the_tab_and_does_not_fold() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Ext(Incoming::Repos(Repos {
        places: [(1, Place { repo: "/r/a".into(), worktree: None }), (2, Place { repo: "/r/a".into(), worktree: Some("/t/x".into()) })].into(),
        branches: [("/r/a".into(), Branch { name: "main".into(), ahead: 0, behind: 0 })].into(),
    })));
    focus(&mut view);
    view.handle(press('j'));
    let shown = screen(&mut view, 20, 32);
    let branch = shown.line_of("main");
    assert_eq!((branch, shown.selected.as_slice()), (1, &[2][..]), "{:?}", shown.lines);
    // ブランチの行は、鍵はタブと同じでも畳む印を持たない。右端を押すと、タブを選ぶだけ
    // 間を空けて押す（同じタブの素早い 2 回は、タブへ移るダブルクリック）
    for (i, col) in [31, 32 - FOLD_COLS].into_iter().enumerate() {
        assert!(acts(view.handle(click_col(branch, col, 1000 + i as u64 * 10000))).is_empty(), "column {col}");
        let shown = screen(&mut view, 20, 32);
        assert!(shown.shows("t2") && shown.line("t1").ends_with(FOLD_OPEN), "column {col}: {:?}", shown.lines);
        assert_eq!(shown.selected, [0, 1], "column {col}: the tab and its branch row");
    }
    // 同じ桁でも、親の行なら畳む
    view.handle(click_col(0, 31, 90000));
    assert!(!screen(&mut view, 20, 32).shows("t2"));
}

#[test]
fn the_menu_of_a_parent_tab_collapses_and_then_offers_expand_which_opens_it_again() {
    let mut view = with_worktree();
    let menu = menu_at(&mut view, "t1");
    assert_eq!(labels(&menu), ["New tab", "Rename", "Close", "New worktree", "Open worktree...", "Collapse"]);
    let folded = view.handle(Event::MenuResult(choose(&menu, "Collapse", None).unwrap()));
    assert_eq!(saved(&folded), [fold("/r/a", false)]);
    assert!(acts(folded).is_empty());
    assert_eq!(screen(&mut view, 20, 32).lines[..2], ["▌· a · t1 ▸", "· t3"]);
    let menu = menu_at(&mut view, "t1");
    assert_eq!(labels(&menu), ["New tab", "Rename", "Close", "New worktree", "Open worktree...", "Expand"], "the label follows the fold");
    assert_eq!(menu.items[5].id, "toggle_fold", "the same item");
    let opened = view.handle(Event::MenuResult(choose(&menu, "Expand", None).unwrap()));
    assert_eq!(saved(&opened), [fold("/r/a", true)]);
    assert_eq!(screen(&mut view, 20, 32).lines[..3], ["▌· a · t1 ▾", "  └─ · x · t2", "· t3"]);
}

#[test]
fn only_a_main_checkout_tab_with_worktree_tabs_offers_collapse() {
    let toggles = |spec: &MenuSpec| spec.items.iter().any(|item| item.label == "Collapse" || item.label == "Expand");
    let mut view = running(View::default(), 1);
    // どちらもメインのチェックアウトで、worktree のタブはまだない
    view.handle(places(&[(1, "/r/a", None), (2, "/r/b", None)]));
    assert!(!toggles(&menu_at(&mut view, "t1")) && !toggles(&menu_at(&mut view, "t2")));
    // `/r/a` の worktree にタブ 3 が入ると、`/r/a` の親だけが畳める。worktree のタブ自身は畳めない
    view.handle(places(&[(1, "/r/a", None), (2, "/r/b", None), (3, "/r/a", Some("/t/x"))]));
    assert!(toggles(&menu_at(&mut view, "t1")));
    assert!(!toggles(&menu_at(&mut view, "t2")) && !toggles(&menu_at(&mut view, "t3")));
}

#[test]
fn a_click_on_a_tab_row_is_not_split_by_column() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(click_col(line, 0, 1000)).is_empty());
    assert_eq!(view.handle(click_col(line, NAME_COL, 1100)), [Fx::FocusTab { position: 1 }]);
}

#[test]
fn in_a_short_pane_the_selected_row_stays_visible_and_the_rows_answer_to_clicks() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Tabs(many_tabs(6, 1)));
    view.handle(places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x")), (3, "/r/b", None)]));
    focus(&mut view);
    for rows in 2..=8 {
        for _ in 0..12 {
            view.handle(key(Key::Down));
        }
        let shown = tree_screen(&mut view, rows, 32);
        assert_eq!(shown.lines.len(), rows);
        assert_eq!(shown.selected_line(), Some("· t6"), "{rows} rows: {:?}", shown.lines);
        let menu = opened_menu(&view.handle(right_click(shown.line_of("t6")))).unwrap_or_else(|| panic!("{rows} rows"));
        assert_eq!(menu.title, "t6", "{rows} rows: the click lands on the row that is drawn");
    }
}

#[test]
fn with_a_hint_on_top_the_clicks_land_on_the_rows_drawn() {
    let mut view = running(View::default(), 1);
    // 今のタブのリポジトリが分からないので、`ctrl+b G` はヒントだけを出す（ヒントは木の領域の先頭に固定される）
    let hint = |view: &mut View| assert!(view.handle(Event::Sidebar(SidebarCmd::NewWorktree)).is_empty());
    for rows in 2..=8 {
        hint(&mut view);
        let shown = tree_screen(&mut view, rows, 32);
        assert!(shown.lines[0].contains("no repository known"), "{rows} rows: {:?}", shown.lines);
        // 見えている行のどれを押しても、描かれた行のメニューが開く（押すとヒントは消えるので、出し直す）
        for tab in ["t1", "t2", "t3"].into_iter().filter(|tab| shown.shows(tab)) {
            hint(&mut view);
            let shown = tree_screen(&mut view, rows, 32);
            let menu = opened_menu(&view.handle(right_click(shown.line_of(tab)))).unwrap_or_else(|| panic!("{rows} rows: {tab}"));
            assert_eq!(menu.title, tab, "{rows} rows: {:?}", shown.lines);
        }
        hint(&mut view);
        assert!(view.handle(right_click(0)).is_empty(), "{rows} rows: the hint has no menu");
    }
}

/// タブ 1 と 2 は `/r/a`（タブ 2 は linked worktree `/t/x` の中）、タブ 3 は `/r/b`。畳めるのは `/r/a`（タブ 1 の行）だけ。
fn two_repos() -> Ev {
    places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x")), (3, "/r/b", None)])
}

/// `count` 個のタブ（`t1` から）。`active` が今のタブ。
fn many_tabs(count: u64, active: u64) -> Vec<TabRef> {
    (1..=count).map(|id| tab(id as usize - 1, id, &format!("t{id}"), id == active)).collect()
}

/// 4 つのタブ。
fn tabs4(active: u64) -> Vec<TabRef> {
    many_tabs(4, active)
}

/// 4 つのタブの、畳める 2 つのリポジトリ。タブ 1（親）と 2（linked worktree `/t/x`）は `/r/a`、タブ 3（親）と 4（`/t/y`）は `/r/b`。
/// 開き具合の名前は、それぞれのルートのパス。
fn two_groups() -> Ev {
    places(&[(1, "/r/a", None), (2, "/r/a", Some("/t/x")), (3, "/r/b", None), (4, "/r/b", Some("/t/y"))])
}

/// 畳んで見えるリポジトリ（`two_groups` の `a` はタブ 1 の行、`b` はタブ 3 の行で見る）。
fn folded_of(view: &mut View) -> Vec<&'static str> {
    let shown = screen(view, 20, 32);
    [("a", "t1"), ("b", "t3")].into_iter().filter(|(_, tab)| shown.line(tab).ends_with(FOLD_CLOSED)).map(|(repo, _)| repo).collect()
}

fn arrange_pair(view: &mut View, own: u32, active: u64) {
    let (mut a, mut b) = (plugin(9, URL), plugin(8, URL));
    (a.y, b.y) = (1, 1);
    place(
        view,
        "main",
        own,
        tabs4(active),
        panes(vec![
            (0, vec![a, terminal(10, 32, 0, true)]),
            (1, vec![b, terminal(11, 32, 0, false)]),
            (2, vec![terminal(12, 32, 0, false)]),
        ]),
    );
}

/// タブ 1 の view（plugin 9）とタブ 2 の view（plugin 8）。どちらも、もう片方の存在を知っていて、`two_groups` の木を描く。
fn pair() -> (View, View) {
    let (mut first, mut second) = (View::default(), View::default());
    for (view, own, active) in [(&mut first, 9, 1), (&mut second, 8, 1)] {
        view.handle(Event::Granted);
        arrange_pair(view, own, active);
        view.handle(standard_sessions());
        view.handle(two_groups());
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

/// タブ `tab` の行（親）の右端の畳む印を押す。
fn toggle(view: &mut View, tab: &str, at_ms: u64) -> Vec<Fx> {
    let line = screen(view, 20, 32).line_of(tab);
    view.handle(click_col(line, 31, at_ms))
}

#[test]
fn what_one_view_folds_or_opens_is_saved_by_its_root_sent_to_the_others_and_shown_the_same_there() {
    let (mut first, mut second) = pair();
    assert!(pushed(&first.handle(Event::Timer)).is_empty(), "nothing has changed yet");
    let folded = toggle(&mut first, "t1", 1000);
    assert_eq!(acts(folded.clone()), []);
    assert_eq!(saved(&folded), [fold("/r/a", false)], "the name is the root of the repository");
    let sent = pushed(&folded);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.clone(), sent[0].1.seq, sent[0].1.closed.clone()), (vec![8], 1, names(&["/r/a"])));
    assert!(second.handle(folds_of(&folded)).is_empty(), "the receiver does not send it back, and does not save it either");
    assert_eq!(folded_of(&mut second), ["a"]);
    let shown = screen(&mut second, 20, 32);
    assert!(!shown.shows("t2") && shown.shows("t4"), "{:?}", shown.lines);

    // 受け取った側の操作も、そこから先の番号で配る
    let back = toggle(&mut second, "t3", 9000);
    let sent = pushed(&back);
    assert_eq!(sent.len(), 1);
    assert_eq!((sent[0].0.clone(), sent[0].1.seq, sent[0].1.closed.clone()), (vec![9], 2, names(&["/r/a", "/r/b"])));
    first.handle(folds_of(&back));
    assert_eq!(folded_of(&mut first), ["a", "b"]);
    let opened = toggle(&mut first, "t1", 13000);
    assert_eq!(saved(&opened), [fold("/r/a", true)]);
    second.handle(folds_of(&opened));
    assert!(screen(&mut second, 20, 32).shows("t2"));
}

#[test]
fn an_older_set_of_folds_is_ignored_and_the_same_content_is_not_sent_twice() {
    let (mut first, mut second) = pair();
    let older = folds_of(&toggle(&mut first, "t1", 1000));
    let newer = folds_of(&toggle(&mut first, "t3", 5000));
    second.handle(newer);
    second.handle(older);
    assert_eq!(folded_of(&mut second), ["a", "b"], "the older one did not take over");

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
    let folded = toggle(&mut second, "t1", 1000);
    first.handle(folds_of(&folded));
    assert!(screen(&mut first, 20, 32).is_blank(), "it is still collapsed");
    first.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_eq!(folded_of(&mut first), ["a"]);
}

fn same_tree(first: &mut View, second: &mut View) {
    let (a, b) = (screen(first, 20, 32), screen(second, 20, 32));
    assert_eq!(a.lines, b.lines, "both views draw the same tree");
}

#[test]
fn two_views_that_change_things_at_the_same_time_end_with_the_same_tree_and_the_answer_does_not_bounce() {
    let (mut first, mut second) = pair();
    let from_first = toggle(&mut first, "t1", 1000);
    let from_second = toggle(&mut second, "t3", 1000);

    let answer = first.handle(folds_of(&from_second));
    let replies = pushed(&answer);
    assert_eq!(replies.iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]], "the loser is answered, and only the loser");
    assert!(second.handle(folds_of(&from_first)).is_empty(), "the one that wins is simply adopted, with no answer");
    assert!(second.handle(folds_of(&answer)).is_empty(), "the one who adopts the answer says nothing more");
    assert!(first.handle(folds_of(&answer)).is_empty(), "the same content is not answered");
    same_tree(&mut first, &mut second);
    assert_eq!(folded_of(&mut second), ["a"]);
}

#[test]
fn a_view_that_missed_a_push_is_brought_up_to_date_by_the_answer_to_its_own_change() {
    let (mut first, mut second) = pair();
    toggle(&mut first, "t1", 1000);
    toggle(&mut first, "t3", 5000);
    // second は、どちらの配信も受け取れなかった
    let from_second = toggle(&mut second, "t1", 1000);
    let answer = first.handle(folds_of(&from_second));
    assert_eq!(pushed(&answer).len(), 1);
    assert!(second.handle(folds_of(&answer)).is_empty());
    same_tree(&mut first, &mut second);
    assert_eq!(folded_of(&mut second), ["a", "b"], "it took the newer state");
}

#[test]
fn folding_a_repository_in_another_view_moves_a_selection_on_a_hidden_worktree_tab_to_its_parent_tab() {
    let (mut first, mut second) = pair();
    focus_top(&mut first);
    first.handle(press('j'));
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("  └─ · x · t2"));
    let folded = toggle(&mut second, "t1", 1000);
    first.handle(folds_of(&folded));
    assert_eq!(screen(&mut first, 20, 32).selected_line(), Some("▌· a · t1 ▸"), "also when another view folds it");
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

/// plugin `own` の view。`plugins` の plugin ペインが、順に各タブにある。木は `two_groups` のもの。
fn view_with(own: u32, plugins: &[u32]) -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    place(&mut view, "main", own, tabs4(1), panes_of(plugins));
    view.handle(standard_sessions());
    view.handle(two_groups());
    view
}

#[test]
fn an_old_view_answers_the_one_that_sent_the_stale_content_and_not_the_one_that_made_it() {
    let mut a = view_with(9, &[9, 8, 7]);
    let mut b = view_with(8, &[9, 8]);
    let mut c = view_with(7, &[9, 8, 7]);
    let folded_a = toggle(&mut a, "t1", 1000);
    let folded_b = toggle(&mut a, "t3", 5000);
    b.handle(folds_of(&folded_a));
    b.handle(folds_of(&folded_b));

    // c は、a の配信を受け取れないまま、自分で 3 回操作した
    toggle(&mut c, "t1", 1000);
    toggle(&mut c, "t3", 5000);
    toggle(&mut c, "t3", 9000);

    // b に c が現れて、b が持っている（a が作った）内容を c に送る
    let resent = b.handle(Event::Panes(panes_of(&[9, 8, 7])));
    assert_eq!(pushed(&resent).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![7]]);
    let reply = c.handle(folds_of(&resent));
    assert_eq!(pushed(&reply).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]], "to the one that sent it, not to a");
    assert!(b.handle(folds_of(&reply)).is_empty(), "and nothing goes back");
    same_tree(&mut b, &mut c);
    assert_eq!(folded_of(&mut b), ["a"], "the newer state of c");
}

#[test]
fn content_that_came_from_the_view_itself_is_not_answered() {
    let mut view = view_with(9, &[9, 8]);
    toggle(&mut view, "t1", 1000);
    toggle(&mut view, "t1", 5000);
    let older = Folds { seq: 1, from: 8, sender: 9, ..Default::default() };
    assert!(view.handle(Event::Ext(Incoming::Folds(older))).is_empty(), "sent by itself: no answer to itself");
}

#[test]
fn a_set_of_folds_that_nobody_ever_changed_does_not_override_the_state_of_a_view() {
    let (mut first, mut second) = pair();
    second.handle(folds_of(&toggle(&mut first, "t3", 1000)));
    let untouched = Folds { seq: 0, from: 9, sender: 9, closed: names(&["/r/a"]) };
    second.handle(Event::Ext(Incoming::Folds(untouched)));
    assert_eq!(folded_of(&mut second), ["b"]);
}

#[test]
fn a_view_that_does_not_know_its_own_id_neither_shares_nor_answers() {
    let mut view = View::default();
    view.handle(Event::Panes(panes_of(&[8])));
    view.handle(Event::Tabs(tabs4(1)));
    view.handle(standard_sessions());
    view.handle(two_groups());
    let effects = toggle(&mut view, "t1", 1000);
    assert!(pushed(&effects).is_empty() && saved(&effects).is_empty(), "{effects:?}");
    assert_eq!(folded_of(&mut view), ["a"], "it still folds for itself");
    let newer = Folds { seq: 5, from: 8, sender: 8, closed: names(&["/r/b"]) };
    assert!(pushed(&view.handle(Event::Ext(Incoming::Folds(newer)))).is_empty(), "nothing is sent");
    let older = Folds { seq: 2, from: 8, sender: 8, ..Default::default() };
    assert!(view.handle(Event::Ext(Incoming::Folds(older))).is_empty(), "there is nobody to answer as");
}

#[test]
fn a_new_view_asks_the_others_by_sending_its_empty_content_and_is_caught_up_without_a_storm() {
    let mut old = view_with(9, &[9, 8]);
    toggle(&mut old, "t1", 1000);
    toggle(&mut old, "t3", 5000);

    let mut fresh = View::default();
    fresh.handle(Event::Granted);
    let arrived = place(&mut fresh, "main", 8, tabs4(1), panes_of(&[9, 8]));
    fresh.handle(standard_sessions());
    fresh.handle(two_groups());
    let asked = pushed(&arrived);
    assert_eq!(asked.iter().map(|(to, f)| (to.clone(), f.seq)).collect::<Vec<_>>(), [(vec![9], 0)]);
    let answer = old.handle(folds_of(&arrived));
    assert_eq!(pushed(&answer).iter().map(|(to, _)| to.clone()).collect::<Vec<_>>(), [vec![8]]);
    assert!(fresh.handle(folds_of(&answer)).is_empty());
    same_tree(&mut old, &mut fresh);
    assert_eq!(folded_of(&mut fresh), ["a", "b"]);

    // 新しい view どうしは、空の内容を送り合っても何も返さない
    let mut one = View::default();
    let mut two = View::default();
    let from_one = place(&mut one, "main", 9, tabs(1), panes_of(&[9, 8]));
    let from_two = place(&mut two, "main", 8, tabs(1), panes_of(&[9, 8]));
    assert!(one.handle(folds_of(&from_two)).is_empty() && two.handle(folds_of(&from_one)).is_empty());
}

#[test]
fn every_repository_is_open_until_the_user_folds_it_and_nothing_is_saved_for_the_default() {
    let mut view = View::default();
    view.handle(Event::Granted);
    arrange(&mut view, 1);
    view.handle(Event::Tabs(tabs4(1)));
    let mut effects = view.handle(standard_sessions());
    effects.extend(view.handle(two_groups()));
    assert!(saved(&effects).is_empty() && pushed(&effects).is_empty(), "nothing is written down for a default: {effects:?}");
    let shown = screen(&mut view, 20, 32);
    assert!(shown.line("t1").ends_with(FOLD_OPEN) && shown.line("t3").ends_with(FOLD_OPEN), "{:?}", shown.lines);
    assert!(!shown.shows(FOLD_CLOSED) && shown.shows("t2") && shown.shows("t4"), "{:?}", shown.lines);
}

#[test]
fn a_repository_drawn_open_is_folded_by_a_toggle_and_opened_again_and_only_a_change_is_saved() {
    let mut view = with_worktree();
    assert_eq!(saved(&toggle(&mut view, "t1", 1000)), [fold("/r/a", false)]);
    assert_eq!(saved(&toggle(&mut view, "t1", 5000)), [fold("/r/a", true)]);
    // 何も変えないクリック（名前のクリック、子のタブのクリック）は保存しない
    let line = screen(&mut view, 20, 32).line_of("t1");
    assert!(saved(&view.handle(click_col(line, NAME_COL, 20000))).is_empty());
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(saved(&view.handle(left_click(line, 30000))).is_empty());
}

#[test]
fn what_another_view_sent_is_adopted_without_being_saved_or_sent_on() {
    let (mut first, mut second) = pair();
    let folded = toggle(&mut first, "t1", 1000);
    assert_eq!(saved(&folded).len(), 1, "the view that was clicked saves");
    let adopted = second.handle(folds_of(&folded));
    assert!(adopted.is_empty(), "{adopted:?}");
    assert_eq!(folded_of(&mut second), ["a"]);
}

/// 保存済みの開き具合を、起動のとおり、木が分かる前に渡す。
fn started_with(saved: SavedFolds, own: u32, plugins: &[u32]) -> View {
    let mut view = View::default();
    view.handle(Event::Granted);
    assert!(view.handle(Event::Ext(Incoming::SavedFolds(saved))).is_empty());
    place(&mut view, "main", own, tabs4(1), panes_of(plugins));
    view
}

#[test]
fn the_saved_folds_are_the_starting_point_and_a_newer_state_from_the_session_wins() {
    let saved_folds = SavedFolds { closed: names(&["/r/a"]) };
    let mut view = started_with(saved_folds.clone(), 9, &[9, 8]);
    let mut effects = view.handle(standard_sessions());
    effects.extend(view.handle(two_groups()));
    assert!(saved(&effects).is_empty(), "the saved state is not written back: {effects:?}");
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..4], ["▌· a · t1 ▸", "· b · t3 ▾", "  └─ · y · t4", ""], "the repository saved by its root is folded: {:?}", shown.lines);

    // 番号 0 の保存済みの内容は、番号 1 以上の配信に負ける
    let newer = Folds { seq: 1, from: 8, sender: 8, closed: names(&["/r/b"]) };
    view.handle(Event::Ext(Incoming::Folds(newer)));
    assert_eq!(folded_of(&mut view), ["b"]);

    // 配信を採用したあとに、保存済みの内容は戻ってこない
    assert!(view.handle(Event::Ext(Incoming::SavedFolds(saved_folds.clone()))).is_empty());
    assert_eq!(folded_of(&mut view), ["b"]);

    // 保存済みの内容を採用しただけでは、番号は動かない（最初の操作が 1）
    let mut fresh = started_with(saved_folds, 9, &[9, 8]);
    fresh.handle(standard_sessions());
    fresh.handle(two_groups());
    assert_eq!(pushed(&toggle(&mut fresh, "t1", 1000))[0].1.seq, 1);
}

#[test]
fn a_saved_fold_that_arrives_late_moves_a_selection_on_a_hidden_worktree_tab_to_its_parent_tab() {
    let mut view = running(View::default(), 1);
    view.handle(two_repos());
    focus(&mut view);
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  └─ · x · t2"));
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: names(&["/r/a"]) })));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· a · t1 ▸"));
}

#[test]
fn a_view_that_acted_does_not_take_the_saved_folds_late() {
    let mut view = running(View::default(), 1);
    view.handle(Event::Tabs(tabs4(1)));
    view.handle(two_groups());
    toggle(&mut view, "t3", 1000);
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: names(&["/r/a"]) })));
    assert_eq!(folded_of(&mut view), ["b"]);
}

#[test]
fn after_moving_to_another_session_the_new_view_folds_the_same_repositories_as_the_old_one() {
    for closed_b in [false, true] {
        // セッション main の view。b を畳んだかどうかだけが違う
        let mut in_main = running(View::default(), 1);
        in_main.handle(Event::Tabs(tabs4(1)));
        in_main.handle(two_groups());
        let mut written = SavedFolds::default();
        if closed_b {
            let toggled = saved(&toggle(&mut in_main, "t3", 1000));
            assert_eq!(toggled, [fold("/r/b", false)], "a toggle is written down");
            for (name, fold) in toggled {
                written.set_fold(&name, fold);
            }
        }
        let before = folded_of(&mut in_main);

        // セッションを移した。新しい view は、前の view が書いた内容を読んで起動する（同じリポジトリのタブがある）
        let mut moved = View::default();
        moved.handle(Event::Granted);
        moved.handle(Event::Ext(Incoming::SavedFolds(written)));
        place(&mut moved, "next", 9, tabs4(1), panes_of(&[9]));
        moved.handle(sessions(&[("main", false), ("next", true)], &[]));
        moved.handle(two_groups());
        assert_eq!(folded_of(&mut moved), before, "closed b: {closed_b}");
        assert_eq!(before, if closed_b { vec!["b"] } else { vec![] });
    }
}

#[test]
fn an_old_folds_file_is_read_for_what_was_closed_only_and_folds_that_repository() {
    let mut view = View::default();
    view.handle(Event::Granted);
    // 古い形のファイルを、起動のとおりに読んで渡す（`open` と `visited` は読み捨てる）
    let old = r#"{"open":["/r/b"],"closed":["/r/a"],"visited":["/r/a","/r/b"]}"#;
    view.handle(Event::Ext(Incoming::SavedFolds(serde_json::from_str(old).unwrap())));
    arrange(&mut view, 1);
    view.handle(Event::Tabs(tabs4(1)));
    let mut effects = view.handle(standard_sessions());
    effects.extend(view.handle(two_groups()));
    assert!(saved(&effects).is_empty(), "it is already decided: {effects:?}");
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..4], ["▌· a · t1 ▸", "· b · t3 ▾", "  └─ · y · t4", ""], "{:?}", shown.lines);
}

/// 保存済みの内容へ、view が頼んだ保存（差分）を、ファイルと同じように当てる。
fn apply_to_file(file: &mut SavedFolds, effects: &[Fx]) {
    for fx in effects {
        if let Fx::Ext(Outgoing::SetFold { name, fold }) = fx {
            file.set_fold(name, *fold);
        }
    }
}

fn standard_sessions_echo() -> Ev {
    session_update(&[("main", true), ("other", false)], &[("other", &[(9, "remote")])])
}

/// 保存済みの、セッションごとのタブ（タブ id、リポジトリ、linked worktree）の場所。
type SessionPlaces<'a> = (&'a str, &'a [(u64, &'a str, Option<&'a str>)]);

fn saved_places(list: &[SessionPlaces]) -> Ev {
    let place = |repo: &str, worktree: Option<&str>| Place { repo: repo.into(), worktree: worktree.map(Into::into) };
    let session = |tabs: &[(u64, &str, Option<&str>)]| Repos { places: tabs.iter().map(|(id, repo, wt)| (*id, place(repo, *wt))).collect(), ..Default::default() };
    Event::Ext(Incoming::SavedPlaces(list.iter().map(|(name, tabs)| (name.to_string(), session(tabs))).collect()))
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
    assert_eq!(shown.lines[..3], ["▌· a · t1 ▾", "  └─ · x · t2", "· t3"]);

    // daemon が配った内容が勝つ（それ以降、保存済みの内容は使わない）
    view.handle(repos(&[(3, "/r/b")]));
    view.handle(saved_places(&[("main", &[(1, "/r/a", None)])]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines[..3], ["▌· t1", "· t2", "· b · t3"]);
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
    assert_eq!(shown.lines[..2], ["▌· a · t1", "· t2"]);
}

#[test]
fn the_selection_band_is_only_for_the_time_the_focus_is_borrowed_and_every_loan_starts_at_the_current_tab() {
    let mut view = running(View::default(), 1);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "no band at first");
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"), "the loan starts at the current tab");
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("· t2"));
    // Esc で返すと、選択は消える
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the band goes with the loan");
    // 次に借りるときは、前に選んでいた行ではなく、また今のタブの行から
    focus(&mut view);
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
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
    view.handle(Event::Tabs(tabs4(1)));
    view.handle(two_groups());
    assert!(tree_screen(&mut view, 3, 32).shows("t1"));
    // 押した行や、ホイールで動かした行（帯は出ない）に合わせて、表示は動く
    for _ in 0..3 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
    }
    let moved = tree_screen(&mut view, 3, 32);
    assert!(!moved.shows("t1") && moved.selected_line().is_none(), "{:?}", moved.lines);
    // 別のタブへ移って戻ってくると、また今のタブの行が見える
    view.handle(Event::Tabs(tabs4(2)));
    view.handle(Event::Tabs(tabs4(1)));
    assert!(tree_screen(&mut view, 3, 32).shows("t1"));
}

#[test]
fn scrolling_without_the_focus_moves_the_tree_by_one_row_per_notch_from_the_current_tab_and_stops_at_the_ends() {
    let rows = |view: &mut View| tree_screen(view, 3, 32).lines;
    let mut view = running(View::default(), 1);
    view.handle(Event::Tabs(many_tabs(6, 1)));
    view.handle(two_repos());
    let mut seen = vec![rows(&mut view)];
    assert!(seen[0].iter().any(|l| l.contains("t1")), "it starts at the current tab: {seen:?}");
    for _ in 0..8 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
        seen.push(rows(&mut view));
    }
    assert!(seen[1].iter().any(|l| l.contains("t2")) && !seen[1].iter().any(|l| l.contains("t1")), "one notch, one row, no jump: {:?}", seen[1]);
    assert!(seen.windows(2).take(3).all(|w| w[0] != w[1]), "every notch moves the view until the end: {seen:?}");
    assert!(seen.last().unwrap().iter().any(|l| l.contains("t6")) && seen[seen.len() - 1] == seen[seen.len() - 2], "it stops at the end");
    for _ in 0..10 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert!(rows(&mut view).iter().any(|l| l.contains("t1")), "and back to the top");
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
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
    // `FocusSelf` の直後の、まだ端末にフォーカスがある `PaneUpdate` では終わらない
    assert!(view.handle(focus_layout(false, true)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
    // サイドバーにフォーカスが移った。メニューなど、端末でないペインに移っても続ける
    assert!(view.handle(focus_layout(true, false)).is_empty());
    assert!(view.handle(focus_layout(false, false)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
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
    assert!(screen(&mut second, 20, 32).shows("t1"));
}

#[test]
fn without_a_selection_a_short_pane_scrolls_to_the_current_tab_in_every_view() {
    for active in 1..=6u64 {
        let mut view = running(View::default(), 1);
        view.handle(Event::Tabs(many_tabs(6, active)));
        let shown = tree_screen(&mut view, 3, 32);
        assert!(shown.lines.iter().any(|line| line == &format!("▌· t{active}")), "tab {active}: {:?}", shown.lines);
        assert_eq!(shown.selected_line(), None);
    }
    // 今のタブが、畳んだリポジトリの linked worktree の中でも、隠れずに最後の子として見える（選択のない畳み方で）
    // タブ 5 が `/r/a` の親、タブ 6 から 8 がその linked worktree で、今のタブは 8
    let mut view = running(View::default(), 1);
    view.handle(Event::Tabs(many_tabs(8, 8)));
    view.handle(places(&[(5, "/r/a", None), (6, "/r/a", Some("/t/x6")), (7, "/r/a", Some("/t/x7")), (8, "/r/a", Some("/t/x8"))]));
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: names(&["/r/a"]) })));
    let shown = tree_screen(&mut view, 3, 32);
    assert!(shown.lines.contains(&"▌  └─ · x8 · t8".to_string()) && !shown.shows("t7") && !shown.shows("t6"), "{:?}", shown.lines);
    assert_eq!(shown.selected_line(), None);
    // 別の view から畳まれたときも
    let mut view = running(View::default(), 1);
    view.handle(Event::Tabs(many_tabs(8, 8)));
    view.handle(places(&[(5, "/r/a", None), (6, "/r/a", Some("/t/x6")), (7, "/r/a", Some("/t/x7")), (8, "/r/a", Some("/t/x8"))]));
    view.handle(Event::Ext(Incoming::Folds(Folds { seq: 1, from: 8, sender: 8, closed: names(&["/r/a"]) })));
    let shown = tree_screen(&mut view, 3, 32);
    assert!(shown.shows("t8") && !shown.shows("t7"), "{:?}", shown.lines);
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
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▌· t1"));
    // サイドバーにフォーカスが移ってから端末へ移ったときは、終わる
    view.handle(focus_layout(true, false));
    assert_eq!(view.handle(focus_layout(false, true)), [Fx::SetSelectable(false)]);
}

#[test]
fn the_branch_of_a_parent_shows_under_its_name_a_child_names_its_branch_with_its_counts_and_a_click_on_the_branch_row_goes_to_the_tab() {
    let mut view = crate::common::sidebar();
    let place = |repo: &str| Place { repo: repo.into(), worktree: None };
    let wt = |repo: &str, worktree: &str| Place { repo: repo.into(), worktree: Some(worktree.into()) };
    let branches = |list: &[(&str, &str, usize, usize)]| -> std::collections::BTreeMap<std::path::PathBuf, Branch> {
        list.iter().map(|(at, name, ahead, behind)| ((*at).into(), Branch { name: (*name).into(), ahead: *ahead, behind: *behind })).collect()
    };
    let places = [(1, place("/r/a")), (2, wt("/r/a", "/t/x")), (3, place("/r/b"))];
    let a_and_x = [("/r/a", "main", 0, 4), ("/t/x", "feat/x", 1, 0)];
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.clone().into(), branches: branches(&a_and_x) })));
    let shown = screen(&mut view, 24, 32);
    // 親（今のタブ）のブランチは、名前の下の行。棒と帯も続く
    let t1 = shown.line_of("t1");
    assert_eq!(shown.lines[t1 + 1], "▌  main ↓4", "{:?}", shown.lines);
    // 子はブランチの行を持たず、名前がブランチ名で、push と pull の数は名前の後ろ
    assert_eq!(shown.line("t2"), "  └─ · feat/x · t2 ↑1", "{:?}", shown.lines);
    let t3 = shown.line_of("t3");
    assert!(shown.lines[t3 + 1].is_empty(), "no branch known for /r/b: {:?}", shown.lines);

    // ブランチの行のクリックは、そのタブの行のクリックと同じ（素早い 2 回でタブへ移る）
    let all = [("/r/a", "main", 0, 4), ("/t/x", "feat/x", 1, 0), ("/r/b", "dev", 0, 0)];
    view.handle(Event::Ext(Incoming::Repos(Repos { places: places.into(), branches: branches(&all) })));
    let shown = screen(&mut view, 24, 32);
    let t3 = shown.line_of("t3");
    assert_eq!(shown.lines[t3 + 1], "  dev");
    view.handle(left_click(t3 + 1, 1000));
    assert_eq!(acts(view.handle(left_click(t3 + 1, 1100))), [Fx::FocusTab { position: 2 }]);
}

/// `/r/a` の `git worktree list --porcelain`。メインのチェックアウト、タブ 2 がいる `/t/x`、detached の `/t/y`、
/// 消えた（prunable）`/t/z`、bare の項目。
const WORKTREES: &str = "worktree /r/a\nHEAD a\nbranch refs/heads/main\n\nworktree /t/x\nHEAD b\nbranch refs/heads/feat/x\n\n\
worktree /t/y\nHEAD c\ndetached\n\nworktree /t/z\nHEAD d\nbranch refs/heads/gone\nprunable gitdir file points to non-existent location\n\n\
worktree /r/bare.git\nbare\n";

fn open_worktree(view: &mut View, menu: &MenuSpec) -> Vec<Fx> {
    let result = choose(menu, "Open worktree...", None).expect("the item");
    view.handle(Event::MenuResult(result))
}

#[test]
fn open_worktree_lists_the_checkouts_of_the_repository_beside_its_parent_tab_and_goes_to_the_tab_there_or_opens_one() {
    let mut view = running(View::default(), 1);
    // タブ 2 が `/r/a` のメインのチェックアウト（親）、タブ 3 が linked worktree `/t/x`。今のタブ 1 はリポジトリの外
    view.handle(places(&[(2, "/r/a", None), (3, "/r/a", Some("/t/x"))]));
    let menu = menu_at(&mut view, "t2");
    assert_eq!(open_worktree(&mut view, &menu), [Fx::Run(Cmd::ListWorktrees { repo: "/r/a".into() })]);

    let parent = screen(&mut view, 20, 32).line_of("t2");
    let effects = done(&mut view, Cmd::ListWorktrees { repo: "/r/a".into() }, Ok(WORKTREES));
    let picker = opened_menu(&effects).expect("the checkouts to pick from");
    let Some(Fx::OpenPopup { line, .. }) = effects.iter().find(|fx| matches!(fx, Fx::OpenPopup { .. })) else { unreachable!() };
    assert_eq!(*line, 1 + parent, "beside the row of the repository's parent tab (the sidebar starts one row down)");
    assert_eq!(picker.title, "Open worktree in a");
    assert_eq!(labels(&picker), ["a · main · open", "x · feat/x · open", "y · detached"], "no prunable nor bare entry");

    let go = |view: &mut View, label: &str| acts(view.handle(Event::MenuResult(choose(&picker, label, None).unwrap())));
    assert_eq!(go(&mut view, "x · feat/x · open"), [Fx::FocusTab { position: 2 }], "a tab is already there");
    assert_eq!(go(&mut view, "y · detached"), [Fx::NewTab { cwd: Some("/t/y".into()) }]);
}

#[test]
fn open_worktree_from_the_keys_starts_from_the_active_tab_and_a_refusal_is_a_hint() {
    let mut view = running(View::default(), 1);
    assert!(view.handle(Event::Sidebar(SidebarCmd::OpenWorktree)).is_empty());
    assert!(screen(&mut view, 20, 60).shows("no repository known for this tab yet"));
    // アクティブなタブが linked worktree の中でも、メインのリポジトリの一覧
    view.handle(places(&[(1, "/r/a", Some("/t/x")), (2, "/r/a", None)]));
    assert_eq!(acts(view.handle(Event::Sidebar(SidebarCmd::OpenWorktree))), [Fx::Run(Cmd::ListWorktrees { repo: "/r/a".into() })]);
    done(&mut view, Cmd::ListWorktrees { repo: "/r/a".into() }, Err("exit 128: fatal: not a git repository"));
    assert!(screen(&mut view, 20, 60).shows("fatal: not a git repository"));
}

#[test]
fn open_worktree_from_the_keys_opens_the_picker_beside_the_parent_tab_of_the_repository_not_the_active_tab() {
    let mut view = with_background_parent();
    // ヒントを先頭に出して、行を 1 つ下げる（先頭の行は、行が見つからないときの位置でもあるので、それと分ける）
    done(&mut view, Cmd::GitRoot { cwd: "/w".into() }, Err("exit 1: boom"));
    let shown = screen(&mut view, 20, 32);
    let (parent, active) = (shown.line_of("t2"), shown.line_of("t1"));
    assert_eq!((parent, active), (1, 2), "{:?}", shown.lines);
    assert_eq!(acts(view.handle(Event::Sidebar(SidebarCmd::OpenWorktree))), [Fx::Run(Cmd::ListWorktrees { repo: "/r/a".into() })]);
    let effects = done(&mut view, Cmd::ListWorktrees { repo: "/r/a".into() }, Ok(WORKTREES));
    let Some(Fx::OpenPopup { line, .. }) = effects.iter().find(|fx| matches!(fx, Fx::OpenPopup { .. })) else { panic!("{effects:?}") };
    assert_eq!(*line, 1 + parent, "the picker belongs to the repository, whose row is its parent tab");
}

#[test]
fn a_long_list_of_worktrees_is_cut_to_the_height_of_the_sidebar_and_says_how_many_are_left_out() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None)]));
    let listing: String = (0..40).map(|i| format!("worktree /t/w{i:02}\nHEAD x\nbranch refs/heads/b{i:02}\n\n")).collect();
    let picker = opened_menu(&{
        let menu = menu_at(&mut view, "t1");
        open_worktree(&mut view, &menu);
        done(&mut view, Cmd::ListWorktrees { repo: "/r/a".into() }, Ok(&listing))
    })
    .unwrap();
    let (_, height) = picker.popup_size();
    assert!(height <= 20, "fits the 20 rows of the sidebar: {height}");
    assert!(picker.notes.iter().any(|note| note.contains("more not shown")), "{:?}", picker.notes);
}

#[test]
fn a_restarted_view_shows_the_saved_branches_of_its_own_tabs_and_another_sessions_are_not_drawn() {
    let place = |repo: &str| Place { repo: repo.into(), worktree: None };
    let branch = |name: &str, behind| Branch { name: name.into(), ahead: 0, behind };
    let saved = BTreeMap::from([
        ("main".to_string(), Repos { places: [(1, place("/r/a"))].into(), branches: [("/r/a".into(), branch("main", 2))].into() }),
        ("other".to_string(), Repos { places: [(7, place("/r/zzz"))].into(), branches: [("/r/zzz".into(), branch("dev", 5))].into() }),
    ]);
    let mut view = View::default();
    view.handle(Event::Ext(Incoming::SavedPlaces(saved)));
    view.handle(Event::Granted);
    arrange(&mut view, 1);
    view.handle(standard_sessions());
    let shown = screen(&mut view, 24, 32);
    // 今のセッションは、daemon が配るまで保存済みのもの
    let t1 = shown.line_of("t1");
    assert_eq!(shown.lines[t1 + 1], "▌  main ↓2", "{:?}", shown.lines);
    assert!(!shown.shows("dev") && !shown.shows("zzz") && !shown.shows("remote"), "{:?}", shown.lines);
}

#[test]
fn a_selected_tab_that_moves_into_a_worktree_of_a_folded_repository_hands_the_selection_to_its_parent_tab() {
    let mut view = running(View::default(), 1);
    view.handle(places(&[(1, "/r/a", None), (2, "/r/b", None)]));
    // b を畳む（選択を動かさない畳み方）。b にはまだ worktree のタブがないので、畳む印もなく、何も隠れない
    view.handle(Event::Ext(Incoming::SavedFolds(SavedFolds { closed: names(&["/r/b"]) })));
    focus(&mut view);
    view.handle(press('j'));
    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("· t3"));
    // daemon が、タブ 3 が b の linked worktree に移ったと知らせる（`cd` した）。b はまとまり、畳んだまま
    view.handle(places(&[(1, "/r/a", None), (2, "/r/b", None), (3, "/r/b", Some("/t/y"))]));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.line("t2").ends_with(FOLD_CLOSED) && !shown.shows("t3"), "{:?}", shown.lines);
    assert_eq!(shown.selected_line(), Some("· b · t2 ▸"), "the selection follows the tab into its folded repository, as for a fold");
}
