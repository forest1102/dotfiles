//! `src/infrastructure/zellij.rs`: スクリプトの `zellij` に渡す引数と、本物の Zellij（`#[ignore]`: `cargo test -p agentctl --test infrastructure -- --ignored`）。
//! 本物は、専用の HOME・設定・ソケットと、名前が `agentctl-test-` で始まる背景のセッションだけを使い、利用者のセッションには触れない。

use std::cell::RefCell;
use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use agentctl::core::ports::zellij::Zellij;
use agentctl::infrastructure::RealZellij;
use serde_json::Value;
use tempfile::TempDir;

use crate::common::contract::zellij::{zellij_contract, ZellijHarness};
use crate::common::real::{script_in, RealWorld};

#[test]
fn a_session_that_does_not_answer_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = RealZellij { timeout: Duration::from_millis(100), ..RealZellij::new(world.script("zellij", "exec sleep 30")) };
    let start = Instant::now();

    let error = zellij.list_panes("stuck").unwrap_err();

    assert!(error.message.contains("timed out"), "{}", error.message);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_new_tab_gets_its_layout_in_a_file_that_exists_during_the_call_and_the_options_as_single_words() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let zellij = RealZellij::new(world.script("zellij", &format!(
            "for a in \"$@\"; do case \"$a\" in --layout=*) cat \"${{a#--layout=}}\" > '{0}.layout';; esac; printf '%s\\n' \"$a\" >> '{0}.args'; done; echo 42",
            seen.display()
        )));

    let tab_id = zellij.new_tab("-weird name", &world.root, "layout { pane }\n", false).unwrap();

    assert_eq!(tab_id, Some(42));
    let args = std::fs::read_to_string(seen.with_extension("args")).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(&args[..3], ["action", "new-tab", "--no-focus"]);
    assert!(args.contains(&"--name=-weird name") && args.contains(&format!("--cwd={}", world.root.display()).as_str()), "{args:?}");
    assert_eq!(std::fs::read_to_string(seen.with_extension("layout")).unwrap(), "layout { pane }\n");
    let layout_path = args.iter().find_map(|arg| arg.strip_prefix("--layout=")).unwrap();
    assert!(!std::path::Path::new(layout_path).exists(), "the layout file is removed after the call");
}

static COUNTER: AtomicUsize = AtomicUsize::new(0);

struct Isolated {
    _dir: TempDir,
    home: PathBuf,
    sockets: PathBuf,
    config: PathBuf,
    sessions: RefCell<Vec<String>>,
    real: RealZellij,
}

impl Isolated {
    fn new() -> Self {
        let dir = TempDir::new().unwrap();
        let home = dir.path().canonicalize().unwrap();
        let config = home.join("zellij-config");
        fs::create_dir_all(config.join("layouts")).unwrap();
        fs::write(
            config.join("config.kdl"),
            "default_layout \"plain\"\nshow_startup_tips false\nshow_release_notes false\nsession_serialization false\n",
        )
        .unwrap();
        fs::write(config.join("layouts/plain.kdl"), "layout {\n    pane\n}\n").unwrap();
        // ソケットのパスが長いと Zellij が作れないため、短い場所に置く
        let sockets = PathBuf::from(format!("/tmp/agentctl-test-{}-{}", std::process::id(), COUNTER.fetch_add(1, Ordering::SeqCst)));
        fs::create_dir_all(&sockets).unwrap();
        // `RealZellij` は環境変数を渡せないので、隔離を済ませてから zellij を呼ぶスクリプトを `bin` にする
        let wrapper = script_in(
            &home,
            "zellij-isolated",
            &format!(
                "unset ZELLIJ ZELLIJ_SESSION_NAME\nexport HOME='{}' ZELLIJ_CONFIG_DIR='{}' ZELLIJ_CONFIG_FILE='{}' ZELLIJ_SOCKET_DIR='{}'\nexec zellij \"$@\"",
                home.display(),
                config.display(),
                config.join("config.kdl").display(),
                sockets.display()
            ),
        );
        Self { _dir: dir, home, sockets, config, sessions: RefCell::new(Vec::new()), real: RealZellij::new(wrapper) }
    }

    fn env(&self, command: &mut Command) {
        command
            .env("HOME", &self.home)
            .env("AGENTCTL_CONFIG", self.home.join("config.toml"))
            .env("ZELLIJ_CONFIG_DIR", &self.config)
            .env("ZELLIJ_CONFIG_FILE", self.config.join("config.kdl"))
            .env("ZELLIJ_SOCKET_DIR", &self.sockets)
            .env_remove("ZELLIJ")
            .env_remove("ZELLIJ_SESSION_NAME");
    }

    fn zellij(&self) -> Command {
        let mut command = Command::new("zellij");
        self.env(&mut command);
        command
    }

    fn agentctl(&self, args: &[&str]) -> Output {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentctl"));
        command.args(args).current_dir(&self.home);
        self.env(&mut command);
        command.output().unwrap()
    }

    fn agentctl_json(&self, args: &[&str]) -> Value {
        let output = self.agentctl(&[args, &["--json"]].concat());
        assert!(
            output.status.success(),
            "{args:?}: {}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    fn action(&self, session: &str, args: &[&str]) {
        let output = self.zellij().arg(format!("--session={session}")).arg("action").args(args).output().unwrap();
        assert!(output.status.success(), "{args:?}: {}", String::from_utf8_lossy(&output.stderr));
    }

    fn name(&self, suffix: &str) -> String {
        let name = format!("agentctl-test-{suffix}-{}", std::process::id());
        self.sessions.borrow_mut().push(name.clone());
        name
    }
}

impl Drop for Isolated {
    fn drop(&mut self) {
        for name in self.sessions.borrow().iter() {
            let _ = self.zellij().args(["kill-session", "--", name]).output();
            let _ = self.zellij().args(["delete-session", "--force", "--", name]).output();
        }
        let _ = fs::remove_dir_all(&self.sockets);
    }
}

impl ZellijHarness for Isolated {
    type Z = RealZellij;
    fn zellij(&self) -> &RealZellij {
        &self.real
    }
    fn session_name(&self, suffix: &str) -> String {
        self.name(suffix)
    }
    fn cwd(&self) -> PathBuf {
        self.home.clone()
    }
    fn add_pane(&self, session: &str) {
        let output = self.zellij().args(["--session", session, "run", "--", "sleep", "600"]).output().unwrap();
        assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stderr));
    }
}

#[test]
#[ignore = "starts a real Zellij server"]
fn the_real_zellij_keeps_the_zellij_contract() {
    zellij_contract(Isolated::new);
}

#[test]
#[ignore = "starts a real Zellij server"]
fn a_process_run_in_a_shell_pane_is_found_by_the_names_in_the_config_and_its_screen_is_read() {
    let zellij = Isolated::new();
    let name = zellij.name("list");
    let created = zellij.zellij().args(["attach", "--create-background", &name]).current_dir(&zellij.home).output().unwrap();
    assert!(created.status.success(), "{}", String::from_utf8_lossy(&created.stderr));

    // `sleep` を名前にし、画面に出した目印だけで `blocked` と決める規則にして、画面を読めていることも確かめる
    fs::write(zellij.home.join("config.toml"), "[detect]\ncommands = [\"sleep\"]\n").unwrap();
    fs::write(
        zellij.home.join("detect.toml"),
        "[[rules]]\nid = \"marker\"\nstate = \"blocked\"\npriority = 1\nregion = \"whole_recent\"\ncontains = [\"agentctl-marker\"]\n",
    )
    .unwrap();

    // シェルが起動するのを待ち、そのペインを `sleep` に置き換える
    let deadline = Instant::now() + Duration::from_secs(20);
    let found = loop {
        zellij.action(&name, &["write-chars", "--pane-id", "terminal_0", "echo agentctl-marker; exec sleep 300"]);
        zellij.action(&name, &["write", "--pane-id", "terminal_0", "13"]);
        std::thread::sleep(Duration::from_millis(500));
        let list = zellij.agentctl_json(&["list"]);
        if list.as_array().is_some_and(|list| !list.is_empty() && list[0]["state"] == "blocked") || Instant::now() > deadline {
            break list;
        }
    };

    assert_eq!(found.as_array().unwrap().len(), 1, "{found}");
    assert_eq!((found[0]["zellij_session"].as_str(), found[0]["pane_id"].as_u64()), (Some(name.as_str()), Some(0)));
    assert_eq!(found[0]["state"], "blocked", "the screen of the pane was read: {found}");

    // 名前が既定の `claude` のままなら、`sleep` のペインは Claude とみなさない
    fs::write(zellij.home.join("config.toml"), "").unwrap();
    assert_eq!(zellij.agentctl_json(&["list"]), serde_json::json!([]));
}

#[test]
#[ignore = "starts a real Zellij server"]
fn a_group_can_be_created_listed_and_removed_with_the_workspace_layout() {
    let zellij = Isolated::new();
    fs::write(zellij.config.join("config.kdl"), "default_layout \"workspace\"\n").unwrap();
    fs::write(zellij.config.join("layouts/workspace.kdl"), "layout {\n    pane name=\"from-the-workspace-layout\"\n}\n").unwrap();
    let name = zellij.name("group");
    let cwd = zellij.home.to_str().unwrap().to_string();

    let created = zellij.agentctl_json(&["group", "new", &name, "--cwd", &cwd]);
    assert_eq!(created["name"].as_str(), Some(name.as_str()));

    let list = zellij.agentctl_json(&["group", "list"]);
    assert!(list.as_array().unwrap().iter().any(|group| group["name"] == name.as_str()), "{list}");

    // 新しいグループは、組み込みの既定ではなく、`workspace` のレイアウトで始まる
    let dump = zellij.zellij().args(["--session", &name, "action", "dump-layout"]).output().unwrap();
    let layout = String::from_utf8_lossy(&dump.stdout);

    let removed = zellij.agentctl_json(&["group", "remove", &name, "--force"]);
    assert_eq!(removed["removed"].as_str(), Some(name.as_str()));
    assert!(layout.contains("from-the-workspace-layout"), "{layout}");
    let after = zellij.agentctl_json(&["group", "list"]);
    assert!(after.as_array().unwrap().iter().all(|group| group["name"] != name.as_str()));
}

#[test]
fn a_new_pane_is_opened_in_the_given_session_with_the_direction_and_the_directory_as_single_words() {
    use agentctl_types::Split;
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));

    zellij.new_pane(Some("-odd"), Split::Down, Some(&world.root)).unwrap();
    zellij.new_pane(None, Split::Right, None).unwrap();

    let args = std::fs::read_to_string(&seen).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let cwd = format!("--cwd={}", world.root.display());
    assert_eq!(args[..6], ["--session=-odd", "action", "new-pane", "--direction", "down", cwd.as_str()]);
    assert_eq!(args[6..], ["action", "new-pane", "--direction", "right"]);
}

#[test]
fn a_directory_that_is_not_utf8_reaches_zellij_byte_for_byte() {
    use agentctl_types::Split;
    use std::os::unix::ffi::OsStrExt;
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));
    let dir = world.root.join(std::ffi::OsStr::from_bytes(b"d\xff\xfe"));

    zellij.new_pane(Some("main"), Split::Right, Some(&dir)).unwrap();

    let bytes = std::fs::read(&seen).unwrap();
    let expected = [b"--cwd=".as_slice(), dir.as_os_str().as_bytes(), b"\n"].concat();
    assert!(bytes.windows(expected.len()).any(|window| window == expected), "{:?}", String::from_utf8_lossy(&bytes));
}

/// 新しいセッションのサーバーは、作った側の環境を引き継ぐ。目印が漏れると、そのセッションの Claude に hooks が付かなくなる。
/// 目印は、テストプロセスではなく agentctl の子プロセスの環境にだけ入れる。
#[test]
fn a_session_created_from_a_marked_claude_does_not_inherit_the_mark() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    // `RealWorld::binary` は `<root>/zellij` を書き直すので、別の名前にする
    let body = format!(
        "case \"$1\" in attach) printf '%s' \"${{AGENTCTL_PANE_CWD_HOOKED-UNSET}}\" > '{0}';; list-sessions) if [ -f '{0}' ]; then echo 'g [Created 1s ago]'; else echo 'No active zellij sessions found.' >&2; exit 1; fi;; esac",
        seen.display()
    );
    let fake = world.script("fake-zellij", &body);

    let output = world
        .binary(&["group", "new", "g", "--cwd", world.root.to_str().unwrap(), "--json"])
        .env("AGENTCTL_ZELLIJ_BIN", &fake)
        .env("AGENTCTL_PANE_CWD_HOOKED", "main/3")
        .output()
        .unwrap();

    assert!(output.status.success(), "{}", String::from_utf8_lossy(&output.stdout));
    assert_eq!(std::fs::read_to_string(&seen).unwrap(), "UNSET");
}

#[test]
fn the_resurrect_command_is_set_for_the_pane_in_the_session_with_the_directory_as_single_words() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));

    zellij.set_resurrect_command(Some("-odd"), 3, &world.root, "zsh").unwrap();
    zellij.set_resurrect_command(None, 4, std::path::Path::new("/-x y"), "zsh").unwrap();

    let args = std::fs::read_to_string(&seen).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let cwd = format!("--cwd={}", world.root.display());
    assert_eq!(args[..7], ["--session=-odd", "action", "set-resurrect-command", "--pane-id", "terminal_3", cwd.as_str(), "--"]);
    assert_eq!(args[7..], ["zsh", "action", "set-resurrect-command", "--pane-id", "terminal_4", "--cwd=/-x y", "--", "zsh"]);
}

#[test]
fn a_pipe_is_sent_to_the_session_by_name_with_the_payload_after_the_double_dash() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));

    zellij.pipe(Some("-odd"), "workspaces-cwd", r#"{"pane":3,"cwd":"/w/feat"}"#).unwrap();
    zellij.pipe(None, "workspaces-cwd", "-x").unwrap();

    let args = std::fs::read_to_string(&seen).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[..5], ["--session=-odd", "pipe", "--name", "workspaces-cwd", "--"]);
    assert_eq!(args[5..], [r#"{"pane":3,"cwd":"/w/feat"}"#, "pipe", "--name", "workspaces-cwd", "--", "-x"]);
}

#[test]
fn a_pipe_that_does_not_finish_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = RealZellij { timeout: Duration::from_millis(100), ..RealZellij::new(world.script("zellij", "exec sleep 30")) };
    let start = Instant::now();

    let error = zellij.pipe(Some("stuck"), "workspaces-cwd", "{}").unwrap_err();

    assert!(error.message.contains("timed out"), "{}", error.message);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_pipe_that_zellij_refuses_is_an_error() {
    let world = RealWorld::new();
    let zellij = RealZellij::new(world.script("zellij", "echo 'no such session' >&2; exit 1"));

    let error = zellij.pipe(Some("gone"), "workspaces-cwd", "{}").unwrap_err();

    assert!(error.message.contains("no such session"), "{}", error.message);
}

#[test]
fn the_resurrect_command_of_a_pane_is_cleared_with_the_pane_id_in_the_session() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));

    zellij.clear_resurrect_command(Some("main"), 3).unwrap();
    zellij.clear_resurrect_command(None, 4).unwrap();

    let args = std::fs::read_to_string(&seen).unwrap();
    let args: Vec<&str> = args.lines().collect();
    assert_eq!(args[..5], ["--session=main", "action", "set-resurrect-command", "--pane-id", "terminal_3"]);
    assert_eq!(args[5..], ["--clear", "action", "set-resurrect-command", "--pane-id", "terminal_4", "--clear"]);
}

/// 名前に `EXITED` を含む動いているグループを、終わったものと取り違えて、動いているエージェントの確認を飛ばさない。
#[test]
fn a_running_group_whose_name_contains_exited_is_not_removed_without_checking_its_agents() {
    let world = RealWorld::new();
    let deleted = world.root.join("deleted");
    // 一覧には動いているセッションとして出し、ペインの一覧は読めない（確かめられない）ものにする
    let body = format!(
        "case \"$1\" in list-sessions) echo 'work-EXITED [Created 1m ago]';; --session=*) echo 'cannot list' >&2; exit 1;; delete-session) touch '{}';; esac",
        deleted.display()
    );
    let fake = world.script("fake-zellij", &body);

    let output = world.binary(&["group", "remove", "work-EXITED", "--json"]).env("AGENTCTL_ZELLIJ_BIN", &fake).output().unwrap();

    assert_eq!(output.status.code(), Some(1), "{}", String::from_utf8_lossy(&output.stdout));
    let error: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(error["error"]["kind"], "refused", "{error}");
    assert!(!deleted.exists(), "the group was not deleted");
}

/// 上限より長く止まる `zellij`。上限は短く渡し、1 本 1 秒以内に終える。
fn stuck_zellij(world: &RealWorld) -> RealZellij {
    RealZellij { timeout: Duration::from_millis(100), ..RealZellij::new(world.script("zellij", "exec sleep 10")) }
}

fn assert_gave_up(result: agentctl::core::error::Result<()>, what: &str, start: Instant) {
    let error = result.unwrap_err();
    assert!(error.message.contains("timed out") && error.message.contains(what), "{}", error.message);
    assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
}

#[test]
fn a_new_tab_that_zellij_does_not_open_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = stuck_zellij(&world);
    let start = Instant::now();

    assert_gave_up(zellij.new_tab("t", &world.root, "layout { pane }\n", false).map(drop), "new-tab", start);
}

#[test]
fn creating_a_session_that_does_not_finish_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = stuck_zellij(&world);
    let start = Instant::now();

    assert_gave_up(zellij.create_session("g", &world.root), "attach", start);
}

#[test]
fn switching_to_a_session_that_does_not_answer_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = stuck_zellij(&world);
    let start = Instant::now();

    assert_gave_up(zellij.switch_session("g", Some(&world.root)), "switch-session", start);
}

#[test]
fn deleting_a_session_that_does_not_answer_in_time_is_an_error_not_a_hang() {
    let world = RealWorld::new();
    let zellij = stuck_zellij(&world);
    let start = Instant::now();

    assert_gave_up(zellij.delete_session("g"), "delete-session", start);
}

#[test]
fn switching_sessions_passes_the_directory_as_one_word_and_the_name_after_the_double_dash() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let body = format!("for a in \"$@\"; do printf '%s\\n' \"$a\" >> '{}'; done", seen.display());
    let zellij = RealZellij::new(world.script("zellij", &body));

    zellij.switch_session("-odd", Some(&world.root)).unwrap();
    zellij.switch_session("g", None).unwrap();

    let args = std::fs::read_to_string(&seen).unwrap();
    let args: Vec<&str> = args.lines().collect();
    let cwd = format!("--cwd={}", world.root.display());
    assert_eq!(args[..5], ["action", "switch-session", cwd.as_str(), "--", "-odd"]);
    assert_eq!(args[5..], ["action", "switch-session", "--", "g"]);
}

/// 失敗と時間切れのエラーは、呼んだコマンドの名前と（指したなら）セッションを含む。
#[test]
fn a_failure_or_a_timeout_names_the_command_and_the_session() {
    use agentctl_types::Split;
    let world = RealWorld::new();
    let failing = RealZellij::new(world.script("zellij", "echo boom >&2; exit 1"));
    let message = |result: agentctl::core::error::Result<()>| result.unwrap_err().message;

    assert_eq!(message(failing.list_panes("s").map(drop)), "zellij list-panes failed in s: boom");
    assert_eq!(message(failing.new_pane(None, Split::Right, None)), "zellij new-pane failed: boom");
    assert_eq!(message(failing.new_tab("t", &world.root, "layout { pane }\n", false).map(drop)), "zellij new-tab failed: boom");
    assert_eq!(message(failing.pipe(Some("s"), "p", "x")), "zellij pipe failed in s: boom");
    assert_eq!(message(failing.sessions().map(drop)), "zellij list-sessions failed: boom");
    assert_eq!(message(failing.create_session("g", &world.root)), "zellij attach --create-background failed: boom");
    assert_eq!(message(failing.switch_session("g", None)), "zellij action switch-session failed: boom");
    assert_eq!(message(failing.delete_session("g")), "zellij delete-session failed: boom");

    let stuck = stuck_zellij(&world);
    assert_eq!(message(stuck.list_panes("s").map(drop)), "zellij list-panes timed out in s");
    assert_eq!(message(stuck.new_tab("t", &world.root, "layout { pane }\n", false).map(drop)), "zellij new-tab timed out");
    assert_eq!(message(stuck.pipe(None, "p", "x")), "zellij pipe timed out");
    assert_eq!(message(stuck.sessions().map(drop)), "zellij list-sessions timed out");
    assert_eq!(message(stuck.create_session("g", &world.root)), "zellij attach --create-background timed out");
}
