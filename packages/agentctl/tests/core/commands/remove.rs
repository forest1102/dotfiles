use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;

#[test]
fn it_removes_the_worktree_and_keeps_the_branch_by_default() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");

    let run = world.run(&["remove", "--path", p(&wt)]);

    assert_eq!(run.json(), json!({"removed": wt, "branch_deleted": false, "closed": 0}));
    assert!(!world.exists(&wt));
    assert_eq!(repo.worktrees(), std::slice::from_ref(&repo.path));
    assert!(repo.branches().contains(&"feat".to_string()));
}

#[test]
fn a_path_inside_the_worktree_removes_the_whole_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.mkdir(&wt.join("src"));

    world.run(&["remove", "--path", p(&wt.join("src"))]).json();

    assert!(!world.exists(&wt));
}

#[test]
fn it_refuses_a_worktree_with_uncommitted_changes_and_lists_up_to_ten_files() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.write(&wt.join("README.md"), "changed\n");
    for n in 0..14 {
        world.write(&wt.join(format!("new{n:02}.txt")), "x");
    }

    let run = world.run(&["remove", "--path", p(&wt)]);

    let error = run.error();
    assert_eq!(error.kind, Kind::Dirty);
    assert_eq!(error.files.len(), 10, "{:?}", error.files);
    assert!(error.files.contains(&"README.md".to_string()), "a modified tracked file counts too: {:?}", error.files);
    assert!(error.message.contains("15 files"), "{}", error.message);
    assert!(world.exists(&wt), "nothing was removed");
}

#[test]
fn force_removes_a_worktree_with_uncommitted_changes() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.write(&wt.join("scratch.txt"), "x");

    world.run(&["remove", "--path", p(&wt), "--force"]).json();

    assert!(!world.exists(&wt));
}

#[test]
fn a_merged_branch_is_deleted_when_asked() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");

    let run = world.run(&["remove", "--path", p(&wt), "--delete-branch"]);

    assert_eq!(run.json()["branch_deleted"], true);
    assert!(!repo.branches().contains(&"feat".to_string()));
}

#[test]
fn an_unmerged_branch_stops_the_removal_unless_forced() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    repo.commit_in(&wt);

    let run = world.run(&["remove", "--path", p(&wt), "--delete-branch"]);

    assert_eq!(run.kind(), Kind::Unmerged);
    assert!(world.exists(&wt), "the worktree is still there");

    let forced = world.run(&["remove", "--path", p(&wt), "--delete-branch", "--force"]);
    assert_eq!(forced.json()["branch_deleted"], true);
    assert!(!world.exists(&wt));
    assert!(!repo.branches().contains(&"feat".to_string()));
}

#[test]
fn an_unmerged_branch_does_not_matter_when_the_branch_is_kept() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    repo.commit_in(&wt);

    assert!(world.run(&["remove", "--path", p(&wt)]).is_ok());
    assert!(repo.branches().contains(&"feat".to_string()));
}

#[test]
fn a_worktree_without_a_branch_is_removed_and_nothing_is_deleted_with_delete_branch() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.detached_worktree("detached");

    let run = world.run(&["remove", "--path", p(&wt), "--delete-branch"]);

    assert_eq!(run.json()["branch_deleted"], false);
    assert!(!world.exists(&wt));
    assert_eq!(repo.branches(), ["main"]);
}

#[test]
fn a_worktree_whose_directory_was_deleted_by_hand_can_still_be_removed_and_only_that_one() {
    let world = World::new();
    let repo = world.repo("repo");
    let gone = repo.worktree("a");
    let other = repo.worktree("b");
    world.files.remove_all(&gone);
    world.files.remove_all(&other);

    let run = world.run(&["remove", "--path", p(&gone), "--delete-branch", "--force"]);

    assert_eq!(run.json()["branch_deleted"], true);
    assert_eq!(repo.worktrees().len(), 2, "the main worktree and the other one: {:?}", repo.worktrees());
    assert!(repo.worktrees().contains(&other));
    assert!(!repo.branches().contains(&"a".to_string()));
}

#[test]
fn it_refuses_a_path_that_is_not_a_registered_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    let plain = world.plain_dir("plain");

    for path in [repo.path.join(".claude/worktrees/never"), plain.clone(), world.root.join("nowhere/deeper")] {
        assert_eq!(world.run(&["remove", "--path", p(&path), "--force"]).kind(), Kind::Invalid, "{}", path.display());
    }
    assert!(world.exists(&plain));
}

#[test]
fn it_never_removes_the_main_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    world.mkdir(&repo.path.join("src"));

    assert_eq!(world.run(&["remove", "--path", p(&repo.path), "--force", "--delete-branch"]).kind(), Kind::Invalid);
    assert_eq!(world.run(&["remove", "--path", p(&repo.path.join("src")), "--force"]).kind(), Kind::Invalid);
    assert!(world.exists(&repo.path.join("README.md")));
    assert!(repo.branches().contains(&"main".to_string()));
}

#[test]
fn it_closes_the_panes_inside_the_worktree_in_every_session_and_the_whole_tab_when_all_of_it_goes() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    let near = repo.worktree("feat-other");
    let a = world.zellij.session("a");
    // タブ 1: Claude と Neovim だけ（どちらも worktree の中）は、タブごと閉じる
    a.claude(1, &wt, IDLE_SCREEN);
    a.nvim(1, &wt.join("src"), &world.root.join("s.sock"));
    // タブ 2: 外のシェルが同じタブにいるので、ペインだけ閉じる
    let claude_in_mixed_tab = a.claude(2, &wt, IDLE_SCREEN);
    let shell_outside = a.shell(2, &repo.path);
    // 名前が似ているだけの別の worktree は対象外
    let lookalike = a.claude(3, &near, IDLE_SCREEN);
    // 別のセッションの同じ番号のタブにシェルがいても、こちらのタブは丸ごと閉じる
    world.zellij.session("b").claude(1, &wt, IDLE_SCREEN);
    let b_shell = world.zellij.session("b").shell(2, &repo.path);

    let run = world.run(&["remove", "--path", p(&wt), "--force"]);

    assert_eq!(run.json()["closed"], 3);
    assert_eq!(world.zellij.tab_ids("a"), [2, 3]);
    let remaining = world.zellij.panes("a");
    assert!(
        remaining.contains(&shell_outside) && remaining.contains(&lookalike) && !remaining.contains(&claude_in_mixed_tab),
        "{remaining:?}"
    );
    assert_eq!(world.zellij.panes("b"), [b_shell]);
}

#[test]
fn it_leaves_plugins_and_finished_panes_alone() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    let a = world.zellij.session("a");
    a.plugin(1);
    let finished = a.finished_claude(1, &wt);

    let run = world.run(&["remove", "--path", p(&wt), "--force"]);

    assert_eq!(run.json()["closed"], 0);
    assert_eq!(world.zellij.panes("a"), [finished]);
}

#[test]
fn it_still_removes_the_worktree_when_zellij_cannot_be_asked_about_panes() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.zellij.cannot_run();

    let run = world.run(&["remove", "--path", p(&wt), "--force"]);

    assert_eq!(run.json()["closed"], 0);
    assert!(!world.exists(&wt));
}

#[test]
fn it_skips_a_session_it_cannot_read_and_closes_in_the_others() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    world.zellij.session("broken").listing_fails("zellij list-panes timed out");
    world.zellij.session("ok").claude(1, &wt, IDLE_SCREEN);

    let run = world.run(&["remove", "--path", p(&wt), "--force"]);

    assert_eq!(run.json()["closed"], 1);
    assert!(world.zellij.panes("ok").is_empty());
}

#[test]
fn it_still_removes_the_worktree_when_zellij_refuses_to_close_the_panes() {
    let world = World::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    let a = world.zellij.session("a");
    let pane = a.claude(1, &wt, IDLE_SCREEN);
    world.zellij.closing_fails();

    let run = world.run(&["remove", "--path", p(&wt), "--force"]);

    assert!(run.is_ok());
    assert!(!world.exists(&wt));
    assert_eq!(world.zellij.panes("a"), [pane], "the pane is still there; the worktree is gone");
}
