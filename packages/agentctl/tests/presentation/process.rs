use std::path::{Path, PathBuf};

use crate::common::real::write;
use crate::common::*;
use serde_json::{json, Value};

fn stdout_json(output: &std::process::Output) -> Value {
    serde_json::from_slice(&output.stdout)
        .unwrap_or_else(|error| panic!("stdout is not pure JSON ({error}): {}", String::from_utf8_lossy(&output.stdout)))
}

#[test]
fn a_usage_error_is_a_json_error_on_stdout_under_json_and_exits_with_1() {
    let world = RealWorld::new();

    let unknown = world.binary(&["nope", "--json"]).output().unwrap();
    assert_eq!(unknown.status.code(), Some(1));
    assert_eq!(stdout_json(&unknown)["error"]["kind"], "invalid");
    assert!(unknown.stderr.is_empty());

    let missing = world.binary(&["remove", "--json"]).output().unwrap();
    assert_eq!(missing.status.code(), Some(1));
    let error = stdout_json(&missing)["error"].clone();
    assert_eq!(error["kind"], "invalid");
    assert!(error["message"].as_str().unwrap().contains("--path"), "{error}");
}

#[test]
fn without_json_an_error_goes_to_stderr_with_the_program_name_and_stdout_stays_empty() {
    let world = RealWorld::new();

    let output = world.binary(&["remove"]).output().unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty());
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("agentctl: "), "{}", String::from_utf8_lossy(&output.stderr));
}

/// `--` より後ろは、ほかのコマンドに渡す引数なので、そこにある `--json` では JSON にしない。
#[test]
fn a_json_flag_after_the_double_dash_does_not_turn_a_usage_error_into_json() {
    let world = RealWorld::new();

    let output = world.binary(&["nope", "--", "--json"]).output().unwrap();

    assert_eq!(output.status.code(), Some(1));
    assert!(output.stdout.is_empty(), "{}", String::from_utf8_lossy(&output.stdout));
    assert!(String::from_utf8_lossy(&output.stderr).starts_with("agentctl: "), "{}", String::from_utf8_lossy(&output.stderr));
}

/// pane-cwd は Claude Code の hook から呼ばれ、ヘルプのとおりいつも 0 で終わる（Claude を止めない）。
#[test]
fn pane_cwd_exits_with_0_and_warns_even_without_a_home_directory() {
    let world = RealWorld::new();

    for action in ["record", "forget"] {
        let output = world
            .binary(&["pane-cwd", action])
            .env_remove("HOME")
            .env("ZELLIJ_SESSION_NAME", "main")
            .env("ZELLIJ_PANE_ID", "3")
            .stdin(std::process::Stdio::null())
            .output()
            .unwrap();

        assert_eq!(output.status.code(), Some(0), "{action}: {}", String::from_utf8_lossy(&output.stderr));
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("HOME"), "{action}: {}", String::from_utf8_lossy(&output.stderr));
    }
}

#[test]
fn help_succeeds_even_without_a_home_directory() {
    let world = RealWorld::new();

    let output = world.binary(&["--help"]).env_remove("HOME").output().unwrap();

    assert!(output.status.success());
    assert!(String::from_utf8_lossy(&output.stdout).contains("Usage"));
}

#[test]
fn a_command_that_needs_the_environment_fails_clearly_without_a_home_directory() {
    let world = RealWorld::new();

    let output = world.binary(&["list", "--json"]).env_remove("HOME").output().unwrap();

    assert_eq!(output.status.code(), Some(1));
    let error = stdout_json(&output)["error"].clone();
    assert_eq!(error["kind"], "invalid");
    assert!(error["message"].as_str().unwrap().contains("HOME"), "{error}");
}

#[test]
fn a_refused_command_reports_its_kind_and_files_as_json() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    let wt = repo.worktree("feat");
    write(&wt.join("scratch.txt"), "x");

    let output = world.binary(&["remove", "--json", "--path", p(&wt)]).output().unwrap();

    assert_eq!(output.status.code(), Some(1));
    let error = stdout_json(&output)["error"].clone();
    assert_eq!((error["kind"].clone(), error["files"].clone()), (json!("dirty"), json!(["scratch.txt"])));
    assert!(wt.exists());
}

#[test]
fn a_successful_launch_prints_only_the_json_even_when_the_init_script_prints() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    write(&repo.path.join(".worktree/init.sh"), "echo init-noise\n");

    let output = world.binary(&["launch", "--json", "--cwd", p(&repo.path), "--target", "new", "--branch", "feat"]).output().unwrap();

    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    let out = stdout_json(&output);
    assert_eq!(out["branch"], "feat");
    assert!(String::from_utf8_lossy(&output.stderr).contains("init-noise"), "the init script's output goes to stderr");
}

#[test]
fn it_prints_an_empty_list_when_zellij_reports_no_sessions_and_an_io_error_when_it_cannot_start() {
    let world = RealWorld::new();

    let empty = world.binary(&["list", "--json"]).output().unwrap();
    assert!(empty.status.success(), "{}", String::from_utf8_lossy(&empty.stderr));
    assert_eq!(stdout_json(&empty), json!([]));

    let missing = world.binary(&["list", "--json"]).env("AGENTCTL_ZELLIJ_BIN", "/nonexistent/zellij").output().unwrap();
    assert_eq!(missing.status.code(), Some(1));
    assert_eq!(stdout_json(&missing)["error"]["kind"], "io");
}

// exec で置き換わる振る舞い（argv[0]、環境変数、引数）は、本物のバイナリでしか確かめられない

fn recording_claude(world: &RealWorld) -> (PathBuf, PathBuf) {
    let out = world.root.join("claude.out");
    let script = world.script(
        "claude",
        &format!("{{ printf '%s\\n' \"$#\" \"$1\" \"$2\" \"${{CLAUDE_CONFIG_DIR-UNSET}}\"; pwd -P; }} > '{}'", out.display()),
    );
    (script, out)
}

fn recorded(out: &Path) -> Vec<String> {
    std::fs::read_to_string(out).unwrap().lines().map(str::to_string).collect()
}

#[test]
fn the_real_claude_gets_each_argument_as_given_the_directory_and_the_projects_account() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    world.config(&format!("[[projects]]\npath = \"{}\"\nclaude_config_dir = \"/project\"\n", repo.path.display()));
    let (claude, out) = recording_claude(&world);

    let status = world
        .binary(&["run-claude", "--cwd", p(&repo.path), "--", "--model", "a b -x"])
        .env("AGENTCTL_CLAUDE_BIN", &claude)
        .status()
        .unwrap();

    assert!(status.success());
    assert_eq!(recorded(&out), ["2", "--model", "a b -x", "/project", p(&repo.path)]);
}

#[test]
fn the_real_claude_is_not_given_an_account_when_there_is_none_even_if_the_variable_is_set_to_nothing() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    let (claude, out) = recording_claude(&world);

    world
        .binary(&["run-claude", "--cwd", p(&repo.path)])
        .env("AGENTCTL_CLAUDE_BIN", &claude)
        .env("CLAUDE_CONFIG_DIR", "")
        .status()
        .unwrap();

    assert_eq!(recorded(&out)[3], "UNSET");
}

#[test]
fn the_real_claude_keeps_an_account_set_in_the_shell() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    let (claude, out) = recording_claude(&world);

    world
        .binary(&["run-claude", "--cwd", p(&repo.path)])
        .env("AGENTCTL_CLAUDE_BIN", &claude)
        .env("CLAUDE_CONFIG_DIR", "/explicit")
        .status()
        .unwrap();

    assert_eq!(recorded(&out)[3], "/explicit");
}

#[test]
fn claude_is_started_under_the_name_claude_whatever_the_executable_is_called() {
    // Zellij は前面のプロセスの名前で Claude のペインを見つける。`sh -c` は、`$0` が実行したときの名前になる
    let world = RealWorld::new();
    let repo = world.repo("repo");

    let output = world
        .binary(&["run-claude", "--cwd", p(&repo.path), "--", "-c", "echo \"$0\""])
        .env("AGENTCTL_CLAUDE_BIN", "/bin/sh")
        .output()
        .unwrap();

    assert_eq!(String::from_utf8_lossy(&output.stdout).trim(), "claude");
}

#[test]
fn it_reports_an_error_when_claude_cannot_be_started() {
    let world = RealWorld::new();
    let repo = world.repo("repo");

    let output = world
        .binary(&["run-claude", "--cwd", p(&repo.path), "--json"])
        .env("AGENTCTL_CLAUDE_BIN", world.root.join("no-such-claude"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1));
    let error: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["error"]["kind"], "io");
}

#[test]
fn the_recording_hook_writes_under_the_state_home_and_exits_0_even_for_broken_input() {
    use std::io::Write;
    use std::process::Stdio;
    let world = RealWorld::new();
    let state = world.root.join("state");
    let run = |stdin: &str, sub: &str| {
        let mut child = world
            .binary(&["pane-cwd", sub])
            .env("XDG_STATE_HOME", &state)
            .env("ZELLIJ_SESSION_NAME", "main")
            .env("ZELLIJ_PANE_ID", "3")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin.as_bytes()).unwrap();
        child.wait_with_output().unwrap()
    };
    let file = state.join("agentctl/panes/main/3");

    let content = || std::fs::read_to_string(&file).ok().and_then(|text| serde_json::from_str::<Value>(&text).ok());
    let expected = json!({"cwd": "/w/feat", "session_id": "s1"});

    let ok = run(r#"{"session_id":"s1","cwd":"/w/feat"}"#, "record");
    assert_eq!((ok.status.code(), content()), (Some(0), Some(expected.clone())));

    let broken = run("not json", "record");
    assert_eq!((broken.status.code(), content()), (Some(0), Some(expected.clone())));
    assert!(broken.stdout.is_empty() && !broken.stderr.is_empty());

    let other = run(r#"{"session_id":"s2","cwd":"/w/x"}"#, "forget");
    assert_eq!((other.status.code(), content()), (Some(0), Some(expected)), "another session's end keeps it");

    let forgotten = run(r#"{"session_id":"s1","cwd":"/w/feat"}"#, "forget");
    assert_eq!((forgotten.status.code(), file.exists()), (Some(0), false));
}

/// hook の `command` は Claude Code がシェルで実行する。空白や `'` を含むパスのプログラムも、1 語として動く。
#[test]
fn the_hook_command_runs_under_sh_when_the_program_path_has_spaces_and_quotes() {
    use crate::common::real::script_in;
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let dir = world.root.join("my dir/it's");
    let program = script_in(&dir, "agentctl", &format!("printf '%s\\n' \"$@\" > '{}'", seen.display()));
    let settings: Value = serde_json::from_str(&agentctl::core::domain::pane_cwd::hook_settings(program.to_str().unwrap())).unwrap();

    for (event, sub) in [("SessionStart", "record"), ("SessionEnd", "forget")] {
        let command = settings["hooks"][event][0]["hooks"][0]["command"].as_str().unwrap();
        let status = std::process::Command::new("sh").args(["-c", command]).status().unwrap();

        assert!(status.success(), "{command}");
        assert_eq!(std::fs::read_to_string(&seen).unwrap(), format!("pane-cwd\n{sub}\n"), "{command}");
        std::fs::remove_file(&seen).unwrap();
    }
}

#[test]
fn a_claude_given_the_hooks_is_marked_with_its_pane_and_only_a_claude_in_that_pane_gets_no_hooks() {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    let out = world.root.join("claude.out");
    let claude = world.script("claude", &format!("printf '%s\\n' \"$#\" \"${{AGENTCTL_PANE_CWD_HOOKED-UNSET}}\" > '{}'", out.display()));
    let start = |marked: Option<&str>| {
        let mut command = world.binary(&["run-claude", "--cwd", p(&repo.path), "--", "-x"]);
        command.env("AGENTCTL_CLAUDE_BIN", &claude).env("XDG_STATE_HOME", world.root.join("state"));
        command.env("ZELLIJ_SESSION_NAME", "main").env("ZELLIJ_PANE_ID", "3");
        if let Some(mark) = marked {
            command.env("AGENTCTL_PANE_CWD_HOOKED", mark);
        }
        assert!(command.status().unwrap().success());
        std::fs::read_to_string(&out).unwrap().lines().map(str::to_string).collect::<Vec<_>>()
    };

    assert_eq!(start(None), ["3", "main/3"], "--settings <json> -x, and the mark of this pane");
    assert_eq!(start(Some("main/3")), ["1", "main/3"], "a claude inside it: -x only; the mark is inherited, not added");
    assert_eq!(start(Some("other/3")), ["3", "main/3"], "a mark leaked into another session is not ours");
    assert_eq!(start(Some("main/4")), ["3", "main/3"], "nor is one of another pane");
}
