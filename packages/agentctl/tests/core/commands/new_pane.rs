use crate::common::*;
use agentctl::core::error::Kind;
use agentctl_types::Split;
use serde_json::json;

/// セッション `session` に、`claude_ids` のペインは Claude、それ以外（0 から最大まで）はシェルで作る。
fn panes(world: &World, session: &str, claude_ids: &[u32]) {
    let builder = world.zellij.session(session);
    for id in 0..=claude_ids.iter().copied().max().unwrap_or(0) {
        let made = if claude_ids.contains(&id) { builder.claude(0, &world.root, IDLE_SCREEN) } else { builder.shell(0, &world.root) };
        assert_eq!(made, id);
    }
}

/// セッション `main` のペイン 3 で Claude が動いている。
fn pane_world() -> World {
    let mut world = World::new();
    world.in_pane("main", "3");
    panes(&world, "main", &[3]);
    world
}

fn opened(world: &World) -> Vec<OpenedPane> {
    world.zellij.new_panes()
}

fn cwds(world: &World) -> Vec<Option<std::path::PathBuf>> {
    opened(world).into_iter().map(|pane| pane.cwd).collect()
}

#[test]
fn it_opens_the_pane_in_the_directory_claude_recorded() {
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", p(&world.root)]);

    assert_eq!(opened(&world), [OpenedPane { session: Some("main".into()), split: Split::Right, cwd: Some(wt.clone()) }]);
    assert_eq!(run.json(), json!({"cwd": wt, "source": "recorded"}));
}

#[test]
fn a_record_in_the_json_form_with_the_session_id_is_read_too() {
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.write(&world.record_file("main", "3"), &json!({"session_id": "abc", "cwd": wt}).to_string());

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3"]);

    assert_eq!(run.json(), json!({"cwd": wt, "source": "recorded"}));
}

#[test]
fn the_direction_decides_the_split() {
    let world = pane_world();

    world.run(&["new-pane", "--direction", "down", "--pane", "3"]).json();
    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();

    assert_eq!(opened(&world).iter().map(|pane| pane.split).collect::<Vec<_>>(), [Split::Down, Split::Right]);
}

#[test]
fn without_a_record_it_uses_the_fallback_and_without_that_the_default_of_zellij() {
    let world = pane_world();

    let with = world.run(&["new-pane", "--direction", "down", "--pane", "3", "--fallback-cwd", p(&world.root)]);
    let without = world.run(&["new-pane", "--direction", "down", "--pane", "3"]);

    assert_eq!(with.json(), json!({"cwd": world.root, "source": "fallback"}));
    assert_eq!(without.json(), json!({"cwd": null, "source": "none"}));
    assert_eq!(cwds(&world), [Some(world.root.clone()), None]);
}

#[test]
fn a_record_of_a_directory_that_is_gone_falls_back() {
    let world = pane_world();
    world.set_record("main", "3", "/gone/wt");

    world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", p(&world.root)]).json();
    world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", "/also/gone"]).json();

    assert_eq!(cwds(&world), [Some(world.root.clone()), None]);
}

#[test]
fn a_record_is_used_only_while_the_pane_runs_claude() {
    let mut world = World::new();
    world.in_pane("main", "3");
    // ペイン 3 はシェル（Claude は終わった。記録だけ残っている）。ペイン 4 は Claude
    panes(&world, "main", &[4]);
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));
    world.set_record("main", "4", p(&wt));

    let stale = world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", p(&world.root)]);
    let live = world.run(&["new-pane", "--direction", "right", "--pane", "4", "--fallback-cwd", p(&world.root)]);
    let missing = world.run(&["new-pane", "--direction", "right", "--pane", "9", "--fallback-cwd", p(&world.root)]);

    assert_eq!(stale.json(), json!({"cwd": world.root, "source": "fallback"}));
    assert_eq!(live.json(), json!({"cwd": wt, "source": "recorded"}));
    assert_eq!(missing.json(), json!({"cwd": world.root, "source": "fallback"}));
}

#[test]
fn a_finished_claude_or_a_plugin_pane_does_not_count_as_running() {
    let world = World::new();
    let wt = world.plain_dir("wt");
    let session = world.zellij.session("main");
    let finished = session.finished_claude(0, &world.root);
    let plugin = session.plugin(0);
    for pane in [finished, plugin] {
        world.set_record("main", &pane.to_string(), p(&wt));
        world.run(&["new-pane", "--direction", "down", "--pane", &pane.to_string(), "--session", "main"]).json();
    }

    assert_eq!(cwds(&world), [None, None]);
}

#[test]
fn when_the_panes_cannot_be_listed_the_record_is_not_trusted() {
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));
    world.zellij.session("main").listing_fails("session is stuck");

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", p(&world.root)]);

    assert_eq!(run.json(), json!({"cwd": world.root, "source": "fallback"}));
}

#[test]
fn the_record_is_the_one_of_that_pane_in_that_session() {
    let world = pane_world();
    panes(&world, "other", &[3]);
    let wt = world.plain_dir("wt");
    world.set_record("main", "4", p(&wt));
    world.set_record("other", "3", p(&wt));

    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();
    world.run(&["new-pane", "--direction", "right", "--pane", "4"]).json();
    world.run(&["new-pane", "--direction", "right", "--pane", "3", "--session", "other"]).json();

    assert_eq!(cwds(&world), [None, None, Some(wt)]);
    assert_eq!(opened(&world)[2].session.as_deref(), Some("other"), "--session wins over the environment");
}

#[test]
fn a_session_name_that_could_leave_the_state_directory_reads_no_record() {
    let mut world = World::new();
    let secret = world.plain_dir("secret");
    // `<state>/panes/../3` は、`..` が許されれば `<state>/3` になる
    world.write(&world.state_dir.join("3"), p(&secret));
    world.in_pane("..", "3");

    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();
    world.run(&["new-pane", "--direction", "right", "--pane", "3", "--session", "../panes/main"]).json();

    assert!(opened(&world).iter().all(|pane| pane.cwd.is_none()));
}

#[test]
fn outside_a_session_it_still_opens_a_pane_in_the_fallback() {
    let world = World::new();

    world.run(&["new-pane", "--direction", "right", "--pane", "3", "--fallback-cwd", p(&world.root)]).json();

    assert_eq!(opened(&world), [OpenedPane { session: None, split: Split::Right, cwd: Some(world.root.clone()) }]);
}

#[test]
fn it_is_an_io_error_when_zellij_cannot_open_the_pane() {
    let world = pane_world();
    world.zellij.new_pane_fails();

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3"]);

    assert_eq!(run.kind(), Kind::Io);
}

#[test]
fn a_direction_other_than_right_or_down_and_a_pane_that_is_not_a_number_are_usage_errors() {
    let world = pane_world();

    assert_eq!(world.run(&["new-pane", "--direction", "left", "--pane", "3"]).kind(), Kind::Invalid);
    assert_eq!(world.run(&["new-pane", "--direction", "right", "--pane", "x"]).kind(), Kind::Invalid);
}

#[test]
fn without_a_pane_no_record_is_read_and_the_fallback_is_used() {
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));

    let run = world.run(&["new-pane", "--direction", "down", "--fallback-cwd", p(&world.root)]);

    assert_eq!(run.json(), json!({"cwd": world.root, "source": "fallback"}));
}

#[test]
fn it_does_not_ask_zellij_about_the_panes_unless_there_is_a_usable_record() {
    let world = pane_world();
    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();
    world.set_record("main", "3", "/gone/wt");
    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();
    world.run(&["new-pane", "--direction", "right"]).json();
    assert_eq!(world.zellij.list_panes_calls(), 0, "no record, no directory, no pane");

    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));
    world.run(&["new-pane", "--direction", "right", "--pane", "3"]).json();

    assert_eq!(world.zellij.list_panes_calls(), 1);
}

#[test]
fn a_broken_config_does_not_make_it_drop_the_record() {
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));
    world.config("[detect]\ncommands = 3\n");

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3"]);

    assert_eq!(run.json(), json!({"cwd": wt, "source": "recorded"}));
}

#[test]
fn only_claude_itself_counts_as_running_claude_whatever_the_detection_config_says() {
    // `run-claude` は `claude` の名前で起動する。記録を書くのはそれだけなので、設定の `detect.commands` には頼らない
    let world = pane_world();
    let wt = world.plain_dir("wt");
    world.set_record("main", "3", p(&wt));
    world.config("[detect]\ncommands = [\"zsh\"]\n");

    let run = world.run(&["new-pane", "--direction", "right", "--pane", "3"]);

    assert_eq!(run.json(), json!({"cwd": wt, "source": "recorded"}));
}
