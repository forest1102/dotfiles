//! view の下半分の、Claude の一覧（Zellij への 2 段の問い合わせ）と、木と一覧をまたぐ操作（1 本の選択、領域ごとのクリック、1 本のタイマー、タブの印）。

use crate::common::{
    agent, arrange_with_bar, clock, failed, focus, focus_top, is_ask, listed, screen, sessions, show, sidebar, standard_sessions, watched, URL,
};
use zellij_workspaces::core::agents::{AgentState, Observation};
use zellij_plugin_kit::core::badges::{self, Badges};
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::popup::MenuResult;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette::{self, MUTED};
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::{
    assert_effects, choose, left_click, opened_menu, panes, place, plugin, press, right_click, tabs, terminal,
};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_workspaces::core::{Ev, Fx, Outgoing};

/// 高さ 20 の画面で、木の領域は 0〜10 行（`+ New` は 10 行目）、区切りの線は 11 行目、一覧は 12 行目から。
const FOOTER: usize = 10;
const SEPARATOR: usize = 11;
const LIST_TOP: usize = 12;

fn two_agents() -> Vec<Observation> {
    vec![agent("main", 2, 7, AgentState::Working), agent("other", 5, 1, AgentState::Idle)]
}

fn refresh() -> Fx {
    Fx::Ext(Outgoing::RefreshSessions)
}

fn asks(effects: &[Fx]) -> bool {
    effects.iter().any(is_ask)
}

/// 今出している 1 段目の問い（`view` が答え待ちにしているもの）と同じ世代の、`sessions` への問いの効果。
fn ask_effects(view: &View, sessions: &[&str]) -> Vec<Fx> {
    let Some(Cmd::ListPanes { generation, .. }) = view.outstanding_asks().into_iter().next() else { panic!("no question is out") };
    sessions.iter().map(|session| Fx::Run(Cmd::ListPanes { session: session.to_string(), generation })).collect()
}

/// 効果に含まれる 1 段目の問いの、セッションの名前（並んだ順）。
fn asked_sessions(effects: &[Fx]) -> Vec<String> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Run(Cmd::ListPanes { session, .. }) => Some(session.clone()),
            _ => None,
        })
        .collect()
}

fn scans(effects: &[Fx]) -> bool {
    effects.contains(&refresh())
}

/// タブの印として配られた内容（宛先と本文）。
fn pushes(effects: &[Fx]) -> Vec<(Vec<u32>, Badges)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::Push { to, name, json }) if *name == badges::PIPE => Some((to.clone(), serde_json::from_str(json).unwrap())),
            _ => None,
        })
        .collect()
}

fn key(key: Key) -> Ev {
    Event::Key(key)
}

fn hover(line: usize) -> Ev {
    Event::Mouse(Mouse::Hover { line })
}

fn selected(view: &mut View) -> Option<String> {
    screen(view, 20, 40).selected_line().map(str::to_string)
}

fn selected_is(view: &mut View, text: &str) -> bool {
    selected(view).is_some_and(|line| line.contains(text))
}

/// フォーカスを借りて、一覧の Claude の行をクリックして選ぶ（`j` / `k` は木から続くので、一覧の中から始めるのに使う）。
fn select_agent(view: &mut View, text: &str, at_ms: u64) {
    focus(view);
    let line = screen(view, 20, 40).line_of(text);
    assert!(view.handle(left_click(line, at_ms)).is_empty());
}

// ---- 一覧の中身 ----

#[test]
fn a_list_arriving_shows_each_agent_with_its_state_and_place_and_no_branch_below_the_tree() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let screen = screen(&mut view, 20, 40);

    let mine = screen.line("proj7");
    assert!(mine.contains('●') && mine.contains("proj7") && mine.contains(" - ") && !mine.contains("other"), "{mine}");
    let other = screen.line("proj1");
    assert!(other.contains('○') && other.contains("proj1") && other.contains("other"), "{other}");
    assert!(screen.line_of("proj7") < screen.line_of("proj1"), "ordered by session: main before other");
    assert_eq!((screen.line_of("proj7"), screen.line_of("proj1")), (LIST_TOP, LIST_TOP + 1), "from the first row of the list's area");
}

#[test]
fn without_agents_the_list_says_so() {
    let mut view = sidebar();
    let screen = screen(&mut view, 20, 40);
    assert_eq!(screen.line_of("(no agents)"), LIST_TOP);
}

#[test]
fn the_tree_and_the_list_share_the_height_about_60_40_with_a_line_between_and_new_at_the_bottom_of_the_tree() {
    let mut view = sidebar();
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.line_of("+ New"), FOOTER, "the tree's area ends with `+ New`");
    assert_eq!(shown.lines[SEPARATOR], "─".repeat(32), "a line between the two");
    assert!(shown.raw[SEPARATOR].contains(&palette::fg(MUTED)), "in a muted colour");
    assert_eq!(shown.lines[SEPARATOR + 1..].iter().filter(|line| !line.is_empty()).count(), 1, "the list's area holds only `(no agents)`");
    assert!(shown.raw.iter().all(|line| strip_ansi(line).chars().count() == 32), "every row is the width of the pane");
    // 木の最後の行（`other`）は `+ New` の前に収まる
    assert!(shown.line_of("▶ other") < FOOTER);
}

#[test]
fn both_areas_keep_a_row_when_the_pane_is_short() {
    for height in [3, 4, 5] {
        let mut view = sidebar();
        let shown = screen(&mut view, height, 32);
        assert_eq!(shown.lines.len(), height);
        assert!(shown.shows("+ New") && shown.shows("(no agents)") && shown.shows(&"─".repeat(32)), "{height}: {:?}", shown.lines);
    }
    // 2 行では区切りの線を省き、1 行では木だけ
    let mut view = sidebar();
    assert_eq!(screen(&mut view, 2, 32).lines, ["+ New", "(no agents)"]);
    assert_eq!(screen(&mut view, 1, 32).lines, ["+ New"]);
}

#[test]
fn a_list_that_cannot_be_read_keeps_the_rows_shows_why_at_the_top_of_the_list_and_the_next_good_list_clears_it() {
    let mut view = sidebar();
    show(&mut view, &two_agents());

    failed(&mut view, "exit 127: zellij: command not found");
    let shown = screen(&mut view, 20, 80);
    assert!(
        shown.line("exit 127: zellij: command not found").starts_with("zellij list-panes in main: exit 127"),
        "the hint says it is zellij that failed: {:?}",
        shown.lines
    );
    assert_eq!(shown.line_of("zellij list-panes in main:"), LIST_TOP, "the hint is the first row of the list: {:?}", shown.lines);
    assert_eq!(shown.line_of("proj7"), LIST_TOP + 1, "the agents stay below it");
    // 次のタイマーでまた問う
    let again = view.handle(Event::Timer);
    assert_effects(again, [ask_effects(&view, &["main", "other"]), vec![Fx::SetTimeout(TICK_SECS)]].concat());

    failed(&mut view, "exit 1: broken");
    assert!(screen(&mut view, 20, 80).shows("zellij list-panes in main: exit 1: broken"));

    view.handle(Event::Timer);
    listed(&mut view, &two_agents());
    let shown = screen(&mut view, 20, 80);
    assert!(!shown.shows("zellij list-panes") && shown.line_of("proj7") == LIST_TOP);
}

#[test]
fn a_poll_that_brings_the_same_list_or_the_same_failure_does_not_ask_to_redraw() {
    let mut view = sidebar();
    view.take_dirty();

    listed(&mut view, &two_agents());
    assert!(view.take_dirty(), "a new list is drawn");
    listed(&mut view, &two_agents());
    assert!(!view.take_dirty(), "the same list again changes nothing on the screen");

    failed(&mut view, "exit 1: down");
    assert!(view.take_dirty(), "the failure is shown");
    failed(&mut view, "exit 1: down");
    assert!(!view.take_dirty(), "the same failure again changes nothing on the screen");
    listed(&mut view, &two_agents());
    assert!(view.take_dirty(), "the next good list takes the failure away");

    listed(&mut view, &[agent("main", 2, 7, AgentState::Idle)]);
    assert!(view.take_dirty(), "a changed list is drawn");
    view.handle(Event::CmdDone { cmd: Cmd::ClosePane { session: "main".into(), pane_id: 7 }, result: Ok(String::new()) });
    assert!(view.take_dirty(), "the result of any other command is drawn as before");
}

#[test]
fn a_hint_goes_away_with_the_next_key_or_click_and_a_hover_leaves_it() {
    let mut view = sidebar();
    let close =
        || Event::CmdDone { cmd: Cmd::ClosePane { session: "main".into(), pane_id: 7 }, result: Err("exit 1: no such file".into()) };
    view.handle(close());
    assert!(screen(&mut view, 20, 60).shows("exit 1: no such file"));
    view.handle(hover(LIST_TOP + 3));
    assert!(screen(&mut view, 20, 60).shows("exit 1: no such file"), "moving the pointer is not an answer");
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 60).shows("no such file"));

    view.handle(close());
    view.handle(left_click(SEPARATOR, 1000));
    assert!(!screen(&mut view, 20, 60).shows("no such file"));
}

#[test]
fn the_hint_row_of_the_list_opens_nothing_and_changes_no_selection_when_clicked() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    select_agent(&mut view, "proj7", 1000);
    failed(&mut view, "exit 1: down");
    let before = selected(&mut view);
    assert!(before.as_deref().is_some_and(|line| line.contains("proj7")), "{before:?}");

    assert_eq!(screen(&mut view, 20, 40).line_of("exit 1: down"), LIST_TOP);
    assert!(view.handle(right_click(LIST_TOP)).is_empty(), "no menu on the hint");
    assert_eq!(selected(&mut view), before, "right-clicking the hint keeps the selection");
    failed(&mut view, "exit 1: down");
    assert!(view.handle(left_click(LIST_TOP, 2000)).is_empty(), "nor does a click on it do anything");
    assert!(selected_is(&mut view, "proj7"), "it is the same agent still, one row down");
}

// ---- 問い合わせ ----

#[test]
fn the_view_asks_each_live_session_on_a_timer_but_never_while_an_answer_is_pending() {
    let mut view = View::default();
    // 生きているセッションがまだ 1 つも分からないので、問わない
    assert_effects(view.handle(Event::Granted), vec![Fx::SetSelectable(false), refresh(), Fx::SetTimeout(TICK_SECS)]);
    // 今のセッションの名前が分かったら、次の周期を待たずに問う（1 つしか分からないので、そのセッションだけ）
    let started = arrange_with_bar(&mut view, 1);
    assert_eq!(asked_sessions(&started), ["main"], "{started:?}");
    view.handle(standard_sessions());
    assert_eq!(view.handle(Event::Timer), [Fx::SetTimeout(TICK_SECS)], "still waiting for the first answer");
    listed(&mut view, &[]);
    // 次からは、生きているセッションのすべてを問う（`zellij list-sessions` は呼ばない）
    let effects = view.handle(Event::Timer);
    assert_effects(effects, [ask_effects(&view, &["main", "other"]), vec![Fx::SetTimeout(TICK_SECS)]].concat());
}

#[test]
fn a_session_that_the_scan_does_not_list_is_not_asked_for_its_panes() {
    let mut view = View::default();
    view.handle(Event::Granted);
    arrange_with_bar(&mut view, 1);
    view.handle(sessions(&[("main", true), ("other", false)], &[]));
    listed(&mut view, &[]);
    assert_eq!(asked_sessions(&view.handle(Event::Timer)), ["main", "other"]);
}

#[test]
fn a_view_in_the_background_tab_does_not_ask_until_its_tab_comes_to_the_front() {
    let mut view = View::default();
    arrange_with_bar(&mut view, 2);
    listed(&mut view, &[]);
    assert_eq!(view.handle(Event::Timer), [Fx::SetTimeout(TICK_SECS)], "neither asks nor scans");
    let effects = view.handle(Event::Tabs(tabs(1)));
    assert!(asks(&effects) && scans(&effects), "it asks and scans at once when its tab comes to the front");
}

#[test]
fn a_session_nobody_watches_is_not_asked_and_a_query_with_no_answer_is_given_up_after_10_seconds() {
    let mut view = View::default();
    clock(&mut view, 100_000);
    arrange_with_bar(&mut view, 2);
    listed(&mut view, &[]);
    view.handle(watched(0));
    assert!(!asks(&view.handle(Event::Timer)), "nobody is attached");
    assert!(!asks(&view.handle(Event::Tabs(tabs(1)))), "not even when its tab comes to the front");

    view.handle(watched(1));
    let tick = view.handle(Event::Timer);
    assert_effects(tick, [ask_effects(&view, &["main"]), vec![Fx::SetTimeout(TICK_SECS)]].concat());
    let first = view.outstanding_asks();
    clock(&mut view, 109_999);
    assert!(!asks(&view.handle(Event::Timer)), "still waiting: the limit is counted in milliseconds, not whole seconds");
    clock(&mut view, 110_000);
    let given_up = view.handle(Event::Timer);
    assert_eq!(asked_sessions(&given_up), ["main"], "given up as a last resort, and asked afresh");
    // 古い世代の答えは捨てる
    let [late] = first.as_slice() else { panic!("{first:?}") };
    assert!(view.handle(Event::CmdDone { cmd: late.clone(), result: Ok("[]".into()) }).is_empty());
}

#[test]
fn closing_a_pane_refreshes_the_list_at_once_and_a_failure_is_shown() {
    let close = Cmd::ClosePane { session: "main".into(), pane_id: 7 };
    let mut view = sidebar();
    let refreshed = view.handle(Event::CmdDone { cmd: close.clone(), result: Ok(String::new()) });
    assert_eq!(asked_sessions(&refreshed), ["main", "other"]);
    assert_eq!(refreshed.len(), 2, "nothing else: {refreshed:?}");
    let mut failing = sidebar();
    failing.handle(Event::CmdDone { cmd: close, result: Err("exit 1: no such pane".into()) });
    assert!(screen(&mut failing, 20, 60).shows("exit 1: no such pane"));
}

// ---- 1 本のタイマー ----

#[test]
fn one_timer_asks_zellij_every_time_and_scans_the_sessions_only_when_five_seconds_have_passed() {
    let mut view = View::default();
    clock(&mut view, 100_000);
    view.handle(Event::Granted);
    arrange_with_bar(&mut view, 1);
    listed(&mut view, &[]);
    let mut ticks = Vec::new();
    for now in [102_000, 104_000, 104_999, 105_000, 107_000, 109_000, 110_000] {
        clock(&mut view, now);
        let effects = view.handle(Event::Timer);
        assert_eq!(effects.iter().filter(|fx| matches!(fx, Fx::SetTimeout(_))).count(), 1, "one chain: {effects:?}");
        assert!(effects.contains(&Fx::SetTimeout(TICK_SECS)));
        assert!(asks(&effects), "zellij is asked every time: {effects:?}");
        ticks.push((now, scans(&effects)));
        listed(&mut view, &[]);
    }
    // 走査は、前の走査（最初の 100 秒）から 5 秒（5000 ミリ秒）以上たったときから。4999 ミリ秒では走査しない
    assert_eq!(
        ticks,
        [(102_000, false), (104_000, false), (104_999, false), (105_000, true), (107_000, false), (109_000, false), (110_000, true)]
    );
}

#[test]
fn a_rescan_after_a_kill_is_an_extra_timer_that_only_scans_and_it_counts_as_the_previous_scan() {
    let mut view = sidebar();
    clock(&mut view, 100_000);
    let kill = Event::CmdDone { cmd: Cmd::KillSession { name: "other".into() }, result: Ok(String::new()) };
    assert_eq!(view.handle(kill), [refresh(), Fx::SetTimeout(1.5)]);

    clock(&mut view, 101_500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the extra timer scans, neither asks zellij nor re-arms");
    clock(&mut view, 103_000);
    let tick = view.handle(Event::Timer);
    assert!(tick.contains(&Fx::SetTimeout(TICK_SECS)) && asks(&tick), "{tick:?}");
    listed(&mut view, &[]);
    clock(&mut view, 105_000);
    assert!(!scans(&view.handle(Event::Timer)), "5 seconds have not passed since the extra scan at 101.5");
    listed(&mut view, &[]);
    clock(&mut view, 107_000);
    assert!(scans(&view.handle(Event::Timer)));
}

#[test]
fn a_periodic_tick_that_comes_before_the_extra_timer_does_not_take_its_place() {
    // kill のあと: 追加の予定は 101.5 秒。その前に周期のタイマーが鳴っても、あとから鳴る追加のタイマーで走査する
    let mut view = sidebar();
    clock(&mut view, 100_000);
    let kill = Event::CmdDone { cmd: Cmd::KillSession { name: "other".into() }, result: Ok(String::new()) };
    view.handle(kill);
    clock(&mut view, 100_900);
    let early = view.handle(Event::Timer);
    assert!(early.contains(&Fx::SetTimeout(TICK_SECS)), "a periodic tick re-arms: {early:?}");
    clock(&mut view, 101_500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the 1.5 second scan still happens, once");
    clock(&mut view, 103_000);
    let tick = view.handle(Event::Timer);
    assert!(tick.contains(&Fx::SetTimeout(TICK_SECS)) && !scans(&tick), "and the chain is still one: {tick:?}");

    // 走査で group が無かったあと: 確かめの走査の予定は 200.0 + 1.5 秒
    let mut view = sidebar();
    clock(&mut view, 200_000);
    let effects = view.handle(sessions(&[("main", true)], &[]));
    assert!(effects.contains(&Fx::SetTimeout(1.5)));
    clock(&mut view, 200_900);
    assert!(view.handle(Event::Timer).contains(&Fx::SetTimeout(TICK_SECS)), "a periodic tick");
    clock(&mut view, 201_500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the confirming scan still happens, once");
}

#[test]
fn a_confirming_scan_keeps_its_gap_of_1_5_seconds_when_an_earlier_reservation_is_about_to_fire() {
    // kill のあと: 追加の予定は 101.5 秒。その直前（101.4 秒）の走査が group を見失っても、確かめの走査は今から 1.5 秒あけた 102.9 秒に予約する
    let mut view = sidebar();
    clock(&mut view, 100_000);
    let kill = Event::CmdDone { cmd: Cmd::KillSession { name: "other".into() }, result: Ok(String::new()) };
    assert_eq!(view.handle(kill), [refresh(), Fx::SetTimeout(1.5)]);
    clock(&mut view, 101_400);
    let missed = view.handle(sessions(&[("main", true)], &[]));
    assert_eq!(missed.iter().filter(|fx| **fx == Fx::SetTimeout(1.5)).count(), 1, "a new reservation, paired with its timer: {missed:?}");

    clock(&mut view, 101_500);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the first reservation fires");
    clock(&mut view, 102_800);
    let tick = view.handle(Event::Timer);
    assert!(tick.contains(&Fx::SetTimeout(TICK_SECS)) && !scans(&tick), "100 ms early: a periodic tick, not the confirming scan: {tick:?}");
    clock(&mut view, 102_900);
    assert_eq!(view.handle(Event::Timer), [refresh()], "the confirming scan comes 1.5 seconds after the scan that found the group missing");
}

// ---- タブの印と、バーへの文字 ----

#[test]
fn a_new_list_sends_the_badges_to_the_other_workspaces_panes_once() {
    let mut view = sidebar();
    let agents = vec![agent("main", 2, 7, AgentState::Blocked), agent("other", 3, 4, AgentState::Idle)];

    let effects = show(&mut view, &agents);

    let sent = pushes(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, [8], "to the bar, the other pane of this plugin");
    assert_eq!((sent[0].1.source.as_str(), sent[0].1.bar.as_str()), ("agents", "1!"));
    assert_eq!(sent[0].1.tabs, [(2, "!".to_string())].into(), "only this session's tabs");
    assert_eq!(effects.len(), 1, "nothing else is asked");

    assert!(show(&mut view, &agents).is_empty(), "the same list sends nothing again");
}

#[test]
fn a_changed_state_sends_the_badges_again_and_a_changed_directory_does_not() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    assert_eq!(pushes(&show(&mut view, &[agent("main", 2, 7, AgentState::Idle)])).len(), 1);

    let mut moved = agent("main", 2, 7, AgentState::Idle);
    moved.cwd = "/work/other".into();
    assert!(show(&mut view, &[moved]).is_empty(), "the badges did not change");
}

#[test]
fn coming_back_to_a_tab_sends_the_badges_again_because_another_view_wrote_over_them() {
    let mut view = sidebar();
    let working = vec![agent("main", 2, 7, AgentState::Working)];
    assert_eq!(pushes(&show(&mut view, &working)).len(), 1);

    view.handle(Event::Tabs(tabs(2)));
    let back = view.handle(Event::Tabs(tabs(1)));
    assert!(asks(&back));
    assert!(pushes(&back).is_empty(), "nothing is sent before the new list arrives");
    assert_eq!(pushes(&show(&mut view, &working)).len(), 1, "the same list is sent again after coming back");
}

#[test]
fn a_bar_that_appears_after_the_list_is_sent_the_badges_too() {
    let mut view = View::default();
    view.handle(Event::Granted);
    let mut own = plugin(9, URL);
    own.y = 1;
    place(&mut view, "main", 9, tabs(1), panes(vec![(0, vec![own.clone(), terminal(10, 32, 0, true)])]));
    view.handle(standard_sessions());
    assert!(pushes(&listed(&mut view, &[agent("main", 2, 7, AgentState::Working)])).is_empty(), "no one to send to yet");
    let appeared = place(&mut view, "main", 9, tabs(1), panes(vec![(0, vec![own, plugin(8, URL), terminal(10, 32, 0, true)])]));
    assert_eq!(pushes(&appeared)[0].0, [8]);
}

#[test]
fn badges_wait_for_the_first_list_so_they_cannot_wipe_another_views_marks() {
    let mut view = View::default();
    view.handle(Event::Granted);
    let effects = arrange_with_bar(&mut view, 1);
    assert!(pushes(&effects).is_empty());
}

#[test]
fn the_marks_from_the_list_are_put_on_the_tab_rows_of_the_same_view_and_go_when_the_list_does() {
    let mut view = sidebar();
    show(
        &mut view,
        &[agent("main", 2, 7, AgentState::Blocked), agent("main", 3, 9, AgentState::Working), agent("other", 1, 1, AgentState::Idle)],
    );
    let shown = screen(&mut view, 20, 32);
    assert!(shown.line("t2").ends_with("t2 !"), "{:?}", shown.lines);
    assert!(shown.line("t3").ends_with("t3 ●"));
    assert_eq!(shown.line("t1"), "  ◆ t1", "an agent of another session marks nothing here");

    show(&mut view, &[agent("main", 2, 7, AgentState::Idle)]);
    let shown = screen(&mut view, 20, 32);
    assert!(shown.line("t2").ends_with("t2 ○") && shown.line("t3").ends_with("t3"));
    show(&mut view, &[]);
    assert_eq!(screen(&mut view, 20, 32).line("t2"), "  ◇ t2");
}

// ---- 1 本の選択 ----

#[test]
fn j_and_k_move_one_selection_from_the_last_row_of_the_tree_to_the_first_agent_and_back() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    assert_eq!(selected(&mut view), None, "nothing is selected at first");

    // 木の選べる行は 6 つ（Groups、main、t1、t2、t3、other）。借りたときの始まりは今のタブ（t2）の行
    focus_top(&mut view);
    assert!(selected_is(&mut view, "Groups"));
    for _ in 0..5 {
        view.handle(press('j'));
    }
    assert!(selected_is(&mut view, "▶ other"), "the last row of the tree");
    view.handle(press('j'));
    assert!(selected_is(&mut view, "proj7"), "the first agent");
    view.handle(key(Key::Down));
    assert!(selected_is(&mut view, "proj8"));
    view.handle(press('j'));
    assert!(selected_is(&mut view, "proj8"), "it stops at the last row of the list");

    view.handle(press('k'));
    assert!(selected_is(&mut view, "proj7"));
    view.handle(key(Key::Up));
    assert!(selected_is(&mut view, "▶ other"), "back to the tree");
    assert_eq!(screen(&mut view, 20, 40).selected.len(), 1, "there is only one selection");
}

#[test]
fn enter_goes_to_the_selected_agent_in_this_session_or_switches_to_the_other_session() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    select_agent(&mut view, "proj7", 1000);
    assert_effects(
        view.handle(key(Key::Enter)),
        vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }, Fx::SetSelectable(false)],
    );
    select_agent(&mut view, "proj7", 3000);
    view.handle(press('j'));
    assert_effects(
        view.handle(key(Key::Enter)),
        vec![Fx::SwitchSessionPane { name: "other".into(), pane_id: 1 }, Fx::SetSelectable(false)],
    );
}

#[test]
fn enter_on_a_tree_row_still_does_what_it_did() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    focus(&mut view);
    let line = screen(&mut view, 20, 40).line_of("t2");
    view.handle(left_click(line, 1000));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 1 }, Fx::SetSelectable(false)]);
}

#[test]
fn an_agent_whose_pane_has_gone_is_reported_instead_of_followed() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 99, AgentState::Working)]);
    select_agent(&mut view, "proj99", 1000);
    assert!(view.handle(key(Key::Enter)).is_empty());
    assert!(screen(&mut view, 20, 40).line_of("agent pane not found") == LIST_TOP);
}

#[test]
fn an_agent_that_leaves_the_list_is_not_selected_any_more() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    select_agent(&mut view, "proj1", 1000);
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    assert_eq!(selected(&mut view), None);
}

// ---- 領域ごとのクリックとスクロール ----

#[test]
fn a_click_goes_to_the_area_under_it_with_rows_counted_from_the_start_of_that_area() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    let shown = screen(&mut view, 20, 40);
    assert_eq!((shown.line_of("+ New"), shown.line_of("proj7")), (FOOTER, LIST_TOP));

    // 一覧の領域の 2 行目。1 回目は選ぶだけ、素早い 2 回目はそのペインへ移る
    assert!(view.handle(left_click(LIST_TOP + 1, 1000)).is_empty());
    assert_eq!(selected(&mut view), None, "the row is clicked, but there is no band while the focus is not borrowed");
    assert_effects(view.handle(left_click(LIST_TOP + 1, 1100)), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 8 }]);
    assert!(view.handle(left_click(LIST_TOP + 1, 5000)).is_empty(), "a slow second click is a new first click");

    // 木の領域の同じ番号の行は、木の行
    let t2 = screen(&mut view, 20, 40).line_of("t2");
    assert!(t2 < LIST_TOP);
    focus(&mut view);
    assert!(view.handle(left_click(t2, 6000)).is_empty());
    assert!(selected_is(&mut view, "t2"), "a click in the tree's area selects a tree row");
    assert_effects(view.handle(left_click(t2, 6100)), vec![Fx::FocusTab { position: 1 }, Fx::SetSelectable(false)]);
}

#[test]
fn the_line_between_the_areas_and_the_blank_rows_around_it_do_nothing() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    select_agent(&mut view, "proj7", 1000);
    let before = selected(&mut view);
    for line in [SEPARATOR, FOOTER - 1, LIST_TOP + 2, 19, 40] {
        assert!(view.handle(left_click(line, 2000)).is_empty(), "left {line}");
        assert!(view.handle(right_click(line)).is_empty(), "right {line}");
        assert_eq!(selected(&mut view), before, "{line}");
    }
}

#[test]
fn new_at_the_bottom_of_the_tree_opens_the_group_dialog_and_a_row_of_the_list_never_does() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let spec = opened_menu(&view.handle(left_click(FOOTER, 1000))).expect("the dialog");
    assert!(spec.dialog && spec.title == "Groups");
    assert!(opened_menu(&view.handle(left_click(LIST_TOP, 1100))).is_none());
}

#[test]
fn scrolling_moves_the_selection_in_the_area_the_pointer_is_in() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    select_agent(&mut view, "proj8", 1000);

    view.handle(hover(LIST_TOP));
    view.handle(Event::Mouse(Mouse::ScrollUp));
    assert!(selected_is(&mut view, "proj7"));
    view.handle(Event::Mouse(Mouse::ScrollUp));
    assert!(selected_is(&mut view, "proj7"), "it does not leave the list for the tree");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "proj8"));

    let t2 = screen(&mut view, 20, 40).line_of("t2");
    view.handle(hover(t2));
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "t1"), "the selection was in the list: the first scroll in the tree only picks the current tab (t1)");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "t2"));
    for _ in 0..4 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
    }
    assert!(selected_is(&mut view, "Groups"), "and it stops at the first row of the tree");
}

#[test]
fn a_scroll_before_any_pointer_is_seen_goes_to_the_area_of_the_selection_and_then_to_the_tree() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    // 借りていないとき、全部見えている木はスクロールしても何も選ばない（先頭へも末尾へも飛ばない）
    for down in [true, false] {
        view.handle(Event::Mouse(if down { Mouse::ScrollDown } else { Mouse::ScrollUp }));
        assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    }

    focus(&mut view);
    assert!(selected_is(&mut view, "t1"), "the borrowed focus starts at the current tab");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "t2"), "no pointer and the selection is in the tree: the tree");

    let mut in_list = sidebar();
    show(&mut in_list, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    focus_top(&mut in_list);
    for _ in 0..6 {
        in_list.handle(key(Key::Down));
    }
    assert!(selected_is(&mut in_list, "proj7"));
    in_list.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut in_list, "proj8"), "the selection is in the list: the list scrolls");
}

// ---- メニュー ----

#[test]
fn right_clicking_an_agent_opens_its_menu_beside_the_sidebar_at_that_row() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let line = screen(&mut view, 20, 32).line_of("proj1");

    let effects = view.handle(right_click(line));

    let [Fx::OpenPopup { spec, origin, url, line: at, column, width, height }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((*origin, url.as_str(), *column), (9, URL, 32), "this pane opens it, in its own plugin, right of the sidebar");
    assert_eq!((*width, *height), spec.popup_size());
    assert_eq!(*at, 1 + line, "the sidebar starts one row down, and the row is counted from the top of the pane");
    assert_eq!(spec.title, "tab5", "the menu is named after the tab: there is no branch");
    assert_eq!(spec.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Focus", "Close pane"]);
    assert_eq!(selected(&mut view), None, "no band while the focus is not borrowed");
}

#[test]
fn a_menu_near_the_bottom_is_moved_up_to_fit_and_a_blank_line_opens_nothing() {
    let mut view = sidebar();
    let agents: Vec<Observation> = (7..=10).map(|pane| agent("main", 2, pane, AgentState::Idle)).collect();
    show(&mut view, &agents);
    let shown = screen(&mut view, 12, 32);
    let effects = view.handle(right_click(shown.line_of("proj10")));
    let Some(Fx::OpenPopup { line, height, .. }) = effects.into_iter().next() else { panic!("no popup") };
    assert_eq!(line + height, 1 + 12, "it ends where the sidebar ends");

    assert!(view.handle(right_click(40)).is_empty());
}

#[test]
fn m_opens_the_menu_of_the_selected_agent() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    assert!(view.handle(press('m')).is_empty(), "nothing is selected");
    select_agent(&mut view, "proj7", 1000);
    let spec = opened_menu(&view.handle(press('m'))).expect("a menu");
    assert_eq!(spec.title, "tab2");
}

#[test]
fn choosing_from_the_menu_focuses_or_closes_the_pane() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let menu = |view: &mut View, text: &str| {
        let line = screen(view, 20, 32).line_of(text);
        opened_menu(&view.handle(right_click(line))).expect("a menu")
    };
    let pick = |view: &mut View, text: &str, label: &str| {
        let result = choose(&menu(view, text), label, None).expect("an item");
        view.handle(Event::MenuResult(result))
    };
    assert_effects(pick(&mut view, "proj7", "Focus"), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }]);
    assert_eq!(pick(&mut view, "proj1", "Focus"), [Fx::SwitchSessionPane { name: "other".into(), pane_id: 1 }]);
    assert_eq!(pick(&mut view, "proj1", "Close pane"), [Fx::Run(Cmd::ClosePane { session: "other".into(), pane_id: 1 })]);
}

#[test]
fn a_menu_result_that_makes_no_sense_does_nothing() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let line = screen(&mut view, 20, 32).line_of("proj7");
    let target = opened_menu(&view.handle(right_click(line))).unwrap().target;
    for (target, item) in [(target.as_str(), "unknown"), (target.as_str(), "new_worktree"), ("not json", "focus"), (target.as_str(), "")] {
        let result = MenuResult { target: target.into(), item: item.into(), text: None, next: None };
        assert!(view.handle(Event::MenuResult(result)).is_empty(), "{target:?} {item:?}");
    }
}

#[test]
fn when_the_menu_cannot_open_the_view_says_so_and_stops_trying() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    view.handle(Event::MenuFailed);
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
    view.handle(press('x'));
    let line = screen(&mut view, 20, 32).line_of("proj7");
    assert!(view.handle(right_click(line)).is_empty());
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
}

// ---- keybind ----

#[test]
fn the_collapse_keybind_hides_the_whole_pane_of_the_active_tabs_view() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse))[0], Fx::SetCollapsed(true));
    let collapsed = screen(&mut view, 20, 40);
    assert!(collapsed.lines.iter().all(String::is_empty), "no text");
    assert_eq!(collapsed.raw.len(), 20, "but the pane is still painted with the panel colour");
    assert!(collapsed.raw.iter().all(|line| line.starts_with(&palette::bg(palette::PANEL)) && strip_ansi(line).chars().count() == 40));
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse))[0], Fx::SetCollapsed(false));
    let shown = screen(&mut view, 20, 40);
    assert!(shown.shows("proj7") && shown.shows("▼ main"), "both come back");

    let mut background = sidebar();
    background.handle(Event::Tabs(tabs(2)));
    assert!(background.handle(Event::Sidebar(SidebarCmd::Collapse)).is_empty());
}

#[test]
fn the_focus_keybind_selects_the_row_of_the_current_tab_in_the_tree_and_borrows_the_focus() {
    let mut view = View::default();
    view.handle(Event::Granted);
    // このサイドバーがあるのは 2 番目のタブ（アクティブ）
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        &mut view,
        "main",
        9,
        tabs(2),
        panes(vec![(0, vec![terminal(10, 32, 0, false)]), (1, vec![own, plugin(8, URL), terminal(11, 32, 0, true)])]),
    );
    view.handle(standard_sessions());
    listed(&mut view, &two_agents());
    assert_eq!(selected(&mut view), None);

    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetSelectable(true), Fx::FocusSelf]);
    assert!(selected_is(&mut view, "t2"), "the active tab's row, not the first row: {:?}", screen(&mut view, 20, 40).lines);
    // 動かしたあとにもう一度借りても、今のタブの行へ戻る
    view.handle(press('j'));
    assert!(selected_is(&mut view, "t3"));
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert!(selected_is(&mut view, "t2"));
}

#[test]
fn the_focus_keybind_selects_the_group_when_the_tab_is_hidden_in_a_closed_group() {
    let mut view = sidebar();
    let line = screen(&mut view, 20, 32).line_of("▼ main");
    view.handle(left_click(line, 1000));
    assert!(screen(&mut view, 20, 32).shows("▶ main"), "the current group is folded");
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert!(selected_is(&mut view, "▶ main"));
}

#[test]
fn the_other_keybinds_still_belong_to_the_tree() {
    let mut view = sidebar();
    let spec = opened_menu(&view.handle(Event::Sidebar(SidebarCmd::NewGroup))).expect("the group dialog");
    assert!(spec.dialog);
    // 同じ名前のグループがなくても、まだ「あるか」を知らない一覧では開かない
    let mut early = View::default();
    arrange_with_bar(&mut early, 1);
    assert!(early.handle(Event::Sidebar(SidebarCmd::NewGroup)).is_empty());
}

#[test]
fn borrowing_the_focus_ends_with_escape_back_to_the_previous_pane_or_with_an_action_that_moves_focus() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetSelectable(true), Fx::FocusSelf]);
    assert!(view.handle(press('j')).is_empty(), "moving inside the sidebar keeps the focus");
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert!(view.handle(key(Key::Esc)).is_empty(), "the focus is not borrowed any more");

    view.handle(Event::Sidebar(SidebarCmd::Focus));
    select_agent(&mut view, "proj7", 3000);
    assert_effects(
        view.handle(key(Key::Enter)),
        vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }, Fx::SetSelectable(false)],
    );
}

#[test]
fn borrowing_the_focus_again_while_the_sidebar_has_it_still_gives_it_back_to_the_first_pane() {
    let mut view = sidebar();
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    // Zellij が、フォーカスがサイドバーに移ったことを知らせる
    let mut own = plugin(9, URL);
    (own.y, own.is_focused) = (1, true);
    place(
        &mut view,
        "main",
        9,
        tabs(1),
        panes(vec![
            (0, vec![own, plugin(8, URL), terminal(10, 32, 0, false)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    );
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
}

#[test]
fn borrowing_the_focus_again_after_it_moved_to_another_terminal_gives_it_back_to_that_terminal() {
    let mut view = sidebar();
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    // Esc を押さずに、クリックなどで同じタブの別の端末にフォーカスが移った
    let mut own = plugin(9, URL);
    own.y = 1;
    place(
        &mut view,
        "main",
        9,
        tabs(1),
        panes(vec![
            (0, vec![own, plugin(8, URL), terminal(10, 32, 0, false), terminal(13, 32, 5, true)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    );
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 13 }]);
}

#[test]
fn borrowing_the_focus_expands_a_collapsed_sidebar_and_escape_gives_the_focus_back() {
    let mut view = sidebar();
    view.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_effects(
        view.handle(Event::Sidebar(SidebarCmd::Focus)),
        vec![
            Fx::SetCollapsed(false),
            Fx::SetSelectable(true),
            Fx::FocusSelf,
            Fx::Ext(Outgoing::SaveSidebar { collapsed: false }),
            Fx::Ext(Outgoing::Push { to: vec![8], name: "workspaces-sidebar", json: r#"{"collapsed":false}"#.into() }),
        ],
    );
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
}

// ---- 高さが分からないとき・開けないメニュー・印・スクロール ----

#[test]
fn with_an_unknown_height_the_rows_of_the_list_still_answer_to_clicks() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    let shown = screen(&mut view, 0, 40);
    let (footer, separator, first) = (shown.line_of("+ New"), shown.line_of(&"─".repeat(40)), shown.line_of("proj7"));
    assert_eq!((separator, first), (footer + 1, footer + 2), "the list follows the tree: {:?}", shown.lines);
    assert!(view.handle(left_click(first + 1, 1000)).is_empty());
    // 高さは 0 のまま見る（`selected_is` は高さを 20 にしてしまう）。フォーカスを借りていないので、選んだ行の帯は出ない
    assert_eq!(screen(&mut view, 0, 40).selected_line(), None);
    assert_effects(view.handle(left_click(first + 1, 1100)), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 8 }]);
    assert!(view.handle(left_click(separator, 5000)).is_empty());
    assert!(opened_menu(&view.handle(left_click(footer, 6000))).is_some_and(|spec| spec.dialog));
}

#[test]
fn a_menu_that_cannot_open_says_so_in_the_area_of_the_row_it_was_asked_on() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    // 一覧の行のメニューを開いたあとに、開けなかった知らせが来る
    let line = screen(&mut view, 20, 32).line_of("proj7");
    assert!(opened_menu(&view.handle(right_click(line))).is_some());
    view.handle(Event::MenuFailed);
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.line_of("menu unavailable"), LIST_TOP, "the first row of the list: {:?}", shown.lines);
    // 木の行は木の領域の先頭に出る
    let mut view = sidebar();
    show(&mut view, &two_agents());
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(opened_menu(&view.handle(right_click(line))).is_some());
    view.handle(Event::MenuFailed);
    assert_eq!(screen(&mut view, 20, 32).line_of("menu unavailable"), 0);
    // 開けないと分かってからの一覧の行も、一覧の領域に出る
    view.handle(press('x'));
    let line = screen(&mut view, 20, 32).line_of("proj7");
    assert!(view.handle(right_click(line)).is_empty());
    assert_eq!(screen(&mut view, 20, 32).line_of("menu unavailable"), LIST_TOP);
}

fn other_views_marks(tabs: &[(u64, &str)]) -> Ev {
    Event::Ext(zellij_workspaces::core::Incoming::Badges(Badges {
        source: "agents".into(),
        tabs: tabs.iter().map(|(id, glyph)| (*id, glyph.to_string())).collect(),
        bar: String::new(),
    }))
}

#[test]
fn marks_received_from_another_view_are_replaced_by_the_own_list_and_not_doubled() {
    let mut view = sidebar();
    view.handle(other_views_marks(&[(2, "!")]));
    assert!(screen(&mut view, 20, 32).line("t2").ends_with("t2 !"));
    show(&mut view, &[agent("main", 2, 7, AgentState::Blocked)]);
    assert!(screen(&mut view, 20, 32).line("t2").ends_with("t2 !"), "the same source: one mark, not two");
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    assert!(screen(&mut view, 20, 32).line("t2").ends_with("t2 ●"));
    // 空の一覧で、自分の印（と、他の view から受け取った同じ送り主の印）は消える
    show(&mut view, &[]);
    assert_eq!(screen(&mut view, 20, 32).line("t2"), "  ◇ t2");
}

#[test]
fn a_view_in_a_background_tab_marks_its_own_tree_but_hands_the_marks_to_no_one() {
    let mut view = View::default();
    view.handle(Event::Granted);
    arrange_with_bar(&mut view, 2);
    view.handle(standard_sessions());
    let effects = listed(&mut view, &[agent("main", 2, 7, AgentState::Blocked)]);
    assert!(pushes(&effects).is_empty(), "only the view of the active tab hands the marks out: {effects:?}");
    assert!(screen(&mut view, 20, 32).line("t2").ends_with("t2 !"), "but its own tree has them");
    // 前に出たら、最初の一覧で配る
    view.handle(Event::Tabs(tabs(1)));
    assert_eq!(pushes(&listed(&mut view, &[agent("main", 2, 7, AgentState::Blocked)])).len(), 1);
}

#[test]
fn without_a_pointer_event_a_scroll_after_a_click_in_the_tree_moves_the_tree_selection() {
    let mut view = sidebar();
    show(&mut view, &two_agents());
    focus(&mut view);
    let t2 = screen(&mut view, 20, 40).line_of("t2");
    view.handle(left_click(t2, 1000));
    assert!(selected_is(&mut view, "t2"));
    // 押した行がポインタの位置として残る。スクロールは一覧の上でも、最後に見たポインタの領域（木）で動く
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "t3"));
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "▶ other"), "it stays in the tree");
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert!(selected_is(&mut view, "▶ other"), "and stops at its last row");
}

#[test]
fn a_scroll_into_the_other_area_only_picks_the_start_there_in_both_directions() {
    let agents = [agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)];
    for down in [true, false] {
        let scroll = if down { Mouse::ScrollDown } else { Mouse::ScrollUp };
        // 帯が木にあるまま、一覧の上で回す: 一覧の先頭の行が選ばれる（2 番目へ飛ばない）
        let mut view = sidebar();
        show(&mut view, &agents);
        focus(&mut view);
        assert!(selected_is(&mut view, "t1"));
        view.handle(hover(LIST_TOP));
        view.handle(Event::Mouse(scroll));
        assert!(selected_is(&mut view, "proj7"), "down: {down}");
        // 帯が一覧にあるまま、木の上で回す: 今のタブの行が選ばれる
        let mut view = sidebar();
        show(&mut view, &agents);
        select_agent(&mut view, "proj8", 1000);
        let t2 = screen(&mut view, 20, 40).line_of("t2");
        view.handle(hover(t2));
        view.handle(Event::Mouse(scroll));
        assert!(selected_is(&mut view, "t1"), "down: {down}");
    }
}

#[test]
fn without_the_borrowed_focus_every_notch_scrolls_the_list_by_one_row_until_its_end() {
    let agents: Vec<Observation> = (1..=12).map(|pane| agent("main", 2, pane, AgentState::Idle)).collect();
    let mut view = sidebar();
    show(&mut view, &agents);
    let first_row = |view: &mut View| -> u32 {
        let shown = screen(view, 20, 40);
        let line = shown.lines[LIST_TOP..].iter().find(|l| l.contains("proj")).expect("an agent row").clone();
        line.split("proj").nth(1).unwrap().chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap()
    };
    view.handle(hover(LIST_TOP));
    let mut seen = vec![first_row(&mut view)];
    for _ in 0..12 {
        view.handle(Event::Mouse(Mouse::ScrollDown));
        seen.push(first_row(&mut view));
    }
    assert_eq!(seen[0], 1);
    let moving: Vec<u32> = seen.windows(2).map(|w| w[1].saturating_sub(w[0])).take_while(|d| *d > 0).collect();
    assert!(moving.len() >= 3 && moving.iter().all(|d| *d == 1), "each notch moves the view by one row: {seen:?}");
    assert_eq!(seen.last(), seen.get(seen.len() - 2), "and it stops at the end: {seen:?}");
    assert_eq!(selected(&mut view), None, "no band while the focus is not borrowed");
    let mut back = vec![*seen.last().unwrap()];
    for _ in 0..12 {
        view.handle(Event::Mouse(Mouse::ScrollUp));
        back.push(first_row(&mut view));
    }
    assert!(back.windows(2).take(3).all(|w| w[1] + 1 == w[0]), "and back, one row per notch: {back:?}");
    assert_eq!(*back.last().unwrap(), 1);
}
