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

fn passed_args(world: &World, cwd: &Path, args: &[&str]) -> Vec<String> {
    started(world, cwd, args).2.iter().map(|arg| arg.to_string_lossy().into_owned()).collect()
}

#[test]
fn inside_zellij_claude_gets_hooks_that_record_its_directory_and_the_arguments_follow_untouched() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    let args = passed_args(&world, &repo.path, &["--model", "a b -x", "-p"]);

    assert_eq!(args[0], "--settings");
    let settings: serde_json::Value = serde_json::from_str(&args[1]).unwrap();
    assert_eq!(settings["hooks"]["SessionStart"][0]["hooks"][0]["command"], "agentctl pane-cwd record");
    assert_eq!(settings["hooks"]["SessionEnd"][0]["hooks"][0]["command"], "agentctl pane-cwd forget");
    assert_eq!(&args[2..], ["--model", "a b -x", "-p"]);
}

#[test]
fn outside_zellij_or_in_a_pane_that_cannot_be_recorded_the_arguments_are_untouched() {
    let mut world = World::new();
    let repo = world.repo("repo");
    assert_eq!(passed_args(&world, &repo.path, &["-p"]), ["-p"]);

    world.in_pane("a/b", "3");
    assert_eq!(passed_args(&world, &repo.path, &["-p"]), ["-p"]);
    world.in_pane("main", "x");
    assert_eq!(passed_args(&world, &repo.path, &["-p"]), ["-p"]);
}

#[test]
fn settings_the_user_passed_are_never_overridden() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    assert_eq!(passed_args(&world, &repo.path, &["--settings", "x.json", "-p"]), ["--settings", "x.json", "-p"]);
    assert_eq!(passed_args(&world, &repo.path, &["--settings={}"]), ["--settings={}"]);
}

#[test]
fn the_arguments_after_the_hooks_are_kept_whatever_they_look_like() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    let args = passed_args(&world, &repo.path, &["-x", "--", "a b", "--settings-like"]);

    assert_eq!(args[0], "--settings");
    assert_eq!(&args[2..], ["-x", "--", "a b", "--settings-like"]);
}

#[test]
fn a_claude_that_gets_the_hooks_marks_its_environment_with_its_own_session_and_pane() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    started(&world, &repo.path, &["-p"]);

    assert_eq!(world.claude.started().unwrap().hooked.as_deref(), Some("main/3"));
}

#[test]
fn a_claude_started_inside_the_marked_pane_gets_no_hooks_and_leaves_the_record_alone() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.set_record("main", "3", "/w/outer");
    // 外側の Claude の Bash ツールで `claude` を動かすと、同じペインの環境変数（と目印）を引き継ぐ
    world.hooked_pane = Some("main/3".into());

    assert_eq!(passed_args(&world, &repo.path, &["-p"]), ["-p"]);

    assert_eq!(world.claude.started().unwrap().hooked, None, "the mark is inherited, not added");
    assert!(world.exists(&world.record_file("main", "3")), "the outer record is kept");
}

#[test]
fn a_mark_from_another_session_or_pane_is_not_ours_so_the_hooks_are_added() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    // 目印の付いた Claude から作ったセッションのサーバー（とその中のペイン）は、目印を引き継ぐ
    for stale in ["main/4", "other/3", "main/", "x", "1"] {
        world.hooked_pane = Some(stale.into());
        let args = passed_args(&world, &repo.path, &["-p"]);
        assert_eq!(args[0], "--settings", "{stale}");
        assert_eq!(world.claude.started().unwrap().hooked.as_deref(), Some("main/3"), "{stale}: it is marked for its own pane");
    }
}

#[test]
fn a_claude_without_hooks_is_not_marked() {
    let world = World::new();
    let repo = world.repo("repo");

    started(&world, &repo.path, &["-p"]);

    assert_eq!(world.claude.started().unwrap().hooked, None);
}

#[test]
fn a_claude_that_gets_no_hooks_because_of_the_users_settings_starts_without_the_old_record_of_its_pane() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.set_record("main", "3", "/w/old");
    world.set_record("main", "4", "/w/other pane");

    assert_eq!(passed_args(&world, &repo.path, &["--settings", "x.json"]), ["--settings", "x.json"]);

    assert!(!world.exists(&world.record_file("main", "3")), "nothing would keep it up to date");
    assert!(world.exists(&world.record_file("main", "4")), "only its own pane");
}

#[test]
fn outside_zellij_no_record_is_touched() {
    let world = World::new();
    let repo = world.repo("repo");
    world.set_record("main", "3", "/w/old");

    started(&world, &repo.path, &["--settings", "x.json"]);

    assert!(world.exists(&world.record_file("main", "3")));
}

#[test]
fn a_claude_inside_the_marked_pane_keeps_the_outer_record_even_with_settings_of_its_own() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.set_record("main", "3", "/w/outer");
    world.hooked_pane = Some("main/3".into());

    assert_eq!(passed_args(&world, &repo.path, &["--settings", "x.json"]), ["--settings", "x.json"]);

    assert!(world.exists(&world.record_file("main", "3")), "the outer claude still owns the record");
}

fn resurrect(world: &World, session: &str, pane: u32, cwd: &Path) -> Resurrect {
    Resurrect { session: Some(session.into()), pane_id: pane, cwd: cwd.to_path_buf(), command: world.shell.clone() }
}

#[test]
fn inside_zellij_it_makes_the_pane_come_back_as_a_plain_shell_in_the_directory() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    started(&world, &repo.path, &["-p"]);

    assert_eq!(world.zellij.resurrect_commands(), [resurrect(&world, "main", 3, &repo.path)]);
}

/// アカウントを決めるときと、再開先を宣言するときで、同じディレクトリを 2 回解決しない。
#[test]
fn inside_zellij_the_directory_is_resolved_once() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    started(&world, &repo.path, &["-p"]);

    assert_eq!(world.files.resolves_of(&repo.path), 1);
}

#[test]
fn the_directory_to_come_back_in_is_the_real_one_and_the_shell_is_the_configured_one() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.shell = "/run/current-system/sw/bin/zsh".into();
    let link = world.root.join("link");
    world.files.symlink(&link, &repo.path);

    started(&world, &link, &[]);

    assert_eq!(world.zellij.resurrect_commands(), [resurrect(&world, "main", 3, &repo.path)]);
}

#[test]
fn it_is_not_done_outside_zellij_or_for_a_claude_inside_another_one_in_the_same_pane() {
    let mut world = World::new();
    let repo = world.repo("repo");
    started(&world, &repo.path, &[]);
    world.in_pane("main", "3");
    world.hooked_pane = Some("main/3".into());
    started(&world, &repo.path, &[]);

    assert_eq!(world.zellij.resurrect_commands(), []);
}

#[test]
fn it_is_done_with_the_users_own_settings_too_and_a_failure_never_stops_claude() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    started(&world, &repo.path, &["--settings", "x.json"]);
    assert_eq!(world.zellij.resurrect_commands().len(), 1);

    world.zellij.resurrecting_fails();
    let (dir, _, args) = started(&world, &repo.path, &["-p"]);

    assert_eq!((dir, args.len()), (repo.path.clone(), 3), "claude is still started, with the hooks");
}

fn then_shell(world: &World, cwd: &Path, args: &[&str]) -> Vec<String> {
    let mut argv = vec!["run-claude", "--cwd", p(cwd), "--then-shell"];
    if !args.is_empty() {
        argv.push("--");
        argv.extend_from_slice(args);
    }
    // 戻るのは、シェルに置き換われなかったときだけ（偽物はいつもそうなる）
    assert_eq!(world.run(&argv).kind(), agentctl::core::error::Kind::Io);
    world.jobs.events()
}

#[test]
fn then_shell_runs_claude_as_a_job_waits_for_it_and_becomes_the_shell_without_exec_ing_claude() {
    let world = World::new();
    let repo = world.repo("repo");

    let events = then_shell(&world, &repo.path, &["-p"]);

    assert_eq!(
        events,
        ["ignore signals", "save terminal", "spawn", "wait 42", "reclaim foreground", "restore terminal", "restore signals", "exec zsh"]
    );
    assert!(world.claude.started().is_none(), "claude is a child, not what this process becomes");
    let spawned = world.jobs.spawned().expect("claude was started");
    assert_eq!((spawned.dir, spawned.args), (repo.path.clone(), vec![OsString::from("-p")]));
}

#[test]
fn then_shell_starts_claude_exactly_as_the_exec_path_does() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/acc\"\n", repo.path.display()));
    world.in_pane("main", "3");
    let (_, account, args) = started(&world, &repo.path, &["-p"]);
    let marked = world.claude.started().unwrap().hooked;

    then_shell(&world, &repo.path, &["-p"]);

    let spawned = world.jobs.spawned().unwrap();
    assert_eq!((spawned.config_dir, spawned.args, spawned.hooked), (account, args, marked));
    assert_eq!(world.zellij.resurrect_commands().len(), 2, "the pane is declared to come back as a shell in both ways");
}

#[test]
fn then_shell_uses_the_configured_shell() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.shell = "/bin/fish".into();

    assert_eq!(then_shell(&world, &repo.path, &[]).last().map(String::as_str), Some("exec /bin/fish"));
}

#[test]
fn a_claude_that_stops_is_resumed_until_it_ends() {
    use agentctl::core::ports::jobs::Wait;
    let world = World::new();
    let repo = world.repo("repo");
    world.jobs.waits(&[Wait::Stopped, Wait::Stopped, Wait::Exited]);

    let events = then_shell(&world, &repo.path, &[]);

    assert_eq!(
        events,
        [
            "ignore signals",
            "save terminal",
            "spawn",
            "wait 42",
            "resume 42",
            "wait 42",
            "resume 42",
            "wait 42",
            "reclaim foreground",
            "restore terminal",
            "restore signals",
            "exec zsh"
        ]
    );
}

#[test]
fn when_claude_cannot_be_started_the_pane_still_becomes_the_shell() {
    let world = World::new();
    let repo = world.repo("repo");
    world.jobs.spawning_fails();

    let events = then_shell(&world, &repo.path, &[]);

    assert_eq!(
        events,
        ["ignore signals", "save terminal", "spawn", "reclaim foreground", "restore terminal", "restore signals", "exec zsh"]
    );
}

#[test]
fn without_the_flag_claude_replaces_the_process_and_no_job_is_run() {
    let world = World::new();
    let repo = world.repo("repo");

    started(&world, &repo.path, &[]);

    assert_eq!(world.jobs.events(), Vec::<String>::new());
}

#[test]
fn a_claude_killed_by_a_signal_gets_the_terminal_modes_it_left_behind_reset() {
    use agentctl::core::ports::jobs::Wait;
    let world = World::new();
    let repo = world.repo("repo");
    world.jobs.waits(&[Wait::Killed]);

    let events = then_shell(&world, &repo.path, &[]);

    assert_eq!(
        events,
        [
            "ignore signals",
            "save terminal",
            "spawn",
            "wait 42",
            "reclaim foreground",
            "restore terminal after signal",
            "restore signals",
            "exec zsh"
        ]
    );
}

#[test]
fn when_claude_ends_the_declaration_of_its_pane_is_cleared_so_the_shell_is_saved_as_it_is() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");

    then_shell(&world, &repo.path, &[]);

    assert_eq!(world.zellij.cleared_resurrects(), [(Some("main".to_string()), 3)]);
}

#[test]
fn a_failure_to_clear_the_declaration_does_not_stop_the_shell_and_nothing_is_cleared_outside_zellij_or_for_a_nested_claude() {
    let mut world = World::new();
    let repo = world.repo("repo");
    then_shell(&world, &repo.path, &[]);
    world.in_pane("main", "3");
    world.hooked_pane = Some("main/3".into());
    then_shell(&world, &repo.path, &[]);
    assert_eq!(world.zellij.cleared_resurrects(), []);

    world.hooked_pane = None;
    world.zellij.resurrecting_fails();
    let events = then_shell(&world, &repo.path, &[]);

    assert_eq!(events.last().map(String::as_str), Some("exec zsh"));
}

#[test]
fn a_claude_that_ends_tells_the_sidebar_it_left() {
    use agentctl::core::ports::jobs::Wait;
    let mut world = World::new();
    let repo = world.repo("repo");
    world.jobs.waits(&[Wait::Killed]);
    then_shell(&world, &repo.path, &[]);
    assert_eq!(world.zellij.pipes(), [], "outside Zellij nothing is told");

    world.in_pane("main", "3");
    world.jobs.waits(&[Wait::Killed]);
    let events = then_shell(&world, &repo.path, &[]);

    let left =
        Pipe { session: Some("main".into()), name: "workspaces-cwd".into(), payload: r#"{"pane":3,"cwd":null}"#.into(), delivered: true };
    assert_eq!(world.zellij.pipes(), [left]);
    assert_eq!(events.last().map(String::as_str), Some("exec zsh"), "told before the shell replaces the process");
}

#[test]
fn a_failing_pipe_or_clear_does_not_stop_the_shell_or_skip_the_other() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.zellij.resurrecting_fails();
    world.zellij.piping_fails();

    let events = then_shell(&world, &repo.path, &[]);

    assert_eq!(events.last().map(String::as_str), Some("exec zsh"));
    assert_eq!(world.zellij.pipes().len(), 1, "a failed clear does not skip telling the sidebar");
}

#[test]
fn a_nested_claude_does_not_tell_the_sidebar_that_the_outer_one_left() {
    let mut world = World::new();
    let repo = world.repo("repo");
    world.in_pane("main", "3");
    world.hooked_pane = Some("main/3".into());

    then_shell(&world, &repo.path, &[]);

    assert_eq!(world.zellij.pipes(), []);
}
