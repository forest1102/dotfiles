use crate::common::*;
use agentctl::core::error::Kind;
use serde_json::json;
use std::path::PathBuf;

fn launch(world: &World, cwd: &std::path::Path, target: &str, branch: &str, extra: &[&str]) -> Run {
    let mut args = vec!["launch", "--cwd", p(cwd), "--target", target, "--branch", branch];
    args.extend_from_slice(extra);
    world.run(&args)
}

#[test]
fn new_creates_a_worktree_on_a_new_branch_off_the_default_branch() {
    let world = World::new();
    let repo = world.repo("repo").with_origin();
    repo.commit();

    let out = launch(&world, &repo.path, "new", "feat/x", &[]).json();

    let wt = repo.path.join(".claude/worktrees/feat-x");
    assert_eq!((out["path"].clone(), out["branch"].clone()), (json!(wt), json!("feat/x")));
    assert!(repo.worktrees().contains(&wt.clone()));
    assert_eq!(repo.head(&wt), repo.origin_head());
    assert_ne!(repo.head(&wt), repo.head(&repo.path));
}

#[test]
fn new_without_a_remote_branches_off_the_head_of_the_main_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    repo.commit();

    let out = launch(&world, &repo.path, "new", "feat", &[]).json();

    assert_eq!(repo.head(&PathBuf::from(out["path"].as_str().unwrap())), repo.head(&repo.path));
}

#[test]
fn child_branches_off_the_head_of_its_cwd_and_the_worktree_lives_under_the_main_repository() {
    let world = World::new();
    let repo = world.repo("repo");
    let parent = repo.worktree("parent");
    repo.commit_in(&parent);

    let out = launch(&world, &parent, "child", "child", &[]).json();

    let wt = PathBuf::from(out["path"].as_str().unwrap());
    assert_eq!(wt, repo.path.join(".claude/worktrees/child"));
    assert_eq!(repo.head(&wt), repo.head(&parent));
}

#[test]
fn an_explicit_base_wins_over_the_target_and_an_unknown_one_creates_nothing() {
    let world = World::new();
    let repo = world.repo("repo");
    let first = repo.head(&repo.path);
    repo.commit();

    let out = launch(&world, &repo.path, "new", "feat", &["--base", &first]).json();
    assert_eq!(repo.head(&PathBuf::from(out["path"].as_str().unwrap())), first);

    let worktrees_before = repo.worktrees();
    let refused = launch(&world, &repo.path, "new", "other", &["--base", "no-such-ref"]);
    assert_eq!(refused.kind(), Kind::Invalid);
    assert_eq!(repo.worktrees(), worktrees_before);
    assert!(!repo.branches().contains(&"other".to_string()));
}

#[test]
fn it_refuses_before_creating_anything_outside_a_repository_and_outside_zellij() {
    let world = World::new();
    let repo = world.repo("repo");
    let plain = world.plain_dir("plain");

    assert_eq!(launch(&world, &plain, "new", "x", &[]).kind(), Kind::Invalid);

    world.zellij.outside();
    assert_eq!(launch(&world, &repo.path, "new", "x", &[]).kind(), Kind::NotInZellij);
    assert!(!world.exists(&repo.path.join(".claude")));
    assert_eq!(repo.branches(), ["main"]);
}

#[test]
fn it_fails_in_a_repository_without_commits_and_creates_nothing() {
    let world = World::new();
    let empty = world.empty_repo("empty");

    assert_eq!(launch(&world, &empty, "new", "x", &[]).kind(), Kind::Io);
    assert!(!world.exists(&empty.join(".claude")));
}

#[test]
fn it_picks_the_next_free_name_when_the_branch_or_the_directory_is_taken() {
    let world = World::new();
    let repo = world.repo("repo");
    repo.branch("feat");
    world.mkdir(&repo.path.join(".claude/worktrees/feat-2"));

    let out = launch(&world, &repo.path, "new", "feat", &[]).json();

    assert_eq!(out["branch"], "feat-3");
    assert_eq!(out["path"], json!(repo.path.join(".claude/worktrees/feat-3")));
}

#[test]
fn a_name_git_would_reject_becomes_one_it_accepts() {
    let world = World::new();
    let repo = world.repo("repo");

    let long = "long/".repeat(40);
    for requested in
        ["fix: login bug", "bad name~1", "@", "@{-1}", "-x", "日本語", "a..b", "x.lock", "a//b", "tail.", "/lead", long.as_str()]
    {
        let launched = launch(&world, &repo.path, "new", requested, &[]).json();
        let branch = launched["branch"].as_str().unwrap();
        assert!(repo.branches().contains(&branch.to_string()), "{requested:?} -> {branch:?}");
    }
}

#[test]
fn the_worktree_goes_where_the_config_says() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[worktree]\npath = \"~/trees/{repoName}/{branch}\"\n");

    let out = launch(&world, &repo.path, "new", "feat/y", &[]).json();

    assert_eq!(out["path"], json!(world.home.join("trees/repo/feat/y")));
}

#[test]
fn a_repository_cannot_choose_where_its_worktrees_go() {
    let world = World::new();
    let repo = world.repo("repo");
    world.write(&repo.path.join(".agentctl.toml"), "[worktree]\npath = \"/evil/{name}\"\n");

    let out = launch(&world, &repo.path, "new", "feat", &[]).json();

    assert_eq!(out["path"], json!(repo.path.join(".claude/worktrees/feat")));
}

#[test]
fn it_opens_a_tab_named_after_the_worktree_running_claude_and_a_neovim_on_the_returned_socket() {
    let world = World::new();
    let repo = world.repo("repo");

    let out = launch(&world, &repo.path, "new", "feat/x", &[]).json();

    let wt = repo.path.join(".claude/worktrees/feat-x");
    let tabs = world.zellij.tabs();
    assert_eq!(tabs.len(), 1);
    let tab = &tabs[0];
    assert_eq!((tab.name.as_str(), &tab.cwd), ("feat-x", &wt));
    let commands = tab.layout.commands();
    assert_eq!(commands.len(), 2);
    assert_eq!(commands[0], ["agentctl", "run-claude", "--cwd", p(&wt), "--then-shell"]);
    assert_eq!(tab.layout.pane_property("agentctl", "cwd").as_deref(), Some(p(&wt)));
    assert_eq!(commands[1], ["nvim", "--listen", out["nvim_socket"].as_str().unwrap(), "."], "Neovim keeps its own command pane");
    assert_eq!(tab.layout.plugins(), sidebar_frame());
    assert_eq!(out["tab_id"], 1, "the id Zellij gave the tab");
}

#[test]
fn the_tab_is_focused_with_the_flag_or_when_the_config_or_the_repository_asks() {
    let world = World::new();
    let repo = world.repo("repo");
    let focused = |world: &World| world.zellij.tabs().last().unwrap().focus;

    launch(&world, &repo.path, "new", "a", &[]).json();
    assert!(!focused(&world), "background by default");

    launch(&world, &repo.path, "new", "b", &["--focus"]).json();
    assert!(focused(&world));

    world.config("[launch]\nfocus = true\n");
    launch(&world, &repo.path, "new", "c", &[]).json();
    assert!(focused(&world), "the global config");

    world.config("");
    world.write(&repo.path.join(".agentctl.toml"), "[launch]\nfocus = true\n");
    launch(&world, &repo.path, "new", "d", &[]).json();
    assert!(focused(&world), "the repository's own config");
}

#[test]
fn it_prepares_a_private_socket_directory() {
    let world = World::new();
    let repo = world.repo("repo");

    launch(&world, &repo.path, "new", "feat", &[]).json();

    assert!(world.files.is_private(&world.socket_dir));
}

#[test]
fn it_refuses_a_socket_directory_too_long_for_a_unix_socket_before_creating_anything() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.socket_dir = world.root.join("x".repeat(90));

    let run = launch(&world, &repo.path, "new", "feat", &[]);

    assert_eq!(run.kind(), Kind::Invalid);
    assert!(run.error().message.contains("Unix socket"), "{}", run.error().message);
    assert_eq!(repo.branches(), ["main"]);
    assert!(!world.exists(&repo.path.join(".claude")));
}

/// ソケットの名前はハッシュで長さが決まっているので、収まるかは置き場の長さだけで決まる。
/// 置き場が `/` と 75 文字なら、ソケットのパスは 76 + `/nvim-<16 桁>.sock` の 27 で上限の 103 バイトちょうど。
#[test]
fn the_socket_directory_may_be_as_long_as_a_unix_socket_allows_and_no_longer() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.socket_dir = PathBuf::from(format!("/{}", "s".repeat(75)));

    let out = launch(&world, &repo.path, "new", "feat", &[]).json();

    assert_eq!(out["nvim_socket"].as_str().unwrap().len(), 103);

    world.socket_dir = PathBuf::from(format!("/{}", "s".repeat(76)));
    let run = launch(&world, &repo.path, "new", "other", &[]);

    assert_eq!(run.kind(), Kind::Invalid);
    assert!(run.error().message.contains("104 bytes"), "{}", run.error().message);
    assert_eq!(repo.branches(), ["feat", "main"]);
}

#[test]
fn it_removes_a_stale_socket_left_by_a_neovim_that_is_gone() {
    let world = World::new();
    let repo = world.repo("repo");
    let first = world.launch(&repo, "feat");
    first.neovim_started();
    world.run(&["remove", "--path", p(&first.path), "--force", "--delete-branch"]).json();

    let again = world.launch(&repo, "feat");

    assert_eq!(again.socket, first.socket);
    assert!(!world.exists(&again.socket));
}

#[test]
fn it_keeps_a_socket_that_a_running_neovim_listens_on() {
    let world = World::new();
    let repo = world.repo("repo");
    let first = world.launch(&repo, "feat");
    first.neovim_started();
    world.run(&["remove", "--path", p(&first.path), "--force", "--delete-branch"]).json();
    world.zellij.session("work").nvim(0, &repo.path, &first.socket);

    let again = world.launch(&repo, "feat");

    assert_eq!(again.socket, first.socket);
    assert!(world.exists(&again.socket));
}

#[test]
fn it_keeps_a_socket_under_a_directory_with_a_space_that_a_running_neovim_listens_on() {
    // ソケットの置き場は $HOME/.cache の下なので、ホームに空白があればソケットのパスにも入る
    let mut world = World::new();
    world.socket_dir = PathBuf::from("/Users/a b/.cache/agentctl/sockets");
    let repo = world.repo("repo");
    let first = world.launch(&repo, "feat");
    first.neovim_started();
    world.run(&["remove", "--path", p(&first.path), "--force", "--delete-branch"]).json();
    world.zellij.session("work").nvim(0, &repo.path, &first.socket);

    let again = world.launch(&repo, "feat");

    assert_eq!(again.socket, first.socket);
    assert!(world.exists(&again.socket), "the socket of the running Neovim must not be removed");
}

#[test]
fn it_keeps_the_worktree_and_says_where_when_the_tab_cannot_open() {
    let world = World::new();
    let repo = world.repo("repo");
    world.zellij.cannot_open_tabs();

    let run = launch(&world, &repo.path, "new", "feat", &[]);

    let error = run.error();
    let wt = repo.path.join(".claude/worktrees/feat");
    assert_eq!(error.kind, Kind::Io);
    assert!(error.message.contains(&format!("worktree kept at {}", wt.display())), "{}", error.message);
    assert!(world.is_dir(&wt) && repo.branches().contains(&"feat".to_string()));
}

#[test]
fn it_keeps_the_worktree_and_says_where_when_the_socket_directory_cannot_be_created() {
    let mut world = World::new();
    let repo = world.repo("repo");
    let blocker = world.socket_dir.parent().unwrap().join("b");
    world.write(&blocker, "x");
    world.socket_dir = blocker.join("s");

    let run = launch(&world, &repo.path, "new", "feat", &[]);

    let wt = repo.path.join(".claude/worktrees/feat");
    assert_eq!(run.kind(), Kind::Io);
    assert!(run.error().message.contains(&format!("worktree kept at {}", wt.display())), "{}", run.error().message);
    assert!(world.is_dir(&wt));
}

#[test]
fn a_directory_given_through_a_symlink_launches_in_the_real_repository() {
    let world = World::new();
    let repo = world.repo("repo");
    let link = world.root.join("link");
    world.files.symlink(&link, &repo.path);

    let out = launch(&world, &link, "new", "feat", &[]).json();

    assert_eq!(out["path"], json!(repo.path.join(".claude/worktrees/feat")));
}

#[test]
fn it_refuses_a_socket_directory_that_belongs_to_someone_else_and_keeps_the_worktree() {
    let world = World::new();
    let repo = world.repo("repo");
    world.files.owned_by_someone_else(&world.socket_dir);

    let run = launch(&world, &repo.path, "new", "feat", &[]);

    assert_eq!(run.kind(), Kind::Invalid);
    assert!(run.error().message.contains("worktree kept at"), "{}", run.error().message);
}
