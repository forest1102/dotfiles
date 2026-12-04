use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;
use std::time::Duration;

fn new_group(world: &World, name: &str, extra: &[&str]) -> Run {
    let cwd = world.root.to_str().unwrap().to_string();
    let mut args = vec!["group", "new", name, "--cwd", &cwd];
    args.extend_from_slice(extra);
    world.run(&args)
}

#[test]
fn new_creates_a_group_in_the_given_directory_without_moving_to_it() {
    let world = World::new();
    world.zellij.session("main").current();

    let run = new_group(&world, "payments", &["--json"]);

    assert_eq!(run.json(), json!({"name": "payments", "switched": false}));
    assert_eq!(world.zellij.group_names(), ["main", "payments"]);
    assert_eq!(world.zellij.group_cwd("payments"), Some(world.root.clone()));
    assert_eq!(world.zellij.current_group().as_deref(), Some("main"));
}

#[test]
fn new_with_switch_moves_the_client_once_the_group_responds() {
    let world = World::new();
    world.zellij.session("main").current();
    world.zellij.new_groups_respond_after(7);

    let run = new_group(&world, "slow", &["--switch"]);

    assert_eq!(run.json(), json!({"name": "slow", "switched": true}));
    assert_eq!(world.zellij.current_group().as_deref(), Some("slow"));
    assert!(world.clock.waited() > Duration::ZERO, "it waited between the checks instead of spinning");
}

#[test]
fn new_gives_up_after_ten_seconds_when_the_group_never_responds() {
    let world = World::new();
    world.zellij.session("main").current();
    world.zellij.new_groups_never_respond();

    let run = new_group(&world, "stuck", &["--switch"]);

    let error = run.error();
    assert_eq!(error.kind, Kind::Io);
    assert!(error.message.contains("stuck") && error.message.contains("10 seconds"), "{}", error.message);
    assert_eq!(world.clock.waited(), Duration::from_secs(10));
    assert_eq!(world.zellij.current_group().as_deref(), Some("main"), "it did not move to a group that does not answer");
}

#[test]
fn new_with_switch_outside_zellij_creates_nothing_but_without_switch_it_works() {
    let world = World::new();
    world.zellij.outside();

    assert_eq!(new_group(&world, "x", &["--switch"]).kind(), Kind::NotInZellij);
    assert!(world.zellij.group_names().is_empty(), "nothing was created for a move that cannot happen");

    assert!(new_group(&world, "x", &[]).is_ok());
    assert_eq!(world.zellij.group_names(), ["x"]);
}

#[test]
fn new_refuses_names_that_are_unsafe_or_taken_and_creates_nothing() {
    let world = World::new();
    world.zellij.session("taken");
    let too_long = "a".repeat(49);
    let bad = ["", " x", "x ", "-x", "a/b", "a\\b", "a\nb", too_long.as_str(), "taken"];

    for name in bad {
        assert_eq!(new_group(&world, name, &[]).kind(), Kind::Invalid, "{name:?}");
    }
    assert_eq!(world.zellij.group_names(), ["taken"]);
}

#[test]
fn new_accepts_ordinary_names_including_spaces_unicode_and_the_longest_length() {
    let world = World::new();
    let longest = "a".repeat(48);

    for name in ["payments", "my group", "日本語のグループ", "v1.2_x-y", longest.as_str()] {
        assert!(new_group(&world, name, &[]).is_ok(), "{name:?}");
    }
}

#[test]
fn list_counts_the_working_blocked_and_all_agents_of_each_group() {
    let world = World::new();
    let repo = world.repo("repo");
    let busy = world.zellij.session("busy").current();
    busy.claude(0, &repo.path, WORKING_SCREEN);
    busy.claude(1, &repo.path, BLOCKED_SCREEN);
    busy.claude(2, &repo.path, IDLE_SCREEN);
    busy.shell(3, &repo.path);
    world.zellij.session("quiet").claude(0, &repo.path, IDLE_SCREEN);
    world.zellij.session("empty");
    world.zellij.session("old").exited();

    let list = world.run(&["group", "list"]).json();

    assert_eq!(
        list,
        json!([
            {"name": "busy", "current": true, "exited": false, "agents": {"working": 1, "blocked": 1, "total": 3}},
            {"name": "quiet", "current": false, "exited": false, "agents": {"working": 0, "blocked": 0, "total": 1}},
            {"name": "empty", "current": false, "exited": false, "agents": {"working": 0, "blocked": 0, "total": 0}},
            {"name": "old", "current": false, "exited": true, "agents": {"working": 0, "blocked": 0, "total": 0}},
        ])
    );
}

#[test]
fn list_is_an_io_error_when_zellij_cannot_run() {
    let world = World::new();
    world.zellij.cannot_run();

    assert_eq!(world.run(&["group", "list"]).kind(), Kind::Io);
}

#[test]
fn remove_deletes_a_group_with_no_agents() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.session("here").current();
    let work = world.zellij.session("work");
    work.shell(0, &repo.path);
    work.plugin(0);
    work.finished_claude(1, &repo.path);

    let run = world.run(&["group", "remove", "work"]);

    assert_eq!(run.json(), json!({"removed": "work", "agents": 0}));
    assert_eq!(world.zellij.group_names(), ["here"]);
}

#[test]
fn remove_refuses_a_group_with_running_agents_and_names_them() {
    let world = World::new();
    let repo = world.repo("repo");
    let work = world.zellij.session("work");
    let pane = work.claude(3, &repo.path, IDLE_SCREEN);

    let run = world.run(&["group", "remove", "work"]);

    let error = run.error();
    assert_eq!(error.kind, Kind::Refused);
    assert_eq!(error.files, [format!("tab3 (pane {pane})")]);
    assert_eq!(world.zellij.group_names(), ["work"]);
}

#[test]
fn remove_counts_a_pane_that_looks_like_claude_even_when_its_screen_cannot_be_read() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.session("work").claude_with_unreadable_screen(0, &repo.path);

    assert_eq!(world.run(&["group", "remove", "work"]).kind(), Kind::Refused);
}

#[test]
fn remove_with_force_deletes_a_group_with_agents_and_reports_how_many() {
    let world = World::new();
    let repo = world.repo("repo");
    let work = world.zellij.session("work");
    work.claude(0, &repo.path, IDLE_SCREEN);
    work.claude(1, &repo.path, WORKING_SCREEN);

    let run = world.run(&["group", "remove", "work", "--force"]);

    assert_eq!(run.json(), json!({"removed": "work", "agents": 2}));
    assert!(world.zellij.group_names().is_empty());
}

#[test]
fn remove_refuses_the_current_group_unless_forced() {
    let world = World::new();
    world.zellij.session("here").current();

    assert_eq!(world.run(&["group", "remove", "here"]).kind(), Kind::Refused);
    assert_eq!(world.zellij.group_names(), ["here"]);

    assert!(world.run(&["group", "remove", "here", "--force"]).is_ok());
    assert!(world.zellij.group_names().is_empty());
}

#[test]
fn remove_refuses_an_unknown_group() {
    let world = World::new();
    world.zellij.session("work");

    assert_eq!(world.run(&["group", "remove", "nope"]).kind(), Kind::NotFound);
    assert_eq!(world.zellij.group_names(), ["work"]);
}

#[test]
fn remove_refuses_when_it_cannot_tell_what_runs_in_the_group_unless_forced() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.session("failing").listing_fails("zellij list-panes timed out");
    world.zellij.session("unknown").unknown_command(0, &repo.path);

    for name in ["failing", "unknown"] {
        assert_eq!(world.run(&["group", "remove", name]).kind(), Kind::Refused, "{name}");
    }
    assert_eq!(world.zellij.group_names(), ["failing", "unknown"]);

    for name in ["failing", "unknown"] {
        assert!(world.run(&["group", "remove", name, "--force"]).is_ok(), "{name}");
    }
    assert!(world.zellij.group_names().is_empty());
}

#[test]
fn remove_deletes_an_exited_group_without_force() {
    let world = World::new();
    world.zellij.session("here").current();
    world.zellij.session("old").exited();

    let run = world.run(&["group", "remove", "old"]);

    assert_eq!(run.json(), json!({"removed": "old", "agents": 0}));
    assert_eq!(world.zellij.group_names(), ["here"]);
}

#[test]
fn remove_uses_the_programs_named_in_the_config_to_find_agents() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[detect]\ncommands = [\"zsh\"]\n");
    let work = world.zellij.session("work");
    work.claude(0, &repo.path, IDLE_SCREEN);

    assert!(world.run(&["group", "remove", "work"]).is_ok(), "claude is not an agent when the config names only zsh");

    world.zellij.session("shells").shell(0, &repo.path);
    assert_eq!(world.run(&["group", "remove", "shells"]).kind(), Kind::Refused);
}

#[test]
fn new_reports_an_io_error_when_zellij_cannot_create_the_group() {
    let world = World::new();
    world.zellij.creating_groups_fails();

    assert_eq!(new_group(&world, "x", &[]).kind(), Kind::Io);
    assert!(world.zellij.group_names().is_empty());
}

#[test]
fn remove_reports_an_io_error_when_zellij_cannot_delete_the_group() {
    let world = World::new();
    world.zellij.session("work");
    world.zellij.deleting_groups_fails();

    assert_eq!(world.run(&["group", "remove", "work"]).kind(), Kind::Io);
    assert_eq!(world.zellij.group_names(), ["work"]);
}

#[test]
fn remove_with_force_deletes_the_group_even_when_the_config_cannot_be_read() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[detect\ncommands = ");
    world.zellij.session("work").claude(0, &repo.path, IDLE_SCREEN);

    let run = world.run(&["group", "remove", "work", "--force"]);

    // 読めない設定の代わりに既定の名前（claude）で数える
    assert_eq!(run.json(), json!({"removed": "work", "agents": 1}));
    assert!(world.zellij.group_names().is_empty());
}

#[test]
fn remove_without_force_stops_at_a_config_that_cannot_be_read() {
    let world = World::new();
    world.config("[detect\ncommands = ");
    world.zellij.session("work");

    assert_eq!(world.run(&["group", "remove", "work"]).kind(), Kind::Invalid);
    assert_eq!(world.zellij.group_names(), ["work"]);
}
