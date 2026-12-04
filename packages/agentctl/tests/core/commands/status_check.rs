use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

#[test]
fn a_clean_worktree_with_a_merged_branch_is_not_dirty() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");

    let run = world.run(&["status-check", "--path", p(&wt)]);

    assert_eq!(run.json(), json!({"dirty": false, "files": [], "branch_merged": true}));
}

#[test]
fn it_lists_modified_and_untracked_files_by_name() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.write(&wt.join("README.md"), "changed\n");
    world.write(&wt.join("new file.txt"), "x");

    let run = world.run(&["status-check", "--path", p(&wt)]);

    let mut files: Vec<String> = serde_json::from_value(run.json()["files"].clone()).unwrap();
    files.sort();
    assert_eq!(files, ["README.md", "new file.txt"]);
    assert_eq!(run.json()["dirty"], true);
}

#[test]
fn it_lists_at_most_ten_files_but_still_says_dirty() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    for n in 0..15 {
        world.write(&wt.join(format!("f{n:02}.txt")), "x");
    }

    let out = world.run(&["status-check", "--path", p(&wt)]).json();

    assert_eq!((out["dirty"].clone(), out["files"].as_array().unwrap().len()), (json!(true), 10));
}

#[test]
fn ignored_files_are_counted_not_listed_because_remove_deletes_them_too() {
    let world = World::new();
    let repo = world.repo("repo");
    repo.ignore("target/");
    let wt = repo.worktree("feat");
    world.write(&wt.join("target/a.o"), "x");
    world.write(&wt.join("target/b.o"), "x");

    let out = world.run(&["status-check", "--path", p(&wt)]).json();

    assert_eq!(out, json!({"dirty": false, "files": [], "ignored": 2, "branch_merged": true}));
}

#[test]
fn ignored_files_are_counted_apart_from_the_changed_files() {
    let world = World::new();
    let repo = world.repo("repo");
    repo.ignore("target/");
    let wt = repo.worktree("feat");
    world.write(&wt.join("target/a.o"), "x");
    world.write(&wt.join("new.txt"), "x");

    let out = world.run(&["status-check", "--path", p(&wt)]).json();

    assert_eq!(out, json!({"dirty": true, "files": ["new.txt"], "ignored": 1, "branch_merged": true}));
}

#[test]
fn a_status_check_without_the_ignored_count_is_read_as_none_ignored() {
    let check: agentctl_types::StatusCheck = serde_json::from_str(r#"{"dirty": true, "files": ["a.rs"], "branch_merged": false}"#).unwrap();

    assert_eq!((check.files, check.ignored), (vec!["a.rs".to_string()], 0));
}

#[test]
fn a_branch_with_commits_the_main_branch_lacks_is_not_merged() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    repo.commit_in(&wt);

    assert_eq!(world.run(&["status-check", "--path", p(&wt)]).json()["branch_merged"], false);
}

#[test]
fn a_worktree_without_a_branch_has_no_merge_state() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.detached_worktree("detached");

    assert_eq!(world.run(&["status-check", "--path", p(&wt)]).json()["branch_merged"], json!(null));
}

#[test]
fn a_path_inside_the_worktree_reports_for_the_whole_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.write(&wt.join("src/lib.rs"), "x");

    let out = world.run(&["status-check", "--path", p(&wt.join("src"))]).json();

    assert_eq!(out["files"], json!(["src/"]));
}

#[test]
fn it_refuses_the_main_worktree_and_paths_outside_a_repository() {
    let world = World::new();
    let repo = world.repo("repo");
    let plain = world.plain_dir("plain");

    assert_eq!(world.run(&["status-check", "--path", p(&repo.path)]).kind(), Kind::Invalid);
    assert_eq!(world.run(&["status-check", "--path", p(&plain)]).kind(), Kind::Invalid);
}
