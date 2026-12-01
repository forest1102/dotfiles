use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

#[test]
fn it_lists_each_running_claude_pane_with_its_state_branch_and_place() {
    let world = World::new();
    let repo = world.repo("repo");
    let work = world.zellij.session("work");
    work.shell(0, &repo.path);
    work.plugin(0);
    let claude = work.claude(1, &repo.path, IDLE_SCREEN);
    work.finished_claude(2, &repo.path);
    world.zellij.session("old").exited();

    let run = world.run(&["list", "--json"]);

    assert_eq!(
        run.json(),
        json!([{
            "zellij_session": "work", "tab_id": 1, "tab_name": "tab1", "pane_id": claude,
            "cwd": repo.path, "branch": "main", "state": "idle", "title": "agentctl run-claude",
        }])
    );
}

#[test]
fn it_prints_a_table_in_text_mode_and_the_same_panes_as_json_under_the_json_flag() {
    let world = World::new();
    let repo = world.repo("repo");
    let pane = world.zellij.session("work").claude(1, &repo.path, IDLE_SCREEN);

    let table = world.run(&["list"]).text();

    let rows: Vec<Vec<&str>> = table.lines().map(|line| line.split_whitespace().collect()).collect();
    assert_eq!(rows[0], ["SESSION", "TAB", "PANE", "STATE", "BRANCH", "CWD"]);
    assert_eq!(rows[1], ["work", "tab1", &pane.to_string(), "○", "idle", "main", p(&repo.path)]);
    assert_eq!(rows.len(), 2);

    let json = world.run(&["list", "--json"]).json();
    assert_eq!((json.as_array().unwrap().len(), json[0]["pane_id"].clone()), (1, serde_json::json!(pane)));
}

#[test]
fn it_reads_the_state_from_the_screen_of_each_pane() {
    let world = World::new();
    let repo = world.repo("repo");
    let work = world.zellij.session("work");
    let idle = work.claude(0, &repo.path, IDLE_SCREEN);
    let working = work.claude(1, &repo.path, WORKING_SCREEN);
    let blocked = work.claude(2, &repo.path, BLOCKED_SCREEN);

    let states: Vec<(u64, String)> = world
        .run(&["list"])
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["pane_id"].as_u64().unwrap(), o["state"].as_str().unwrap().to_string()))
        .collect();

    assert_eq!(states, [(idle.into(), "idle".into()), (working.into(), "working".into()), (blocked.into(), "blocked".into())]);
}

#[test]
fn it_orders_by_session_then_tab_then_pane_and_skips_only_what_cannot_be_read() {
    let world = World::new();
    let repo = world.repo("repo");
    let work = world.zellij.session("work");
    let late = work.claude(5, &repo.path, IDLE_SCREEN);
    let unreadable = work.claude_with_unreadable_screen(1, &repo.path);
    let early = work.claude(1, &repo.path, IDLE_SCREEN);
    world.zellij.session("broken").listing_fails("zellij list-panes timed out");
    let other = world.zellij.session("alpha").claude(9, &repo.path, IDLE_SCREEN);

    let found: Vec<(String, u32)> = world
        .run(&["list"])
        .json()
        .as_array()
        .unwrap()
        .iter()
        .map(|o| (o["zellij_session"].as_str().unwrap().to_string(), o["pane_id"].as_u64().unwrap() as u32))
        .collect();

    assert!(!found.iter().any(|(_, id)| *id == unreadable));
    assert_eq!(found, [("alpha".to_string(), other), ("work".to_string(), early), ("work".to_string(), late)]);
}

#[test]
fn it_has_no_branch_for_a_pane_outside_a_repository() {
    let world = World::new();
    let plain = world.plain_dir("plain");
    world.zellij.session("work").claude(0, &plain, IDLE_SCREEN);

    assert_eq!(world.run(&["list"]).json()[0]["branch"], json!(null));
}

#[test]
fn it_is_empty_without_sessions_and_an_io_error_when_zellij_cannot_run() {
    let world = World::new();
    assert_eq!(world.run(&["list"]).json(), json!([]));

    world.zellij.cannot_run();
    assert_eq!(world.run(&["list"]).kind(), Kind::Io);
}

#[test]
fn it_recognises_the_programs_named_in_the_config_as_claude() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[detect]\ncommands = [\"zsh\"]\n");
    let work = world.zellij.session("work");
    let shell = work.shell(0, &repo.path);
    work.claude(1, &repo.path, IDLE_SCREEN);

    let found = world.run(&["list"]).json();

    assert_eq!(found.as_array().unwrap().len(), 1, "only the program named in the config counts: {found}");
    assert_eq!((found[0]["pane_id"].as_u64(), found[0]["state"].as_str()), (Some(shell.into()), Some("unknown")));
}

#[test]
fn a_detect_toml_next_to_the_config_replaces_the_built_in_rules_and_a_broken_one_is_invalid() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.session("work").claude(0, &repo.path, IDLE_SCREEN);
    world.write(
        &world.config_dir_file("detect.toml"),
        "[[rules]]\nid = \"all\"\nstate = \"blocked\"\npriority = 1\nregion = \"whole_recent\"\n",
    );

    assert_eq!(world.run(&["list"]).json()[0]["state"], "blocked", "the idle screen is read with the replaced rules");

    world.write(&world.config_dir_file("detect.toml"), "[[rules]]\nid = \"bad\"\nstate = \"nope\"\n");
    assert_eq!(world.run(&["list"]).kind(), Kind::Invalid);
}

#[test]
fn a_detect_toml_that_cannot_be_read_is_an_io_error() {
    let world = World::new();
    // 読めないファイルの代わりに、同じ名前のディレクトリを置く
    world.mkdir(&world.config_dir_file("detect.toml"));

    assert_eq!(world.run(&["list"]).kind(), Kind::Io);
}

#[test]
fn it_never_asks_an_exited_session_for_its_panes() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.session("work").claude(0, &repo.path, IDLE_SCREEN);
    world.zellij.session("old").exited();

    world.run(&["list"]).json();

    assert!(world.zellij.exited_sessions_asked_about().is_empty());
}
