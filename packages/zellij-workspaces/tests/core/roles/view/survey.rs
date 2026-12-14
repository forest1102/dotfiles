//! Claude の一覧の問い合わせ（Zellij に 2 段で問う）を、view を通して確かめる: 問いの組み立て、答えのそろい方、一部と全部の失敗、
//! 答え待ちの上限と世代、遅れて届いた答え。判定の規則と 2 段の遷移そのものは、`core::survey` と `core::detect` の単体テストが見る。

use crate::common::{
    agent, arrange_with_bar, clock, failed, killed, kit_result, panes_json, screen, screen_for, sessions, show, sidebar, standard_sessions, timed_out,
    timed_out_all,
};
use zellij_plugin_kit::core::event::{Command, Event};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{press, tabs};
use zellij_workspaces::core::agents::AgentState;
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_workspaces::core::{Ev, Fx};

fn list_panes(session: &str, generation: u64) -> Cmd {
    Cmd::ListPanes { session: session.into(), generation }
}

fn dump(session: &str, pane_id: u32, generation: u64) -> Cmd {
    Cmd::DumpScreen { session: session.into(), pane_id, generation }
}

fn done(cmd: Cmd, result: Result<String, String>) -> Ev {
    Event::CmdDone { cmd, result }
}

fn runs(effects: &[Fx]) -> Vec<Cmd> {
    effects
        .iter()
        .filter_map(|fx| match fx {
            Fx::Run(cmd) => Some(cmd.clone()),
            _ => None,
        })
        .collect()
}

/// 一覧の問い合わせを出している、動き始めたサイドバー（今のセッション `main`。生きている `other` は問わない）。時計は 100 秒。
fn asking() -> (View, u64) {
    let mut view = sidebar();
    clock(&mut view, 100_000);
    let started = view.handle(Event::Timer);
    let asks = runs(&started);
    let Some(Cmd::ListPanes { generation, .. }) = asks.first().cloned() else { panic!("{started:?}") };
    assert_eq!(asks, [list_panes("main", generation)], "only the current session");
    (view, generation)
}

#[test]
fn the_questions_are_one_list_panes_for_the_current_session_and_then_one_dump_screen_per_claude_pane() {
    let (mut view, generation) = asking();
    assert_eq!(view.outstanding_asks(), [list_panes("main", generation)]);
    assert_eq!(list_panes("main", generation).argv().join(" "), "timeout -k 1 5 zellij --session=main action list-panes --all --json");

    let main = panes_json("main", &[agent("main", 2, 7, AgentState::Working), agent("main", 5, 2, AgentState::Idle)]);
    let second = view.handle(done(list_panes("main", generation), Ok(main)));

    // 1 つ目の問いの答えのあと、Claude のペイン（`pane_command` の先頭の語が `claude` の端末）だけの画面を問う。シェルとプラグインは問わない
    assert_eq!(runs(&second), [dump("main", 2, generation), dump("main", 7, generation)]);
    assert_eq!(dump("main", 2, generation).argv().join(" "), "timeout -k 1 5 zellij --session=main action dump-screen --pane-id terminal_2");
}

#[test]
fn the_list_appears_when_every_answer_is_in_and_not_before_in_the_order_of_tab_and_pane() {
    let (mut view, generation) = asking();
    let agents = [
        agent("main", 4, 1, AgentState::Idle),
        agent("main", 3, 9, AgentState::Blocked),
        agent("main", 2, 8, AgentState::Working),
        agent("main", 2, 7, AgentState::Unknown),
    ];
    view.handle(done(list_panes("main", generation), Ok(panes_json("main", &agents))));
    let screen_of = |agent: &zellij_workspaces::core::agents::Observation| screen_for(agent.state).to_string();
    // 画面は、問いの順と別の順に届いてよい。そろうまでは、一覧は変わらない
    for agent in [&agents[2], &agents[0], &agents[3]] {
        view.handle(done(dump(&agent.zellij_session, agent.pane_id, generation), Ok(screen_of(agent))));
        assert!(screen(&mut view, 20, 60).shows("(no agents)"), "still waiting for the last screen");
    }
    view.handle(done(dump("main", 9, generation), Ok(screen_of(&agents[1]))));

    let shown = screen(&mut view, 20, 60);
    let rows: Vec<&str> = ["proj7", "proj8", "proj9", "proj1"].to_vec();
    let lines: Vec<usize> = rows.iter().map(|place| shown.line_of(place)).collect();
    assert_eq!(lines, [12, 14, 16, 18], "tab 2 (pane 7, 8), tab 3, then tab 4, two rows each: {:?}", shown.lines);
    for (place, glyph) in [("proj7", '?'), ("proj8", '●'), ("proj9", '!'), ("proj1", '○')] {
        assert!(shown.line(place).contains(glyph), "{place}: {:?}", shown.lines);
    }
}

#[test]
fn a_pane_that_cannot_be_read_is_left_out_without_a_hint_and_the_rest_is_shown() {
    let (mut view, generation) = asking();
    let main = panes_json("main", &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    let second = view.handle(done(list_panes("main", generation), Ok(main)));
    assert_eq!(runs(&second), [dump("main", 7, generation), dump("main", 8, generation)]);

    view.handle(done(dump("main", 7, generation), Err("exit 1: no such pane".into())));
    view.handle(done(dump("main", 8, generation), Ok(screen_for(AgentState::Idle).into())));

    let shown = screen(&mut view, 20, 60);
    assert!(shown.shows("proj8") && !shown.shows("proj7"), "{:?}", shown.lines);
    assert!(!shown.shows("zellij") && !shown.shows("exit 1"), "a partial failure is not a failure: {:?}", shown.lines);
}

#[test]
fn when_every_session_fails_the_hint_names_zellij_and_the_old_rows_stay() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    failed(&mut view, "exit 127: zellij: command not found");
    let shown = screen(&mut view, 20, 80);
    assert_eq!(shown.line_of("zellij list-panes in main: exit 127: zellij: command not found"), 12, "{:?}", shown.lines);
    assert_eq!(shown.line_of("proj7"), 13, "the rows from the last good answer stay below the hint");
}

#[test]
fn no_claude_pane_anywhere_is_an_empty_list_with_no_second_stage() {
    let (mut view, generation) = asking();
    let asked = view.handle(done(list_panes("main", generation), Ok(panes_json("main", &[]))));
    assert!(runs(&asked).is_empty(), "{asked:?}");
    assert!(view.outstanding_asks().is_empty(), "the query is over");
    assert!(screen(&mut view, 20, 60).shows("(no agents)"));
}

// ---- 答え待ちと世代 ----

#[test]
fn nothing_new_is_asked_until_both_stages_are_over_even_if_the_second_stage_is_slow() {
    let (mut view, generation) = asking();
    let agents = [agent("main", 2, 7, AgentState::Idle), agent("main", 2, 8, AgentState::Idle)];
    view.handle(done(list_panes("main", generation), Ok(panes_json("main", &agents))));
    assert_eq!(view.outstanding_asks(), [dump("main", 7, generation), dump("main", 8, generation)]);

    for now in [102_000, 104_000, 109_999] {
        clock(&mut view, now);
        let tick = view.handle(Event::Timer);
        assert!(tick.contains(&Fx::SetTimeout(TICK_SECS)) && runs(&tick).is_empty(), "still in the second stage at {now}: {tick:?}");
    }
    // 答えがそろったら、次の周期で問い直す
    view.handle(done(dump("main", 7, generation), Ok(screen_for(AgentState::Idle).into())));
    view.handle(done(dump("main", 8, generation), Ok(screen_for(AgentState::Idle).into())));
    clock(&mut view, 109_999);
    let next = runs(&view.handle(Event::Timer));
    assert_eq!(next, [list_panes("main", generation + 1)]);
}

#[test]
fn a_query_that_gets_no_answer_for_10_seconds_is_given_up_as_a_last_resort_and_asked_afresh() {
    let (mut view, first) = asking();
    clock(&mut view, 109_999);
    assert!(runs(&view.handle(Event::Timer)).is_empty());
    clock(&mut view, 110_000);
    let again = runs(&view.handle(Event::Timer));
    assert_eq!(again, [list_panes("main", first + 1)], "asked again in the new generation");
    assert!(screen(&mut view, 20, 80).shows("zellij list-panes in main: timed out"), "the first query failed");

    // 古い世代の答えは、捨てる
    let late = view.handle(done(list_panes("main", first), Ok(panes_json("main", &[agent("main", 2, 7, AgentState::Working)]))));
    assert!(late.is_empty(), "{late:?}");
    assert_eq!(view.outstanding_asks(), again);
}

/// `timeout` が打ち切った画面の問い（終了コード 124）は失敗で、その Claude は出ない。ほかの Claude は一覧に出る。
#[test]
fn a_pane_whose_screen_times_out_is_left_out_and_the_others_are_listed_in_every_round() {
    let (mut view, first) = asking();
    let mut generation = first;
    for (round, state) in [AgentState::Working, AgentState::Idle, AgentState::Blocked].into_iter().enumerate() {
        if round > 0 {
            clock(&mut view, 100_000 + 2_000 * round as u64);
            let asked = runs(&view.handle(Event::Timer));
            generation += 1;
            assert_eq!(asked, [list_panes("main", generation)], "round {round}");
        }
        let agents = [agent("main", 2, 7, state), agent("main", 2, 8, AgentState::Idle)];
        let second = view.handle(done(list_panes("main", generation), Ok(panes_json("main", &agents))));
        assert_eq!(runs(&second), [dump("main", 7, generation), dump("main", 8, generation)]);
        view.handle(done(dump("main", 8, generation), timed_out(&dump("main", 8, generation))));
        view.handle(done(dump("main", 7, generation), Ok(screen_for(state).into())));
        let shown = screen(&mut view, 20, 80);
        assert!(shown.line("proj7").contains(state.glyph()) && !shown.shows("proj8"), "round {round}: {:?}", shown.lines);
        assert!(!shown.shows("zellij list-panes"), "a pane that timed out is not a failure of the whole list: {:?}", shown.lines);
    }
}

#[test]
fn a_timeout_of_every_session_shows_timed_out_as_the_reason() {
    for result in [timed_out as fn(&Cmd) -> Result<String, String>, killed] {
        let mut view = sidebar();
        show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
        crate::common::answer_all(&mut view, result);
        let shown = screen(&mut view, 20, 80);
        assert_eq!(shown.line_of("zellij list-panes in main: timed out"), 12, "{:?}", shown.lines);
        assert_eq!(shown.line_of("proj7"), 13, "the old rows stay");
    }
}

/// ホストが `RunCommandResult(Some(124), 空, 空)` を受けてから view に届くまでを、kit の本物の `translate` に通す。
#[test]
fn a_timeout_reported_by_the_host_reaches_the_hint_as_timed_out() {
    let (mut view, _) = asking();
    for cmd in view.outstanding_asks() {
        view.handle(crate::common::command_result(&cmd, Some(124), b"", b""));
    }
    let shown = screen(&mut view, 20, 80);
    assert!(shown.shows("zellij list-panes in main: timed out"), "{:?}", shown.lines);
    // 124 は stderr が空なので、kit の文字列は `failed (exit 124)` になる
    assert_eq!(kit_result(&list_panes("main", 1), Some(124), b"", b""), Err("failed (exit 124)".to_string()));
}

#[test]
fn a_timeout_that_cannot_be_started_shows_timeout_not_found() {
    let (mut view, _) = asking();
    for cmd in view.outstanding_asks() {
        view.handle(crate::common::command_result(&cmd, Some(2), b"", b"failed to start command: No such file or directory"));
    }
    let shown = screen(&mut view, 20, 80);
    assert!(shown.shows("zellij list-panes in main: timeout not found"), "{:?}", shown.lines);
}

#[test]
fn after_every_session_failed_a_key_clears_the_hint_and_the_next_round_shows_it_again() {
    let mut view = sidebar();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    timed_out_all(&mut view);
    assert!(screen(&mut view, 20, 80).shows("timed out"));
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 80).shows("timed out"), "a key takes the hint away");

    clock(&mut view, 102_000);
    let tick = view.handle(Event::Timer);
    assert!(!runs(&tick).is_empty(), "the next round asks again: {tick:?}");
    timed_out_all(&mut view);
    assert!(screen(&mut view, 20, 80).shows("zellij list-panes in main: timed out"), "and the hint is back");
}

/// 段ごとの上限: 2 段目は、1 段目が終わったときから数える。1 段目に 5.9 秒かかっても、2 段目は 4〜6 秒かかってよい（`timeout` が先に打ち切る）。
#[test]
fn the_second_stage_has_its_own_limit_counted_from_the_end_of_the_first() {
    let (mut view, first) = asking();
    clock(&mut view, 105_900);
    let second = view.handle(done(list_panes("main", first), Ok(panes_json("main", &[agent("main", 2, 7, AgentState::Working)]))));
    assert_eq!(runs(&second), [dump("main", 7, first)], "the second stage begins at 105.9");

    clock(&mut view, 110_000);
    let tick = view.handle(Event::Timer);
    assert!(runs(&tick).is_empty(), "10 seconds after the start, but the second stage is 4.1 seconds old: {tick:?}");
    assert_eq!(view.outstanding_asks(), [dump("main", 7, first)]);

    clock(&mut view, 115_899);
    assert!(runs(&view.handle(Event::Timer)).is_empty());
    clock(&mut view, 115_900);
    assert_eq!(runs(&view.handle(Event::Timer)), [list_panes("main", first + 1)], "10 seconds into the second stage it is given up");
}

#[test]
fn a_repeated_answer_of_the_first_stage_or_an_answer_for_another_session_is_dropped_in_the_second() {
    let (mut view, first) = asking();
    let second = view.handle(done(list_panes("main", first), Ok(panes_json("main", &[agent("main", 2, 7, AgentState::Working)]))));
    assert_eq!(runs(&second), [dump("main", 7, first)]);
    let late = view.handle(done(list_panes("main", first), Ok(panes_json("main", &[agent("main", 2, 8, AgentState::Idle)]))));
    assert!(late.is_empty(), "{late:?}");
    // 問うていない、他のセッションへの答えも捨てる
    let stray = view.handle(done(list_panes("other", first), Ok(panes_json("other", &[agent("other", 5, 1, AgentState::Idle)]))));
    assert!(stray.is_empty(), "{stray:?}");
    assert_eq!(view.outstanding_asks(), [dump("main", 7, first)]);
    view.handle(done(dump("main", 7, first), Ok(screen_for(AgentState::Working).into())));
    let shown = screen(&mut view, 20, 60);
    assert!(shown.shows("proj7") && !shown.shows("proj8") && !shown.shows("proj1"), "{:?}", shown.lines);
}

#[test]
fn a_late_answer_of_the_old_second_stage_is_dropped_too_and_an_answer_after_the_end_does_nothing() {
    let (mut view, first) = asking();
    view.handle(done(list_panes("main", first), Ok(panes_json("main", &[agent("main", 2, 7, AgentState::Working)]))));
    clock(&mut view, 110_000);
    let restarted = runs(&view.handle(Event::Timer));
    assert_eq!(restarted, [list_panes("main", first + 1)], "the slow second stage was given up");

    assert!(view.handle(done(dump("main", 7, first), Ok(screen_for(AgentState::Working).into()))).is_empty());
    assert!(screen(&mut view, 20, 60).shows("(no agents)"), "the old screen did not make a list");

    // 終わったあとに届いた答えも、何もしない
    view.handle(done(list_panes("main", first + 1), Ok(panes_json("main", &[]))));
    assert!(view.handle(done(dump("main", 7, first + 1), Ok(screen_for(AgentState::Working).into()))).is_empty());
    assert!(view.handle(done(list_panes("main", first + 1), Ok(panes_json("main", &[agent("main", 2, 7, AgentState::Idle)])))).is_empty());
    assert!(screen(&mut view, 20, 60).shows("(no agents)"));
}

#[test]
fn only_the_view_of_the_active_tab_starts_a_query_on_its_timer() {
    let mut view = View::default();
    clock(&mut view, 100_000);
    view.handle(Event::Granted);
    arrange_with_bar(&mut view, 2);
    view.handle(standard_sessions());
    assert!(runs(&view.handle(Event::Timer)).is_empty(), "a background tab's view asks nothing");
    let front = runs(&view.handle(Event::Tabs(tabs(1))));
    assert!(matches!(front.as_slice(), [Cmd::ListPanes { session, .. }] if session == "main"), "{front:?}");
}

#[test]
fn a_session_that_appears_between_two_queries_is_not_asked_in_the_next_one() {
    let (mut view, first) = asking();
    view.handle(done(list_panes("main", first), Ok(panes_json("main", &[]))));
    view.handle(sessions(&[("main", true), ("other", false), ("fresh", false)], &[]));
    clock(&mut view, 102_000);
    let next = runs(&view.handle(Event::Timer));
    assert_eq!(next, [list_panes("main", first + 1)], "only the current session, whatever the scan lists");
}

#[test]
fn the_list_is_asked_again_by_closing_a_pane_unless_a_query_is_still_out() {
    let (mut view, _) = asking();
    let closed = view.handle(done(Cmd::ClosePane { session: "main".into(), pane_id: 7 }, Ok(String::new())));
    assert!(runs(&closed).is_empty(), "a query is still out, so nothing new is asked: {closed:?}");
}

#[test]
fn a_query_that_has_finished_is_not_started_again_by_a_resize_new_panes_or_new_sessions() {
    // 最初の問い合わせは、生きているセッションが分かったとき（`ask_when_known`）に始まり、終わっている
    let mut view = sidebar();
    assert!(view.outstanding_asks().is_empty());
    let effects: Vec<Fx> = [
        view.handle(Event::Resize { rows: 20, cols: 40 }),
        arrange_with_bar(&mut view, 1),
        view.handle(standard_sessions()),
        view.handle(sessions(&[("main", true), ("other", false), ("new", false)], &[])),
    ]
    .concat();
    assert!(runs(&effects).is_empty(), "{effects:?}");
    assert!(view.outstanding_asks().is_empty());
}

#[test]
fn a_transcript_screen_keeps_the_state_the_last_poll_saw_and_working_waits_one_poll_before_a_plain_idle() {
    let (mut view, generation) = asking();
    let blocked = [agent("main", 2, 7, AgentState::Blocked)];
    view.handle(done(list_panes("main", generation), Ok(panes_json("main", &blocked))));
    view.handle(done(dump("main", 7, generation), Ok(screen_for(AgentState::Blocked).into())));
    assert!(screen(&mut view, 20, 60).line("proj7").contains('!'));

    // 次の問い合わせで、同じペインが transcript を出していても、許可待ちのまま
    let transcript = |cmd: &Cmd| match cmd {
        Cmd::ListPanes { session, .. } => Ok(panes_json(session, &blocked)),
        Cmd::DumpScreen { .. } => Ok(screen_for(AgentState::Unknown).to_string()),
        other => panic!("{other:?}"),
    };
    crate::common::listed_with(&mut view, transcript);
    assert!(screen(&mut view, 20, 60).line("proj7").contains('!'), "kept while the transcript is shown");

    // 作業中から、証拠のない待機（どの規則にも当たらない画面）へは、2 回続けて見えたときだけ移る
    let working = [agent("main", 2, 7, AgentState::Working)];
    crate::common::listed(&mut view, &working);
    let plain = |cmd: &Cmd| match cmd {
        Cmd::ListPanes { session, .. } => Ok(panes_json(session, &working)),
        Cmd::DumpScreen { .. } => Ok("some output\n".to_string()),
        other => panic!("{other:?}"),
    };
    crate::common::listed_with(&mut view, plain);
    assert!(screen(&mut view, 20, 60).line("proj7").contains('●'), "held once");
    crate::common::listed_with(&mut view, plain);
    assert!(screen(&mut view, 20, 60).line("proj7").contains('○'), "idle on the second look");
}
