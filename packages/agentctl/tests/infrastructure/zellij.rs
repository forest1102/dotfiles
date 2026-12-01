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
    let zellij = RealZellij { bin: world.script("zellij", "exec sleep 30").into() };
    let start = Instant::now();

    let error = zellij.list_panes("stuck").unwrap_err();

    assert!(error.message.contains("timed out"), "{}", error.message);
    assert!(start.elapsed() < Duration::from_secs(15));
}

#[test]
fn a_new_tab_gets_its_layout_in_a_file_that_exists_during_the_call_and_the_options_as_single_words() {
    let world = RealWorld::new();
    let seen = world.root.join("seen");
    let zellij = RealZellij { bin: world.script("zellij", &format!(
            "for a in \"$@\"; do case \"$a\" in --layout=*) cat \"${{a#--layout=}}\" > '{0}.layout';; esac; printf '%s\\n' \"$a\" >> '{0}.args'; done; echo 42",
            seen.display()
        )).into() };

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
        Self { _dir: dir, home, sockets, config, sessions: RefCell::new(Vec::new()), real: RealZellij { bin: wrapper.into() } }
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
