mod machine;
mod paint;

use crate::common::{agent, arrange, listed, running, show, URL};
use agentctl_agents::core::cmd::Cmd;
use agentctl_agents::core::model::Order;
use agentctl_agents::core::roles::view::View;
use agentctl_agents::core::roles::{REFRESH_SECS, SHEP_REFRESH_SECS};
use agentctl_agents::core::{Ev, Fx, Incoming, Outgoing};
use agentctl_types::{AgentState, Call, Observation, Project, Split};
use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::popup::MenuResult;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::palette;
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::testing::{
    assert_effects, choose, left_click, opened_menu, panes, place, plugin, press, right_click, screen, tabs, terminal,
};

fn two_agents() -> Vec<Observation> {
    vec![agent("main", 2, 7, AgentState::Working), agent("elsewhere", 5, 1, AgentState::Idle)]
}

fn pushes(effects: &[Fx]) -> Vec<(Vec<u32>, Badges)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Fx::Ext(Outgoing::Push { to, json, .. }) => Some((to.clone(), serde_json::from_str(json).unwrap())),
            _ => None,
        })
        .collect()
}

fn key(key: Key) -> Ev {
    Event::Key(key)
}

#[test]
fn a_list_arriving_shows_each_agent_with_its_state_branch_and_place() {
    let mut view = running();
    show(&mut view, &two_agents());
    let screen = screen(&mut view, 20, 40);

    let mine = screen.line("wt/7");
    assert!(mine.contains('●') && mine.contains("proj7") && !mine.contains("elsewhere"), "{mine}");
    let other = screen.line("wt/1");
    assert!(other.contains('○') && other.contains("proj1") && other.contains("elsewhere"), "{other}");
    assert!(screen.line_of("wt/7") < screen.line_of("wt/1"), "in the order agentctl listed them");
    assert!(screen.shows("order: grouped"));
}

#[test]
fn without_agents_the_sidebar_says_so() {
    let mut view = running();
    let screen = screen(&mut view, 20, 40);
    assert!(screen.shows("(no agents)") && screen.shows("order: grouped"), "the order line is there even when the list is empty");
}

#[test]
fn a_list_that_cannot_be_read_keeps_the_rows_shows_why_and_the_next_good_list_clears_it() {
    let mut view = running();
    show(&mut view, &two_agents());

    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Err("exit 127: agentctl: command not found".into()) });
    let failed = screen(&mut view, 20, 60);
    assert!(failed.shows("exit 127: agentctl: command not found") && failed.shows("wt/7"));
    // it tries again (and the first timer asks shep too)
    assert_effects(view.handle(Event::Timer), vec![Fx::SetTimeout(REFRESH_SECS), Fx::Run(Cmd::Agentctl(Call::List)), Fx::Run(Cmd::ShepPs)]);

    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Ok("not json".into()) });
    assert!(screen(&mut view, 20, 60).shows("agentctl list:"));

    view.handle(Event::Timer);
    view.handle(listed(&two_agents()));
    assert!(!screen(&mut view, 20, 60).shows("agentctl list:"));
}

#[test]
fn a_poll_that_brings_the_same_list_or_the_same_failure_does_not_ask_to_redraw() {
    let mut view = running();
    view.take_dirty();
    let failed = || Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Err("exit 1: down".into()) };

    view.handle(listed(&two_agents()));
    assert!(view.take_dirty(), "a new list is drawn");
    view.handle(listed(&two_agents()));
    assert!(!view.take_dirty(), "the same list again changes nothing on the screen");

    view.handle(failed());
    assert!(view.take_dirty(), "the failure is shown");
    view.handle(failed());
    assert!(!view.take_dirty(), "the same failure again changes nothing on the screen");
    view.handle(listed(&two_agents()));
    assert!(view.take_dirty(), "the next good list takes the failure away");

    view.handle(listed(&[agent("main", 2, 7, AgentState::Idle)]));
    assert!(view.take_dirty(), "a changed list is drawn");
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Open { path: "a".into(), cwd: "/w".into() }), result: Ok(String::new()) });
    assert!(view.take_dirty(), "the result of any other command is drawn as before");
}

#[test]
fn a_hint_goes_away_with_the_next_key() {
    let mut view = running();
    view.handle(Event::CmdDone {
        cmd: Cmd::Agentctl(Call::Open { path: "a".into(), cwd: "/w".into() }),
        result: Err("exit 1: no such file".into()),
    });
    assert!(screen(&mut view, 20, 60).shows("exit 1: no such file"));
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 60).shows("no such file"));
}

#[test]
fn the_view_asks_agentctl_when_it_starts_and_on_a_timer_but_never_while_an_answer_is_pending() {
    let mut view = View::default();
    assert_effects(
        view.handle(Event::Granted),
        vec![Fx::SetSelectable(false), Fx::SetTimeout(REFRESH_SECS), Fx::Ext(Outgoing::LoadOrder), Fx::Run(Cmd::Agentctl(Call::List))],
    );
    assert_eq!(
        view.handle(Event::Timer),
        [Fx::SetTimeout(REFRESH_SECS), Fx::Run(Cmd::ShepPs)],
        "still waiting for agentctl's first answer; shep is asked on the timer"
    );
    view.handle(listed(&[]));
    assert_effects(view.handle(Event::Timer), vec![Fx::SetTimeout(REFRESH_SECS), Fx::Run(Cmd::Agentctl(Call::List))]);
}

#[test]
fn a_view_in_the_background_tab_does_not_ask_until_its_tab_comes_to_the_front() {
    let mut view = View::default();
    arrange(&mut view, tabs(2));
    view.handle(listed(&[]));
    assert_eq!(view.handle(Event::Timer), [Fx::SetTimeout(REFRESH_SECS)]);
    let effects = view.handle(Event::Tabs(tabs(1)));
    assert!(effects.contains(&Fx::Run(Cmd::Agentctl(Call::List))), "it asks at once when its tab comes to the front");
    assert!(effects.contains(&Fx::Ext(Outgoing::LoadOrder)), "and reads the order shared by every tab");
}

#[test]
fn a_session_nobody_watches_is_not_asked_and_a_stuck_request_is_given_up_after_10_seconds() {
    let mut view = View::default();
    view.layout_mut().now = 100;
    arrange(&mut view, tabs(2));
    view.handle(listed(&[]));
    view.handle(Event::Ext(Incoming::Attached { clients: 0 }));
    assert_eq!(view.handle(Event::Timer), [Fx::SetTimeout(REFRESH_SECS)], "nobody is attached");
    assert!(!view.handle(Event::Tabs(tabs(1))).contains(&Fx::Run(Cmd::Agentctl(Call::List))), "not even when its tab comes to the front");

    view.handle(Event::Ext(Incoming::Attached { clients: 1 }));
    assert_effects(view.handle(Event::Timer), vec![Fx::SetTimeout(REFRESH_SECS), Fx::Run(Cmd::Agentctl(Call::List)), Fx::Run(Cmd::ShepPs)]);
    view.layout_mut().now = 109;
    assert_eq!(view.handle(Event::Timer), [Fx::SetTimeout(REFRESH_SECS)], "still waiting");
    view.layout_mut().now = 110;
    assert_effects(view.handle(Event::Timer), vec![Fx::SetTimeout(REFRESH_SECS), Fx::Run(Cmd::Agentctl(Call::List))]);
}

#[test]
fn closing_or_removing_refreshes_the_list_at_once_and_a_failure_is_shown() {
    let cmds = [
        Cmd::ClosePane { session: "main".into(), pane_id: 7 },
        Cmd::Agentctl(Call::Remove { path: "/w".into(), delete_branch: false, force: false }),
    ];
    for cmd in cmds {
        let mut view = running();
        assert_eq!(
            view.handle(Event::CmdDone { cmd: cmd.clone(), result: Ok(String::new()) }),
            [Fx::Run(Cmd::Agentctl(Call::List))],
            "{cmd:?}"
        );
        let mut failing = running();
        failing.handle(Event::CmdDone { cmd, result: Err("refused: branch b already exists".into()) });
        assert!(screen(&mut failing, 20, 60).shows("refused: branch b already exists"));
    }
}

#[test]
fn a_new_list_sends_the_badges_to_the_workspaces_pane_once_and_marks_the_panes_whose_paths_can_be_clicked() {
    let mut view = running();
    let agents = vec![agent("main", 2, 7, AgentState::Blocked), agent("other", 3, 4, AgentState::Idle)];

    let effects = show(&mut view, &agents);

    let sent = pushes(&effects);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0].0, [8], "to the workspaces pane");
    assert_eq!((sent[0].1.source.as_str(), sent[0].1.bar.as_str()), ("agents", "1!"));
    assert_eq!(sent[0].1.tabs, [(2, "!".to_string())].into(), "only this session's tabs");
    assert!(effects.contains(&Fx::Ext(Outgoing::SetHighlights { pane_id: 7, cwd: "/work/proj7".into() })));
    assert_eq!(effects.len(), 2, "nothing for the other session's pane");

    assert!(show(&mut view, &agents).is_empty(), "the same list sends and marks nothing again");
}

#[test]
fn a_changed_state_sends_the_badges_again_and_a_changed_directory_marks_the_pane_again() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    let changed = show(&mut view, &[agent("main", 2, 7, AgentState::Idle)]);
    assert_eq!(pushes(&changed).len(), 1);
    assert!(!changed.iter().any(|effect| matches!(effect, Fx::Ext(Outgoing::SetHighlights { .. }))));

    let mut moved = agent("main", 2, 7, AgentState::Idle);
    moved.cwd = "/work/other".into();
    let effects = show(&mut view, &[moved]);
    assert!(effects.contains(&Fx::Ext(Outgoing::SetHighlights { pane_id: 7, cwd: "/work/other".into() })));
    assert!(pushes(&effects).is_empty(), "the badges did not change");
}

#[test]
fn coming_back_to_a_tab_sends_the_badges_again_because_another_view_wrote_over_them() {
    let mut view = running();
    let working = vec![agent("main", 2, 7, AgentState::Working)];
    assert_eq!(pushes(&show(&mut view, &working)).len(), 1);

    view.handle(Event::Tabs(tabs(2)));
    let back = view.handle(Event::Tabs(tabs(1)));
    assert!(back.contains(&Fx::Run(Cmd::Agentctl(Call::List))));
    assert!(pushes(&back).is_empty(), "nothing is sent before the new list arrives");
    assert_eq!(pushes(&show(&mut view, &working)).len(), 1, "the same list is sent again after coming back");
}

#[test]
fn badges_wait_for_the_first_list_so_they_cannot_wipe_another_views_marks() {
    let mut view = View::default();
    view.handle(Event::Granted);
    let effects = arrange(&mut view, tabs(1));
    assert!(pushes(&effects).is_empty());
}

#[test]
fn a_clicked_path_opens_through_agentctl_and_garbage_does_not() {
    let mut view = running();
    let mut click = |matched: &str| view.handle(Event::Ext(Incoming::Highlight { matched: matched.into(), cwd: "/w".into() }));
    assert_eq!(click("(src/a.rs:3)"), [Fx::Run(Cmd::Agentctl(Call::Open { path: "src/a.rs:3".into(), cwd: "/w".into() }))]);
    assert!(click("()").is_empty());
}

#[test]
fn j_and_k_move_the_selection_within_the_rows_and_stop_at_the_ends() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    assert_eq!(screen(&mut view, 20, 40).selected_line(), None, "nothing is selected at first");
    let selected = |event: Ev, view: &mut View| {
        view.handle(event);
        screen(view, 20, 40).selected_line().map(|line| line.contains("wt/7"))
    };
    assert_eq!(selected(press('j'), &mut view), Some(true));
    assert_eq!(selected(key(Key::Down), &mut view), Some(false));
    assert_eq!(selected(press('j'), &mut view), Some(false), "it stops at the last row");
    assert_eq!(selected(press('k'), &mut view), Some(true));
    assert_eq!(selected(key(Key::Up), &mut view), Some(true), "it stops at the first row");
}

#[test]
fn enter_goes_to_the_selected_agent_in_this_session_or_switches_to_the_other_session() {
    let mut view = running();
    show(&mut view, &two_agents());
    screen(&mut view, 20, 40);
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    view.handle(press('j'));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }]);
    view.handle(press('j'));
    assert_eq!(view.handle(key(Key::Enter)), [Fx::SwitchSessionPane { name: "elsewhere".into(), pane_id: 1 }]);
}

#[test]
fn an_agent_whose_pane_has_gone_is_reported_instead_of_followed() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 99, AgentState::Working)]);
    screen(&mut view, 20, 40);
    view.handle(press('j'));
    assert!(view.handle(key(Key::Enter)).is_empty());
    assert!(screen(&mut view, 20, 40).shows("agent pane not found"));
}

#[test]
fn a_click_selects_a_row_and_a_double_click_goes_to_it_and_scrolling_moves_the_selection() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    let line = screen(&mut view, 20, 40).line_of("wt/8");

    assert!(view.handle(left_click(line, 1000)).is_empty());
    assert!(screen(&mut view, 20, 40).selected_line().is_some_and(|l| l.contains("wt/8")));
    assert_effects(view.handle(left_click(line, 1100)), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 8 }]);
    assert!(view.handle(left_click(line, 5000)).is_empty(), "a slow second click is a new first click");

    view.handle(Event::Mouse(zellij_plugin_kit::core::event::Mouse::ScrollUp));
    assert!(screen(&mut view, 20, 40).selected_line().is_some_and(|l| l.contains("wt/7")));
    view.handle(Event::Mouse(zellij_plugin_kit::core::event::Mouse::ScrollDown));
    assert!(screen(&mut view, 20, 40).selected_line().is_some_and(|l| l.contains("wt/8")));
}

#[test]
fn o_switches_the_order_and_asks_to_save_it() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Blocked)]);
    let first_is_blocked = |view: &mut View| {
        let screen = screen(view, 20, 40);
        screen.line_of("wt/8") < screen.line_of("wt/7")
    };
    assert!(!first_is_blocked(&mut view) && screen(&mut view, 20, 40).shows("order: grouped"));
    assert_eq!(view.handle(press('o')), [Fx::Ext(Outgoing::SaveOrder(Order::Priority))]);
    assert!(first_is_blocked(&mut view) && screen(&mut view, 20, 40).shows("order: priority"), "the blocked one comes first");
    assert_eq!(view.handle(press('o')), [Fx::Ext(Outgoing::SaveOrder(Order::Grouped))]);
    assert!(!first_is_blocked(&mut view));
}

#[test]
fn the_order_line_is_at_the_top_and_clicking_it_switches_the_order_without_moving_the_selection() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Blocked)]);
    let screen_now = screen(&mut view, 20, 40);
    let top = screen_now.line_of("order: grouped");
    assert_eq!(top, 0);
    assert!(screen_now.selected_line().is_none(), "the order line is not selectable");

    view.handle(press('j'));
    assert_eq!(view.handle(left_click(top, 1000)), [Fx::Ext(Outgoing::SaveOrder(Order::Priority))]);
    let after = screen(&mut view, 20, 40);
    assert!(after.shows("order: priority") && after.line_of("wt/8") < after.line_of("wt/7"));
    assert!(
        after.selected_line().is_some_and(|line| line.contains("wt/7")),
        "j had selected the first row (wt/7); the same agent stays selected"
    );
    assert_eq!(
        view.handle(left_click(top, 1100)),
        [Fx::Ext(Outgoing::SaveOrder(Order::Grouped))],
        "a fast second click is two switches, not a double click"
    );
    view.handle(press('k'));
    view.handle(press('k'));
    assert!(
        screen(&mut view, 20, 40).selected_line().is_some_and(|line| line.contains("wt/7")),
        "k at the first agent does not go up to the order line"
    );
}

#[test]
fn the_order_saved_by_another_tab_is_loaded_when_this_tab_comes_to_the_front_and_an_unreadable_save_changes_nothing() {
    let mut view = View::default();
    assert!(view.handle(Event::Granted).contains(&Fx::Ext(Outgoing::LoadOrder)));
    view.handle(Event::Ext(Incoming::Order(Some(Order::Priority))));
    assert!(screen(&mut view, 20, 40).shows("(no agents)"));
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    assert!(screen(&mut view, 20, 40).shows("order: priority"));
    view.handle(Event::Ext(Incoming::Order(None)));
    assert!(screen(&mut view, 20, 40).shows("order: priority"), "an unreadable save keeps the current order");

    arrange(&mut view, tabs(2));
    assert!(arrange(&mut view, tabs(1)).contains(&Fx::Ext(Outgoing::LoadOrder)));
}

#[test]
fn right_clicking_an_agent_opens_its_menu_beside_the_sidebar_at_that_row() {
    let mut view = running();
    show(&mut view, &two_agents());
    let line = screen(&mut view, 20, 32).line_of("wt/1");

    let effects = view.handle(right_click(line));

    let [Fx::OpenPopup { spec, origin, url, line: at, column, width, height }] = effects.as_slice() else { panic!("{effects:?}") };
    assert_eq!((*origin, url.as_str(), *column), (9, URL, 32), "this pane opens it, in its own plugin, right of the sidebar");
    assert_eq!((*width, *height), spec.popup_size());
    assert_eq!(*at, 1 + line, "the sidebar starts one row down");
    assert_eq!(spec.title, "wt/1");
    assert_eq!(spec.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Focus", "Remove worktree...", "Close pane"]);
    assert!(screen(&mut view, 20, 32).selected_line().is_some_and(|l| l.contains("wt/1")), "the row is selected");
}

#[test]
fn a_menu_near_the_bottom_is_moved_up_to_fit_and_a_blank_line_opens_nothing() {
    let mut view = running();
    let agents: Vec<Observation> = (7..=10).map(|pane| agent("main", 2, pane, AgentState::Idle)).collect();
    show(&mut view, &agents);
    let shown = screen(&mut view, 6, 32);
    let effects = view.handle(right_click(shown.line_of("wt/10")));
    let Some(Fx::OpenPopup { line, height, .. }) = effects.into_iter().next() else { panic!("no popup") };
    assert_eq!(line + height, 1 + 6, "it ends where the sidebar ends");

    assert!(view.handle(right_click(shown.line_of("order:"))).is_empty());
    assert!(view.handle(right_click(40)).is_empty());
}

#[test]
fn m_opens_the_menu_of_the_selected_agent() {
    let mut view = running();
    show(&mut view, &two_agents());
    screen(&mut view, 20, 32);
    assert!(view.handle(press('m')).is_empty(), "nothing is selected");
    view.handle(press('j'));
    let spec = opened_menu(&view.handle(press('m'))).expect("a menu");
    assert_eq!(spec.title, "wt/7");
}

#[test]
fn choosing_from_the_menu_focuses_closes_the_pane_or_removes_the_worktree() {
    let mut view = running();
    show(&mut view, &two_agents());
    let menu = |view: &mut View, text: &str| {
        let line = screen(view, 20, 32).line_of(text);
        opened_menu(&view.handle(right_click(line))).expect("a menu")
    };
    let pick = |view: &mut View, text: &str, label: &str| {
        let result = choose(&menu(view, text), label, None).expect("an item");
        view.handle(Event::MenuResult(result))
    };
    assert_effects(pick(&mut view, "wt/7", "Focus"), vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }]);
    assert_eq!(pick(&mut view, "wt/1", "Focus"), [Fx::SwitchSessionPane { name: "elsewhere".into(), pane_id: 1 }]);
    assert_eq!(pick(&mut view, "wt/1", "Close pane"), [Fx::Run(Cmd::ClosePane { session: "elsewhere".into(), pane_id: 1 })]);

    let target = menu(&mut view, "wt/7").target;
    for (item, delete_branch, force) in
        [("remove", false, false), ("remove_branch", true, false), ("force_remove", false, true), ("force_remove_branch", true, true)]
    {
        let result = MenuResult { target: target.clone(), item: item.into(), text: None, next: None };
        assert_eq!(
            view.handle(Event::MenuResult(result)),
            [Fx::Run(Cmd::Agentctl(Call::Remove { path: "/work/proj7".into(), delete_branch, force }))],
            "{item}"
        );
    }
}

#[test]
fn a_menu_result_that_makes_no_sense_does_nothing() {
    let mut view = running();
    show(&mut view, &two_agents());
    let line = screen(&mut view, 20, 32).line_of("wt/7");
    let target = opened_menu(&view.handle(right_click(line))).unwrap().target;
    for (target, item) in [(target.as_str(), "unknown"), (target.as_str(), "new_worktree"), ("not json", "focus"), (target.as_str(), "")] {
        let result = MenuResult { target: target.into(), item: item.into(), text: None, next: None };
        assert!(view.handle(Event::MenuResult(result)).is_empty(), "{target:?} {item:?}");
    }
}

#[test]
fn when_the_menu_cannot_open_the_view_says_so_and_stops_trying() {
    let mut view = running();
    show(&mut view, &two_agents());
    view.handle(Event::MenuFailed);
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
    view.handle(press('x'));
    let line = screen(&mut view, 20, 32).line_of("wt/7");
    assert!(view.handle(right_click(line)).is_empty());
    assert!(screen(&mut view, 20, 32).shows("menu unavailable"));
}

#[test]
fn creating_a_worktree_is_left_to_workspaces() {
    let mut view = running();
    assert!(view.handle(Event::Sidebar(SidebarCmd::NewWorktree)).is_empty());
    assert!(view.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: Some("/w".into()) })).is_empty(), "nobody asked");
}

#[test]
fn creating_a_group_is_left_to_workspaces() {
    assert!(running().handle(Event::Sidebar(SidebarCmd::NewGroup)).is_empty());
}

#[test]
fn n_lists_the_projects_that_exist_and_enter_opens_the_chosen_one_as_a_workspace() {
    let mut view = running();
    assert_eq!(view.handle(press('N')), [Fx::Run(Cmd::Agentctl(Call::Projects))]);
    assert!(screen(&mut view, 20, 40).shows("(loading...)"));

    let projects = [
        Project { path: "/p/x".into(), name: "x".into(), exists: true, ..Project::default() },
        Project { path: "/p/gone".into(), name: "gone".into(), exists: false, ..Project::default() },
        Project { path: "/p/y".into(), name: "y".into(), exists: true, ..Project::default() },
    ];
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Projects), result: Ok(serde_json::to_string(&projects).unwrap()) });
    let shown = screen(&mut view, 20, 40);
    assert!(shown.shows("New workspace") && shown.line("x").contains("/p/x") && !shown.shows("gone") && !shown.shows("(loading..."));
    assert_eq!(shown.selected_line().map(|l| l.contains("/p/x")), Some(true), "the first project is selected");

    view.handle(press('j'));
    assert_eq!(screen(&mut view, 20, 40).selected_line().map(|l| l.contains("/p/y")), Some(true));
    view.handle(press('k'));
    assert_eq!(screen(&mut view, 20, 40).selected_line().map(|l| l.contains("/p/x")), Some(true), "k goes back up");
    view.handle(press('j'));
    assert_eq!(view.handle(key(Key::Enter)), [Fx::Run(Cmd::Agentctl(Call::Workspace { repo: "/p/y".into() }))]);
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Workspace { repo: "/p/y".into() }), result: Ok(String::new()) });
    assert!(!screen(&mut view, 20, 40).shows("New workspace"), "the picker closes once the workspace is opened");
}

fn projects_arrive(view: &mut View) {
    let projects = [
        Project { path: "/p/x".into(), name: "x".into(), exists: true, ..Project::default() },
        Project { path: "/p/y".into(), name: "y".into(), exists: true, ..Project::default() },
    ];
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Projects), result: Ok(serde_json::to_string(&projects).unwrap()) });
}

fn opening(repo: &str) -> Fx {
    Fx::Run(Cmd::Agentctl(Call::Workspace { repo: repo.into() }))
}

#[test]
fn enter_in_the_picker_opens_one_workspace_until_agentctl_answers_whether_it_succeeds_or_fails() {
    let mut view = running();
    view.handle(press('N'));
    projects_arrive(&mut view);
    assert_eq!(view.handle(key(Key::Enter)), [opening("/p/x")]);
    assert!(view.handle(key(Key::Enter)).is_empty(), "pressed again before agentctl answers");

    // 開き直したピッカーからも、答えが来るまでは走らせない
    view.handle(key(Key::Esc));
    view.handle(press('N'));
    projects_arrive(&mut view);
    view.handle(press('j'));
    assert!(view.handle(key(Key::Enter)).is_empty(), "the first one is still running");

    for result in [Err("exit 1: boom".to_string()), Ok(String::new())] {
        view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Workspace { repo: "/p/x".into() }), result });
        view.handle(press('N'));
        projects_arrive(&mut view);
        assert_eq!(view.handle(key(Key::Enter)), [opening("/p/x")], "the answer lets the next one run");
    }
}

#[test]
fn the_mouse_over_the_picker_does_not_move_the_selection_of_the_list_behind_it() {
    // (操作、ピッカーを開く前に選ぶ行)。どれも、ピッカーが無ければ選択を動かす向き
    let cases = |line| {
        [
            (Event::Mouse(Mouse::ScrollDown), "wt/7"),
            (Event::Mouse(Mouse::ScrollUp), "wt/8"),
            (left_click(line, 1000), "wt/7"),
            (right_click(line), "wt/7"),
        ]
    };
    let mut probe = running();
    show(&mut probe, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
    let line = screen(&mut probe, 20, 40).line_of("wt/8");
    for (event, chosen) in cases(line) {
        let mut view = running();
        show(&mut view, &[agent("main", 2, 7, AgentState::Working), agent("main", 2, 8, AgentState::Idle)]);
        view.handle(press('j'));
        if chosen == "wt/8" {
            view.handle(press('j'));
        }
        view.handle(press('N'));
        projects_arrive(&mut view);
        assert!(view.handle(event.clone()).is_empty(), "{event:?}");
        view.handle(key(Key::Esc));
        let selected = screen(&mut view, 20, 40).selected_line().map(str::to_string);
        assert!(selected.as_deref().is_some_and(|l| l.contains(chosen)), "{event:?} moved the list behind the picker to {selected:?}");
    }
}

#[test]
fn the_project_list_can_be_left_with_escape_and_a_failure_to_list_is_shown() {
    let mut view = running();
    view.handle(press('N'));
    view.handle(key(Key::Esc));
    assert!(!screen(&mut view, 20, 40).shows("New workspace"));

    view.handle(press('N'));
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(Call::Projects), result: Err("exit 1: boom".into()) });
    let shown = screen(&mut view, 20, 40);
    assert!(shown.shows("exit 1: boom") && !shown.shows("New workspace"));

    view.handle(press('N'));
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing to choose while loading");
}

#[test]
fn the_collapse_keybind_hides_only_the_active_tabs_view() {
    let mut view = running();
    show(&mut view, &two_agents());
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse)), [Fx::SetCollapsed(true)]);
    let collapsed = screen(&mut view, 20, 40);
    assert!(collapsed.lines.iter().all(String::is_empty), "no text");
    assert_eq!(collapsed.raw.len(), 20, "but the pane is still painted with the panel colour");
    assert!(collapsed.raw.iter().all(|line| line.starts_with(&palette::bg(palette::PANEL)) && strip_ansi(line).chars().count() == 40));
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse)), [Fx::SetCollapsed(false)]);
    assert!(screen(&mut view, 20, 40).shows("wt/7"));

    let mut background = running();
    background.handle(Event::Tabs(tabs(2)));
    assert!(background.handle(Event::Sidebar(SidebarCmd::Collapse)).is_empty());
}

#[test]
fn borrowing_the_focus_ends_with_escape_back_to_the_previous_pane_or_with_an_action_that_moves_focus() {
    let mut view = running();
    show(&mut view, &two_agents());
    screen(&mut view, 20, 32);
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetSelectable(true), Fx::FocusSelf]);
    assert!(view.handle(press('j')).is_empty(), "moving inside the sidebar keeps the focus");
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert!(view.handle(key(Key::Esc)).is_empty(), "the focus is not borrowed any more");

    view.handle(Event::Sidebar(SidebarCmd::Focus));
    view.handle(press('k'));
    assert_effects(
        view.handle(key(Key::Enter)),
        vec![Fx::FocusTab { position: 1 }, Fx::FocusPane { pane_id: 7 }, Fx::SetSelectable(false)],
    );
}

#[test]
fn borrowing_the_focus_again_while_the_sidebar_has_it_still_gives_it_back_to_the_first_pane() {
    let mut view = running();
    screen(&mut view, 20, 32);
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
            (0, vec![own, plugin(8, crate::common::WORKSPACES_URL), terminal(10, 32, 0, false)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    );
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
}

#[test]
fn borrowing_the_focus_again_after_it_moved_to_another_terminal_gives_it_back_to_that_terminal() {
    let mut view = running();
    screen(&mut view, 20, 32);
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
            (0, vec![own, plugin(8, crate::common::WORKSPACES_URL), terminal(10, 32, 0, false), terminal(13, 32, 5, true)]),
            (1, vec![terminal(7, 32, 0, false), terminal(8, 32, 5, false)]),
        ]),
    );
    view.handle(Event::Sidebar(SidebarCmd::Focus));
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 13 }]);
}

#[test]
fn borrowing_the_focus_expands_a_collapsed_sidebar_and_escape_closes_the_picker_before_giving_the_focus_back() {
    let mut view = running();
    view.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetCollapsed(false), Fx::SetSelectable(true), Fx::FocusSelf]);
    view.handle(press('N'));
    assert!(view.handle(key(Key::Esc)).is_empty(), "the first Escape closes the picker");
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
}

fn new_pane(split: Split, pane_id: Option<u32>, fallback: Option<&str>) -> Fx {
    Fx::Run(Cmd::Agentctl(Call::NewPane { split, pane_id, session: Some("main".into()), fallback_cwd: fallback.map(Into::into) }))
}

#[test]
fn a_new_pane_asks_the_directory_of_the_focused_terminal_and_opens_beside_it_in_the_claude_worktree() {
    let mut view = running();

    assert_eq!(view.handle(Event::Ext(Incoming::NewPane(Split::Right))), [Fx::Ext(Outgoing::QueryCwd { pane_id: 10 })]);
    let effects = view.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: Some("/work/a".into()) }));

    assert_eq!(effects, [new_pane(Split::Right, Some(10), Some("/work/a"))]);
    view.handle(Event::Ext(Incoming::NewPane(Split::Down)));
    assert_eq!(
        view.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: Some("/work/b".into()) })),
        [new_pane(Split::Down, Some(10), Some("/work/b"))]
    );
}

#[test]
fn a_new_pane_still_opens_when_the_directory_of_the_focused_terminal_is_unknown() {
    let mut view = running();
    view.handle(Event::Ext(Incoming::NewPane(Split::Down)));

    assert_eq!(view.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: None })), [new_pane(Split::Down, Some(10), None)]);
}

#[test]
fn a_new_pane_still_opens_when_no_terminal_is_focused() {
    let mut view = View::default();
    let mut own = plugin(9, URL);
    own.y = 1;
    place(&mut view, "main", 9, tabs(1), panes(vec![(0, vec![own, terminal(10, 32, 0, false)])]));

    assert_eq!(view.handle(Event::Ext(Incoming::NewPane(Split::Right))), [new_pane(Split::Right, None, None)]);
}

#[test]
fn only_the_view_of_the_active_tab_opens_a_new_pane() {
    let mut background = running();
    background.handle(Event::Tabs(tabs(2)));

    assert!(background.handle(Event::Ext(Incoming::NewPane(Split::Right))).is_empty());
    assert!(background.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: Some("/w".into()) })).is_empty(), "nothing was asked");
}

#[test]
fn an_answer_nobody_asked_for_opens_nothing_and_a_failed_open_is_shown() {
    let mut view = running();
    assert!(view.handle(Event::Ext(Incoming::Cwd { pane_id: 10, cwd: Some("/w".into()) })).is_empty());

    let call = Call::NewPane { split: Split::Right, pane_id: Some(10), session: Some("main".into()), fallback_cwd: None };
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(call), result: Err("io: zellij new-pane failed".into()) });

    assert!(screen(&mut view, 20, 60).shows("zellij new-pane failed"));
}

#[test]
fn a_new_pane_that_opens_clears_the_hint_of_an_earlier_failure() {
    let mut view = running();
    let call = || Call::NewPane { split: Split::Right, pane_id: Some(10), session: Some("main".into()), fallback_cwd: None };
    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(call()), result: Err("io: zellij new-pane failed".into()) });
    assert!(screen(&mut view, 20, 60).shows("zellij new-pane failed"));

    view.handle(Event::CmdDone { cmd: Cmd::Agentctl(call()), result: Ok("{}".into()) });

    assert!(!screen(&mut view, 20, 60).shows("zellij new-pane failed"));
}

fn shep_ps(rows: &[(u32, &str, &str)]) -> Ev {
    let processes: Vec<String> = std::iter::once(
        r#"{"kind":"daemon","pid":1,"state":"running","url":"http://localhost:4050"}"#.to_string(),
    )
    .chain(rows.iter().map(|(pid, state, name)| {
        format!(
            r#"{{"kind":"feature-agent","pid":{pid},"state":"{state}","featureName":"{name}","featureShortId":"f{pid}","uptimeMs":120000}}"#
        )
    }))
    .collect();
    Event::CmdDone { cmd: Cmd::ShepPs, result: Ok(format!(r#"{{"processes":[{}]}}"#, processes.join(","))) }
}

fn shep_tui() -> Fx {
    Fx::Run(Cmd::ShepTui { session: "main".into() })
}

#[test]
fn shep_is_asked_at_most_every_10_seconds_and_never_while_an_answer_is_pending() {
    let mut view = View::default();
    view.layout_mut().now = 100;
    assert!(!view.handle(Event::Granted).contains(&Fx::Run(Cmd::ShepPs)), "not before the tabs say this view is in front");
    arrange(&mut view, tabs(1));
    view.handle(listed(&[]));
    assert!(view.handle(Event::Timer).contains(&Fx::Run(Cmd::ShepPs)), "the timer asks");
    view.layout_mut().now = 100 + SHEP_REFRESH_SECS;
    assert!(!view.handle(Event::Timer).contains(&Fx::Run(Cmd::ShepPs)), "the first answer has not come yet");

    view.handle(shep_ps(&[]));
    view.layout_mut().now = 100 + SHEP_REFRESH_SECS + 1;
    assert!(view.handle(Event::Timer).contains(&Fx::Run(Cmd::ShepPs)));
    view.handle(shep_ps(&[]));
    view.layout_mut().now = 100 + 2 * SHEP_REFRESH_SECS;
    assert!(!view.handle(Event::Timer).contains(&Fx::Run(Cmd::ShepPs)), "asked less than 10 seconds ago");
    view.handle(Event::Tabs(tabs(2)));
    assert!(!view.handle(Event::Tabs(tabs(1))).contains(&Fx::Run(Cmd::ShepPs)), "coming to the front keeps the interval");

    view.handle(Event::Ext(Incoming::Attached { clients: 0 }));
    view.layout_mut().now = 200;
    assert!(!view.handle(Event::Timer).contains(&Fx::Run(Cmd::ShepPs)), "nobody is attached");
}

#[test]
fn what_shep_runs_is_listed_under_the_agents_without_the_daemon() {
    let mut view = running();
    show(&mut view, &two_agents());
    view.handle(shep_ps(&[(10, "running", "Sidebar"), (11, "crashed", "Audit")]));
    let screen = screen(&mut view, 20, 40);

    let title = screen.line_of("shep ↗");
    assert!(screen.line_of("wt/1") < title, "below the agents");
    assert_eq!(screen.line_of("● Sidebar f10 2m"), title + 1);
    assert_eq!(screen.line_of("! Audit f11"), title + 2);
    assert!(!screen.shows("localhost:4050") && !screen.shows("pid 1"), "the daemon is not work");
}

#[test]
fn without_shep_or_with_a_failing_shep_there_is_no_shep_section_and_no_hint() {
    let mut view = running();
    view.handle(shep_ps(&[(10, "running", "Sidebar")]));
    assert!(screen(&mut view, 20, 40).shows("Sidebar"));

    view.handle(Event::CmdDone { cmd: Cmd::ShepPs, result: Err("exit 127: shep: command not found".into()) });
    let failed = screen(&mut view, 20, 60);
    assert!(!failed.shows("shep"), "neither the section nor the error:\n{}", failed.lines.join("\n"));
    assert!(failed.shows("(no agents)"));

    view.handle(Event::CmdDone { cmd: Cmd::ShepPs, result: Ok("not json".into()) });
    assert!(!screen(&mut view, 20, 60).shows("shep"));
    view.handle(shep_ps(&[]));
    assert!(!screen(&mut view, 20, 60).shows("shep ↗"), "nothing running, no section");
}

#[test]
fn the_shep_title_opens_the_tui_and_so_do_enter_and_a_double_click_on_a_shep_row() {
    let mut view = running();
    show(&mut view, &[agent("main", 2, 7, AgentState::Working)]);
    view.handle(shep_ps(&[(10, "running", "Sidebar")]));
    let screen_now = screen(&mut view, 20, 40);

    let title = screen_now.line_of("shep ↗");
    assert_eq!(view.handle(left_click(title, 1_000)), [shep_tui()]);
    assert!(view.handle(left_click(title, 1_100)).is_empty(), "a quick second click does not open a second TUI");
    assert_eq!(view.handle(left_click(title, 3_000)), [shep_tui()]);

    let row = screen_now.line_of("Sidebar");
    assert!(view.handle(left_click(row, 5_000)).is_empty(), "one click only selects");
    assert!(screen(&mut view, 20, 40).selected_line().is_some_and(|line| line.contains("Sidebar")));
    assert_eq!(view.handle(left_click(row, 5_100)), [shep_tui()]);

    let mut keyed = running();
    show(&mut keyed, &[agent("main", 2, 7, AgentState::Working)]);
    keyed.handle(shep_ps(&[(10, "running", "Sidebar")]));
    keyed.handle(key(Key::Down));
    keyed.handle(key(Key::Down));
    let shown = screen(&mut keyed, 20, 40);
    assert!(shown.selected_line().is_some_and(|line| line.contains("Sidebar")), "j / k step over the title to the shep row");
    assert_eq!(keyed.handle(key(Key::Enter)), [shep_tui()]);

    keyed.handle(Event::CmdDone { cmd: Cmd::ShepTui { session: "main".into() }, result: Err("exit 1: no session".into()) });
    assert!(screen(&mut keyed, 20, 60).shows("exit 1: no session"), "a failure to open is shown");
}

#[test]
fn a_shep_row_that_is_gone_is_no_longer_selected() {
    let mut view = running();
    view.handle(shep_ps(&[(10, "running", "Sidebar"), (11, "running", "Audit")]));
    view.handle(key(Key::Down));
    view.handle(key(Key::Down));
    assert!(screen(&mut view, 20, 40).selected_line().is_some_and(|line| line.contains("Audit")));
    view.handle(shep_ps(&[(10, "running", "Sidebar")]));
    assert_eq!(screen(&mut view, 20, 40).selected_line(), None);
}
