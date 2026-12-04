use crate::common::*;
use serde_json::{json, Value};
use std::path::PathBuf;

fn input_of(session_id: &str, cwd: &str) -> String {
    json!({"session_id": session_id, "hook_event_name": "SessionStart", "cwd": cwd}).to_string()
}

fn input(cwd: &str) -> String {
    input_of("s1", cwd)
}

fn record(world: &World, text: &str) {
    world.hook_input(text);
    // 失敗しても hook は成功で終わる（Claude を止めない）
    assert_eq!(world.run(&["pane-cwd", "record"]).text(), "");
}

fn forget_with(world: &World, text: &str) {
    world.hook_input(text);
    assert_eq!(world.run(&["pane-cwd", "forget"]).text(), "");
}

fn forget(world: &World) {
    forget_with(world, &input("/w/any"));
}

/// 記録の `cwd` と `session_id`。
fn recorded(world: &World, session: &str, pane: &str) -> Option<(String, Option<String>)> {
    let text = world.files.text(&world.record_file(session, pane))?;
    let value: Value = serde_json::from_str(&text).unwrap_or_else(|error| panic!("the record is JSON ({error}): {text}"));
    Some((value["cwd"].as_str()?.to_string(), value["session_id"].as_str().map(str::to_string)))
}

fn pane_world() -> World {
    let mut world = World::new();
    world.in_pane("main", "3");
    world
}

#[test]
fn a_hook_writes_the_cwd_and_the_session_id_of_its_input_for_the_pane_it_runs_in() {
    let world = pane_world();

    record(&world, &input_of("abc", "/w/feat"));

    assert_eq!(recorded(&world, "main", "3"), Some(("/w/feat".into(), Some("abc".into()))));
}

#[test]
fn a_hook_input_without_a_session_id_still_records_the_cwd() {
    let world = pane_world();

    record(&world, r#"{"cwd":"/w/feat"}"#);

    assert_eq!(recorded(&world, "main", "3"), Some(("/w/feat".into(), None)));
}

#[test]
fn a_later_hook_replaces_the_cwd_even_from_another_session_and_the_end_of_that_session_removes_it() {
    let world = pane_world();
    record(&world, &input_of("old", "/w/a"));
    record(&world, &input_of("new", "/w/b"));
    assert_eq!(recorded(&world, "main", "3"), Some(("/w/b".into(), Some("new".into()))));

    forget_with(&world, &input_of("new", "/w/b"));

    assert!(!world.exists(&world.record_file("main", "3")));
    forget(&world);
}

#[test]
fn the_end_of_another_session_does_not_remove_the_record() {
    let world = pane_world();
    record(&world, &input_of("outer", "/w/a"));

    forget_with(&world, &input_of("inner", "/w/x"));
    forget_with(&world, r#"{"cwd":"/w/x"}"#);
    forget_with(&world, "nonsense");

    assert_eq!(recorded(&world, "main", "3"), Some(("/w/a".into(), Some("outer".into()))));
}

/// 空の `session_id` は、hook の入力と同じく「無い」とみなす。持ち主の無い記録なので、どのセッションの終わりでも消える。
#[test]
fn a_record_with_an_empty_session_id_has_no_owner_and_is_removed_at_the_end_of_any_session() {
    let world = pane_world();
    record(&world, r#"{"session_id":"","cwd":"/w/a"}"#);
    assert_eq!(recorded(&world, "main", "3"), Some(("/w/a".into(), None)));

    world.write(&world.record_file("main", "3"), r#"{"cwd":"/w/a","session_id":""}"#);
    forget_with(&world, &input_of("s", "/w/a"));

    assert!(!world.exists(&world.record_file("main", "3")));
}

#[test]
fn a_record_that_cannot_be_read_is_replaced_by_a_hook_and_removed_at_the_end_of_any_session() {
    let world = pane_world();
    world.write(&world.record_file("main", "3"), "garbage");
    record(&world, &input_of("s", "/w/a"));
    assert_eq!(recorded(&world, "main", "3"), Some(("/w/a".into(), Some("s".into()))));

    world.write(&world.record_file("main", "3"), "garbage");
    forget_with(&world, &input_of("s", "/w/a"));

    assert!(!world.exists(&world.record_file("main", "3")));
}

#[test]
fn a_directory_change_records_the_new_directory() {
    let world = pane_world();
    let change = |old: &str, new: &str| {
        json!({"session_id": "s1", "hook_event_name": "CwdChanged", "cwd": new, "old_cwd": old, "new_cwd": new}).to_string()
    };

    record(&world, &change("/w/a", "/w/a/src"));
    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/a/src".into()));

    // `new_cwd` があれば、そちらが移った先
    record(&world, r#"{"session_id":"s1","cwd":"/w/stale","new_cwd":"/w/b"}"#);
    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/b".into()));
}

#[test]
fn panes_and_sessions_keep_their_own_records() {
    let mut world = pane_world();
    record(&world, &input("/w/a"));
    world.in_pane("main", "4");
    record(&world, &input("/w/b"));
    world.in_pane("other", "3");
    record(&world, &input("/w/c"));
    forget(&world);

    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/a".into()));
    assert_eq!(recorded(&world, "main", "4").map(|record| record.0), Some("/w/b".into()));
    assert!(!world.exists(&world.record_file("other", "3")));
}

#[test]
fn a_hook_with_broken_input_succeeds_and_leaves_the_record_as_it_was() {
    let world = pane_world();
    record(&world, &input("/w/a"));

    for bad in ["", "nonsense", "{}", r#"{"cwd": 3}"#, r#"{"cwd": "relative"}"#] {
        record(&world, bad);
    }

    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/a".into()));
}

#[test]
fn outside_zellij_or_without_a_pane_id_a_hook_writes_nothing_and_succeeds() {
    let mut world = World::new();
    record(&world, &input("/w/a"));
    forget(&world);

    world.in_pane("main", "");
    record(&world, &input("/w/a"));

    assert!(world.files.files_under(&world.state_dir).is_empty());
}

#[test]
fn a_session_name_cannot_make_the_record_leave_the_state_directory() {
    let mut world = World::new();
    for session in ["..", "../../escape", "a/b", "/abs", "."] {
        world.in_pane(session, "1");
        record(&world, &input("/w/a"));
    }
    world.in_pane("main", "../1");
    record(&world, &input("/w/a"));

    assert!(world.files.files_under(&PathBuf::from("/")).iter().all(|(path, _)| !path.starts_with("/state") && !path.ends_with("escape")));
}

#[test]
fn a_recorded_directory_is_also_where_the_pane_comes_back_as_a_shell() {
    let world = pane_world();

    record(&world, &input("/w/feat"));
    record(&world, &input("/w/feat/src"));
    record(&world, "nonsense");

    let resurrect = |cwd: &str| Resurrect { session: Some("main".into()), pane_id: 3, cwd: cwd.into(), command: "zsh".into() };
    assert_eq!(world.zellij.resurrect_commands(), [resurrect("/w/feat"), resurrect("/w/feat/src")]);
}

#[test]
fn a_failure_to_set_the_resurrect_command_does_not_fail_the_hook_or_lose_the_record() {
    let world = pane_world();
    world.zellij.resurrecting_fails();

    record(&world, &input("/w/feat"));

    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/feat".into()));
}

#[test]
fn ending_a_session_and_outside_zellij_set_nothing() {
    let mut world = pane_world();
    forget(&world);
    world.pane = None;
    record(&world, &input("/w/feat"));

    assert_eq!(world.zellij.resurrect_commands(), []);
}

fn told(cwd: Option<&str>) -> Pipe {
    let payload = json!({"pane": 3, "cwd": cwd}).to_string();
    Pipe { session: Some("main".into()), name: "workspaces-cwd".into(), payload, delivered: true }
}

/// 本文を JSON として読む（キーの順はドメインのテストで固定している）。
fn value_of(pipe: &Pipe) -> (Option<String>, String, Value, bool) {
    (pipe.session.clone(), pipe.name.clone(), serde_json::from_str(&pipe.payload).unwrap(), pipe.delivered)
}

fn told_values(world: &World) -> Vec<(Option<String>, String, Value, bool)> {
    world.zellij.pipes().iter().map(value_of).collect()
}

#[test]
fn a_recorded_cwd_is_also_told_to_the_sidebar() {
    let world = pane_world();

    record(&world, &input("/w/feat"));

    assert_eq!(told_values(&world), [value_of(&told(Some("/w/feat")))]);
}

#[test]
fn forgetting_tells_the_sidebar_only_when_the_record_is_removed() {
    let world = pane_world();
    record(&world, &input_of("outer", "/w/a"));

    forget_with(&world, &input_of("inner", "/w/x"));
    assert_eq!(told_values(&world), [value_of(&told(Some("/w/a")))], "another session's record stays, so nothing is told");

    forget_with(&world, &input_of("outer", "/w/a"));
    assert_eq!(told_values(&world), [value_of(&told(Some("/w/a"))), value_of(&told(None))]);
}

#[test]
fn a_failing_pipe_does_not_fail_the_hook() {
    let world = pane_world();
    world.zellij.piping_fails();

    record(&world, &input_of("s", "/w/feat"));
    assert_eq!(recorded(&world, "main", "3").map(|record| record.0), Some("/w/feat".into()), "the record is written");
    forget_with(&world, &input_of("s", "/w/feat"));

    let failed = |cwd| Pipe { delivered: false, ..told(cwd) };
    assert_eq!(told_values(&world), [value_of(&failed(Some("/w/feat"))), value_of(&failed(None))], "both were tried");
    assert!(!world.exists(&world.record_file("main", "3")));
}

#[test]
fn outside_zellij_or_with_broken_input_nothing_is_told() {
    let mut world = pane_world();
    record(&world, "nonsense");
    world.pane = None;
    record(&world, &input("/w/feat"));
    forget(&world);

    assert_eq!(world.zellij.pipes(), []);
}
