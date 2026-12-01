use crate::common::*;
use std::ffi::OsString;
use std::path::{Path, PathBuf};

fn started(world: &World, cwd: &Path, args: &[&str]) -> (PathBuf, Option<PathBuf>, Vec<OsString>) {
    let mut argv = vec!["run-claude", "--cwd", p(cwd)];
    if !args.is_empty() {
        argv.push("--");
        argv.extend_from_slice(args);
    }
    let run = world.run(&argv);
    // 本物は戻ってこない。戻るのは起動に失敗したときだけで、偽物はいつもそうなる
    assert_eq!(run.kind(), agentctl::core::error::Kind::Io);
    let invocation = world.claude.started().expect("claude was started");
    (invocation.dir, invocation.config_dir, invocation.args)
}

fn account_of(world: &World, cwd: &Path) -> Option<PathBuf> {
    started(world, cwd, &[]).1
}

#[test]
fn it_starts_claude_in_the_directory_with_the_arguments_untouched_and_the_default_account() {
    let world = World::new();
    let repo = world.repo("repo");

    let (dir, account, args) = started(&world, &repo.path, &["--model", "a b -x", "-p"]);

    assert_eq!((dir, account), (repo.path.clone(), None));
    assert_eq!(args, ["--model", "a b -x", "-p"]);
}

#[test]
fn a_project_gives_its_account_to_its_repository_its_worktrees_and_its_subdirectories_only() {
    let world = World::new();
    let repo = world.repo("repo");
    let other = world.repo("other");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"~/.claude-proj\"\n", repo.path.display()));
    let wt = repo.worktree("feat");
    world.mkdir(&repo.path.join("src"));
    let account = Some(world.home.join(".claude-proj"));

    assert_eq!(account_of(&world, &repo.path), account);
    assert_eq!(account_of(&world, &wt), account, "a worktree belongs to the main repository's project");
    assert_eq!(account_of(&world, &repo.path.join("src")), account);
    assert_eq!(account_of(&world, &other.path), None);
}

#[test]
fn a_directory_registered_inside_a_repository_gives_its_account_only_under_it() {
    let world = World::new();
    let repo = world.repo("repo");
    world.mkdir(&repo.path.join("pkg/src"));
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n", repo.path.join("pkg").display()));

    assert_eq!(account_of(&world, &repo.path.join("pkg/src")), Some(PathBuf::from("/acc")));
    assert_eq!(account_of(&world, &repo.path), None);
}

#[test]
fn a_parent_directory_gives_its_account_to_the_repositories_under_it_but_not_to_a_sibling_sharing_the_prefix() {
    let world = World::new();
    let parent = world.plain_dir("work");
    let under = world.repo("work/app");
    let lookalike = world.repo("workshop/app");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n", parent.display()));

    assert_eq!(account_of(&world, &under.path), Some(PathBuf::from("/acc")));
    assert_eq!(account_of(&world, &lookalike.path), None);
}

#[test]
fn a_worktree_placed_outside_the_repository_gets_the_account_of_the_main_repository() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config(&format!(
        "[worktree]\npath = \"/trees/{{name}}\"\n[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n",
        repo.path.display()
    ));
    let wt = world.launch(&repo, "feat");

    assert_eq!(account_of(&world, &wt.path), Some(PathBuf::from("/acc")));
}

#[test]
fn the_repository_wins_over_an_outer_directory_that_holds_its_worktrees_and_something_inside_the_worktree_wins_over_both() {
    let world = World::new();
    let repo = world.repo("repo");
    let config = |extra: &str| {
        world.config(&format!(
            "[worktree]\npath = \"/trees/{{name}}\"\n[[projects]]\npath = \"/trees\"\nclaude_config_dir = \"/outer\"\n[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/repo\"\n{extra}",
            repo.path.display()
        ))
    };
    config("");
    let wt = world.launch(&repo, "feat");
    world.mkdir(&wt.path.join("pkg"));
    assert_eq!(account_of(&world, &wt.path), Some(PathBuf::from("/repo")));

    config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/pkg\"\n", wt.path.join("pkg").display()));

    assert_eq!(account_of(&world, &wt.path.join("pkg")), Some(PathBuf::from("/pkg")));
    assert_eq!(account_of(&world, &wt.path), Some(PathBuf::from("/repo")));
}

#[test]
fn a_directory_given_through_a_symlink_is_looked_up_by_its_real_path() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config(&format!(
        "[worktree]\npath = \"/trees/{{name}}\"\n[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n",
        repo.path.display()
    ));
    let wt = world.launch(&repo, "feat");
    let link = world.root.join("link");
    world.files.symlink(&link, &wt.path);

    assert_eq!(account_of(&world, &link), Some(PathBuf::from("/acc")));
}

#[test]
fn the_deepest_registration_wins() {
    let world = World::new();
    let outer = world.plain_dir("work");
    let inner = world.plain_dir("work/app");
    world.config(&format!(
        "[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/outer\"\n[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/inner\"\n",
        outer.display(),
        inner.display()
    ));
    world.mkdir(&inner.join("src"));

    assert_eq!(account_of(&world, &inner.join("src")), Some(PathBuf::from("/inner")));
    assert_eq!(account_of(&world, &outer), Some(PathBuf::from("/outer")));
}

#[test]
fn a_project_that_is_not_a_repository_matches_by_its_directory() {
    let world = World::new();
    let plain = world.plain_dir("plain");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n", plain.display()));

    assert_eq!(account_of(&world, &plain), Some(PathBuf::from("/acc")));
}

#[test]
fn a_project_you_added_gives_its_account_too() {
    let world = World::new();
    let mine = world.repo("mine");
    world.run(&["project", "add", p(&mine.path), "--config-dir", "~/.claude-mine"]).json();

    assert_eq!(account_of(&world, &mine.path), Some(world.home.join(".claude-mine")));
}

#[test]
fn a_project_without_an_account_falls_back_to_the_default_account() {
    let world = World::new();
    let repo = world.repo("repo");
    let other = world.repo("other");
    world.config(&format!(
        "[claude]\ndefault_config_dir = \"~/.claude-default\"\n[[projects]]\npath = \"{}\"\n[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n",
        repo.path.display(),
        other.path.display()
    ));

    assert_eq!(account_of(&world, &repo.path), Some(world.home.join(".claude-default")));
    assert_eq!(account_of(&world, &other.path), Some(PathBuf::from("/acc")));
}

#[test]
fn the_standard_account_directory_is_not_set_because_it_would_move_claude_codes_login() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[claude]\ndefault_config_dir = \"~/.claude\"\n");

    assert_eq!(account_of(&world, &repo.path), None);
}

#[test]
fn an_account_set_in_the_shell_wins_over_the_project() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/project\"\n", repo.path.display()));
    world.claude_config_dir = Some(PathBuf::from("/explicit"));

    assert_eq!(account_of(&world, &repo.path), Some(PathBuf::from("/explicit")));
}

#[test]
fn a_broken_config_never_stops_claude_from_starting_with_the_default_account() {
    let world = World::new();
    let repo = world.repo("repo");
    world.config("[detect]\ncommands = 3\n");
    let cwd = repo.path.join(".");

    let (dir, account, args) = started(&world, &cwd, &["--help"]);

    assert_eq!((dir, account), (cwd, None), "the directory is used as given");
    assert_eq!(args, ["--help"]);
}
