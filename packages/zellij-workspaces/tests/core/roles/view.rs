mod machine;

use std::collections::BTreeMap;

use crate::common::{arrange, running, URL};
use zellij_plugin_kit::core::badges::Badges;
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::popup::{MenuResult, MenuSpec};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::testing::{assert_effects, choose, left_click, opened_menu, press, right_click, screen, tab, tabs};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::popup::Popup;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::roles::REFRESH_SECS;
use zellij_workspaces::core::{Ev, Fx, Incoming, Outgoing};

fn sessions(output: &str) -> Ev {
    Event::CmdDone { cmd: Cmd::ListSessions, result: Ok(output.into()) }
}

fn repos(list: &[(u64, &str)]) -> Ev {
    Event::Ext(Incoming::Repos(list.iter().map(|(id, repo)| (*id, repo.into())).collect()))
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
    assert_eq!(view.handle(left_click(line, 1000)), [Fx::Run(Cmd::SessionTabs { session: "other".into() })]);
    let json = r#"[{"position":0,"tab_id":9,"name":"remote","active":true}]"#;
    view.handle(Event::CmdDone { cmd: Cmd::SessionTabs { session: "other".into() }, result: Ok(json.into()) });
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

#[test]
fn the_view_asks_for_the_sessions_when_it_starts_and_on_a_timer_in_the_active_tab_only() {
    let mut view = View::default();
    assert_effects(view.handle(Event::Granted), vec![Fx::SetSelectable(false), Fx::Run(Cmd::ListSessions), Fx::SetTimeout(REFRESH_SECS)]);
    assert_effects(view.handle(Event::Timer), vec![Fx::Run(Cmd::ListSessions), Fx::SetTimeout(REFRESH_SECS)]);

    let mut background = View::default();
    arrange(&mut background, 2);
    assert_eq!(background.handle(Event::Timer), [Fx::SetTimeout(REFRESH_SECS)]);
    assert!(
        background.handle(Event::Tabs(tabs(1))).contains(&Fx::Run(Cmd::ListSessions)),
        "it asks at once when its tab comes to the front"
    );
}

#[test]
fn the_timer_also_fetches_the_tabs_of_every_expanded_live_session() {
    let mut view = running(View::default(), 1);
    with_other_expanded(&mut view);
    assert_effects(
        view.handle(Event::Timer),
        vec![Fx::Run(Cmd::ListSessions), Fx::Run(Cmd::SessionTabs { session: "other".into() }), Fx::SetTimeout(REFRESH_SECS)],
    );
}

#[test]
fn a_failed_command_shows_the_reason_and_the_next_key_clears_it() {
    let mut view = running(View::default(), 1);
    view.handle(Event::CmdDone { cmd: Cmd::ListSessions, result: Err("exit 1: zellij is gone".into()) });
    assert!(screen(&mut view, 20, 60).shows("exit 1: zellij is gone"));
    view.handle(press('x'));
    assert!(!screen(&mut view, 20, 60).shows("zellij is gone"));
}

#[test]
fn the_tree_lists_the_groups_with_the_current_one_open_and_the_active_tab_marked() {
    let view = &mut running(View::default(), 1);
    let shown = screen(view, 20, 32);
    assert_eq!(shown.lines, ["GROUPS", "▼ main", "  ◆ t1", "  ◇ t2", "  ◇ t3", "▶ other"]);
}

#[test]
fn exited_sessions_are_only_counted_until_they_are_expanded() {
    let mut view = running(View::default(), 1);
    view.handle(sessions("main [Created 1m ago] (current)\nother [Created 2m ago]\nold [Created 1d ago] (EXITED - attach to resurrect)\n"));
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("+1 exited") && !shown.shows("old"));
}

#[test]
fn tabs_are_grouped_under_their_repository_and_loose_tabs_go_under_other() {
    let mut view = View::default();
    arrange(&mut view, 1);
    view.handle(repos(&[(1, "/r/a"), (3, "/r/a")]));
    let shown = screen(&mut view, 20, 32);
    assert_eq!(shown.lines, ["a", "  ◆ t1", "  ◇ t3", "other", "  ◇ t2"]);
}

#[test]
fn repositories_with_the_same_name_are_told_apart_by_their_parent_directory() {
    let mut view = View::default();
    arrange(&mut view, 1);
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
fn an_empty_session_list_says_so() {
    let mut view = View::default();
    assert!(screen(&mut view, 20, 32).shows("(no tabs)"));
}

#[test]
fn clicking_a_group_expands_it_and_fetches_its_tabs_and_clicking_again_folds_it() {
    let mut view = running(View::default(), 1);
    with_other_expanded(&mut view);
    let shown = screen(&mut view, 20, 32);
    assert!(shown.shows("▼ other") && shown.line("remote").contains('◆'));

    let line = shown.line_of("▼ other");
    assert!(view.handle(left_click(line, 5000)).is_empty());
    let folded = screen(&mut view, 20, 32);
    assert!(folded.shows("▶ other") && !folded.shows("remote"));
}

#[test]
fn enter_on_the_selected_row_of_a_session_that_has_exited_expands_it_without_asking_for_its_tabs() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(left_click(line, 1000));
    view.handle(sessions("main [Created 1m ago] (current)\nother [Created 2m ago] (EXITED - attach to resurrect)\n"));
    let line = screen(&mut view, 20, 32).line_of("other");
    view.handle(left_click(line, 5000));
    assert!(!screen(&mut view, 20, 32).shows("other"), "a folded exited session is only counted, not listed");

    let effects = view.handle(key(Key::Enter));
    assert!(!effects.contains(&Fx::Run(Cmd::SessionTabs { session: "other".into() })), "{effects:?}");
}

#[test]
fn double_clicking_a_group_switches_to_it_without_leaving_it_expanded() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("▶ other");
    view.handle(left_click(line, 1000));
    assert_eq!(view.handle(left_click(line, 1100)), [Fx::SwitchSession { name: "other".into() }]);
    assert!(screen(&mut view, 20, 32).shows("▶ other"));
}

#[test]
fn a_click_selects_a_tab_and_a_double_click_goes_to_it_and_to_a_tab_of_another_session() {
    let mut view = running(View::default(), 1);
    let line = screen(&mut view, 20, 32).line_of("t2");
    assert!(view.handle(left_click(line, 1000)).is_empty());
    assert!(screen(&mut view, 20, 32).selected_line().is_some_and(|l| l.contains("t2")));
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
    let shown = screen(&mut view, 20, 32);
    view.handle(left_click(shown.line_of("▼ main"), 1000));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), None, "the current group cannot be selected");

    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("GROUPS"));
    view.handle(Event::Mouse(Mouse::ScrollDown));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◆ t1"));
    view.handle(Event::Mouse(Mouse::ScrollUp));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("GROUPS"));
}

#[test]
fn j_and_k_move_through_the_selectable_rows_and_enter_acts_on_the_selected_one() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    assert!(view.handle(key(Key::Enter)).is_empty(), "nothing is selected");
    for _ in 0..3 {
        view.handle(press('j'));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("  ◇ t2"));
    assert_eq!(view.handle(key(Key::Enter)), [Fx::FocusTab { position: 1 }]);
    view.handle(key(Key::Up));
    view.handle(press('k'));
    view.handle(press('k'));
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("GROUPS"), "it stops at the first row");
    for _ in 0..9 {
        view.handle(key(Key::Down));
    }
    assert_eq!(screen(&mut view, 20, 32).selected_line(), Some("▶ other"), "and at the last");
    assert_eq!(view.handle(key(Key::Enter)), [Fx::Run(Cmd::SessionTabs { session: "other".into() })], "Enter expands a group");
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
    assert!(screen(&mut view, 20, 32).selected_line().is_some_and(|l| l.contains("t2")), "the row is selected");

    assert!(view.handle(right_click(40)).is_empty(), "nothing below the last row");
}

#[test]
fn a_menu_near_the_bottom_is_moved_up_to_fit() {
    let mut view = running(View::default(), 1);
    let shown = screen(&mut view, 6, 32);
    let effects = view.handle(right_click(shown.line_of("▶ other")));
    let Some(Fx::OpenPopup { line, height, .. }) = effects.into_iter().next() else { panic!("no popup") };
    assert_eq!(line + height, 1 + 6, "it ends where the sidebar ends");
    for rows in 7..16 {
        let line_of_other = screen(&mut view, rows, 32).line_of("▶ other");
        let Some(Fx::OpenPopup { line, height, .. }) = view.handle(right_click(line_of_other)).into_iter().next() else {
            panic!("no popup")
        };
        assert!(line >= 1 && line + height <= 1 + rows, "{rows} rows: the menu is at {line}, {height} high");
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
    assert_eq!(labels(&repo_menu), ["New tab in this repo"]);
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
    assert_eq!(view.handle(done), [Fx::Run(Cmd::ListSessions)], "the list is read again");
}

#[test]
fn a_session_that_exited_while_expanded_can_be_resurrected_or_deleted_and_its_tabs_are_not_fetched() {
    let mut view = running(View::default(), 1);
    with_other_expanded(&mut view);
    view.handle(sessions("main [Created 1m ago] (current)\nother [Created 2m ago] (EXITED - attach to resurrect)\n"));
    assert!(screen(&mut view, 20, 32).shows("other (exited)"));
    assert_eq!(labels(&menu_at(&mut view, "other")), ["Switch (resurrect)", "Delete session"]);
    assert_eq!(pick(&mut view, "other", "Delete session", None), [Fx::Run(Cmd::DeleteSession { name: "other".into() })]);
    assert_effects(view.handle(Event::Timer), vec![Fx::Run(Cmd::ListSessions), Fx::SetTimeout(REFRESH_SECS)]);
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

#[test]
fn the_collapse_keybind_hides_only_the_active_tabs_view() {
    let mut view = running(View::default(), 1);
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse)), [Fx::SetCollapsed(true)]);
    assert!(screen(&mut view, 20, 32).lines.is_empty());
    assert_eq!(view.handle(Event::Sidebar(SidebarCmd::Collapse)), [Fx::SetCollapsed(false)]);
    assert!(screen(&mut view, 20, 32).shows("GROUPS"));
    assert!(running(View::default(), 2).handle(Event::Sidebar(SidebarCmd::Collapse)).is_empty());
}

#[test]
fn borrowing_the_focus_ends_with_escape_back_to_the_previous_pane_or_with_an_action_that_moves_focus() {
    let mut view = running(View::default(), 1);
    screen(&mut view, 20, 32);
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetSelectable(true), Fx::FocusSelf]);
    assert_effects(view.handle(key(Key::Esc)), vec![Fx::SetSelectable(false), Fx::FocusPane { pane_id: 10 }]);
    assert!(view.handle(key(Key::Esc)).is_empty());

    view.handle(Event::Sidebar(SidebarCmd::Focus));
    view.handle(press('j'));
    view.handle(press('j'));
    assert_effects(view.handle(key(Key::Enter)), vec![Fx::FocusTab { position: 0 }, Fx::SetSelectable(false)]);

    view.handle(Event::Sidebar(SidebarCmd::Collapse));
    assert_effects(view.handle(Event::Sidebar(SidebarCmd::Focus)), vec![Fx::SetCollapsed(false), Fx::SetSelectable(true), Fx::FocusSelf]);
}

#[test]
fn the_worktree_keybind_is_left_to_agents() {
    assert!(running(View::default(), 1).handle(Event::Sidebar(SidebarCmd::NewWorktree)).is_empty());
}
