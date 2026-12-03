//! `run-claude --then-shell` を、疑似端末の上の本物のプロセスで確かめる。
//! Zellij は、ペインの前面のプロセス（端末の前面のプロセスグループ）で Claude を見つける。そのため、Claude の実行中は前面が Claude のグループで、
//! 終わったあとは agentctl が自分をシェルに置き換え、シェルが前面になる。
//!
//! 外部のコマンドは、`sh`、`echo`、`mv`、`sleep`、`touch`、`stty`、`git`（リポジトリの用意）だけに頼る（Nix のビルドの PATH には `ps` が無い）。
//! プロセスグループと前面のグループは、テストが `getpgid` と `tcgetpgrp` で直接調べる。

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io::{Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::common::*;

static PTSNAME: Mutex<()> = Mutex::new(());

/// 疑似端末（親が持つ側と、子の制御端末になる側）。
struct Pty {
    master: File,
    slave: OwnedFd,
}

/// 疑似端末が使えない環境（サンドボックスなど）では `None`。
fn open_pty() -> Option<Pty> {
    let _guard = PTSNAME.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    unsafe {
        let master = libc::posix_openpt(libc::O_RDWR | libc::O_NOCTTY);
        if master < 0 {
            return None;
        }
        assert_eq!(libc::grantpt(master), 0);
        assert_eq!(libc::unlockpt(master), 0);
        let name = CString::from(CStr::from_ptr(libc::ptsname(master)));
        let slave = libc::open(name.as_ptr(), libc::O_RDWR | libc::O_NOCTTY);
        assert!(slave >= 0, "cannot open the slave side");
        Some(Pty { master: File::from_raw_fd(master), slave: OwnedFd::from_raw_fd(slave) })
    }
}

fn wait_for(path: &Path) -> String {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(15) {
        if let Ok(text) = std::fs::read_to_string(path) {
            if !text.is_empty() {
                return text.trim().to_string();
            }
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("{} did not appear", path.display());
}

fn file(out: &Path, name: &str) -> PathBuf {
    PathBuf::from(format!("{}.{name}", out.display()))
}

/// 動かす偽の claude。
enum FakeClaude {
    /// `/bin/sh -c <script>`（arg0 が `claude` になる）。
    Sh(String),
    /// スクリプトのファイル（`--settings …` などの引数は読まない）。
    Script(String),
}

struct Setup {
    world: RealWorld,
    out: PathBuf,
    pty: Pty,
    agentctl: Child,
    /// 端末に出た（子が書いた）もの。
    output: Arc<Mutex<Vec<u8>>>,
    /// 起動する前の端末の設定。
    initial: libc::termios,
}

impl Setup {
    fn foreground(&self) -> i64 {
        i64::from(unsafe { libc::tcgetpgrp(self.pty.master.as_raw_fd()) })
    }

    fn terminal_modes(&self) -> libc::termios {
        terminal_modes(&self.pty.master)
    }
}

fn terminal_modes(master: &File) -> libc::termios {
    let mut modes: libc::termios = unsafe { std::mem::zeroed() };
    assert_eq!(unsafe { libc::tcgetattr(master.as_raw_fd(), &mut modes) }, 0, "tcgetattr on the pty failed");
    modes
}

fn same_modes(a: &libc::termios, b: &libc::termios) -> bool {
    // PENDIN は、モードを切り替えた直後に、読み込み待ちの入力を打ち直すためにカーネルが一時的に立てる印で、設定ではない
    let local = |modes: &libc::termios| modes.c_lflag & !libc::PENDIN;
    (a.c_iflag, a.c_oflag, a.c_cflag, local(a), a.c_cc) == (b.c_iflag, b.c_oflag, b.c_cflag, local(b), b.c_cc)
}

/// 偽のシェル（`$$` を書いて、テストが `release_shell` するまで残る。テストはその間に前面や端末の設定を調べる。時間には頼らない）。
fn fake_shell(world: &RealWorld, out: &Path) -> PathBuf {
    world.script(
        "fake-shell",
        &format!("echo $$ > '{0}.shell.t'; mv '{0}.shell.t' '{0}.shell'; while [ ! -f '{0}.go' ]; do sleep 0.02; done", out.display()),
    )
}

fn release_shell(out: &Path) {
    std::fs::write(file(out, "go"), "").unwrap();
}

/// 偽の claude を終わらせる合図（`{out}.cgo` を待つ偽の claude 用）。
fn release_claude(out: &Path) {
    std::fs::write(file(out, "cgo"), "").unwrap();
}

/// 偽の claude と偽のシェルで、`run-claude --then-shell` を疑似端末の上で動かす。`configure` で、環境などを足せる。
fn start(claude: impl FnOnce(&Path) -> FakeClaude, configure: impl FnOnce(&RealWorld, &Path, &mut Command)) -> Option<Setup> {
    let world = RealWorld::new();
    let repo = world.repo("repo");
    let out = world.root.join("out");
    let shell = fake_shell(&world, &out);
    let pty = open_pty()?;
    let mut command;
    match claude(&out) {
        FakeClaude::Sh(script) => {
            command = world.binary(&["run-claude", "--cwd", p(&repo.path), "--then-shell", "--", "-c", &script]);
            command.env("AGENTCTL_CLAUDE_BIN", "/bin/sh");
        }
        FakeClaude::Script(body) => {
            command = world.binary(&["run-claude", "--cwd", p(&repo.path), "--then-shell"]);
            command.env("AGENTCTL_CLAUDE_BIN", world.script("claude-fake", &body));
        }
    }
    command.env("AGENTCTL_SHELL", &shell);
    configure(&world, &out, &mut command);
    command.stdin(Stdio::from(pty.slave.try_clone().unwrap()));
    command.stdout(Stdio::from(pty.slave.try_clone().unwrap()));
    command.stderr(Stdio::from(pty.slave.try_clone().unwrap()));
    unsafe {
        command.pre_exec(|| {
            // 新しいセッションの先頭になり、標準入力の端末を制御端末にする（Zellij のペインの子と同じ）
            libc::setsid();
            libc::ioctl(0, libc::TIOCSCTTY as _, 0);
            Ok(())
        });
    }
    let initial = terminal_modes(&pty.master);
    let agentctl = command.spawn().expect("agentctl starts");
    // 端末の出力を集める。読み手がいないと、セッションの先頭のプロセスは、終わるときに端末の出力が掃けるのを待ち続ける
    let output = Arc::new(Mutex::new(Vec::new()));
    let mut reader = pty.master.try_clone().expect("the master side can be cloned");
    let collected = Arc::clone(&output);
    std::thread::spawn(move || {
        let mut buffer = [0u8; 1024];
        while let Ok(read) = reader.read(&mut buffer) {
            if read == 0 {
                break;
            }
            collected.lock().unwrap().extend_from_slice(&buffer[..read]);
        }
    });
    Some(Setup { world, out, pty, agentctl, output, initial })
}

/// 疑似端末が無いとき。`AGENTCTL_REQUIRE_PTY` があれば（Nix のテストなど）、飛ばさずに失敗にする。
fn unavailable() {
    assert!(std::env::var_os("AGENTCTL_REQUIRE_PTY").is_none(), "AGENTCTL_REQUIRE_PTY is set, but no pseudo-terminal can be opened here");
    eprintln!("skipped: no pseudo-terminal is available here");
}

/// 端末に出たものに `needle` が現れるのを、時間を区切って待つ（読み取りは別のスレッド）。
fn output_contains(setup: &Setup, needle: &str) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(10) {
        if String::from_utf8_lossy(&setup.output.lock().unwrap()).contains(needle) {
            return true;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    false
}

fn pid_of(out: &Path, name: &str) -> i64 {
    wait_for(&file(out, name)).parse().expect("a pid")
}

fn process_group(pid: i64) -> i64 {
    i64::from(unsafe { libc::getpgid(pid as libc::pid_t) })
}

/// `w <ファイル> <内容>`: 読む側が途中の内容を見ないよう、置き換えて書く関数（シェルの文）。
const WRITER: &str = "w() { echo \"$2\" > \"$1.t\"; mv \"$1.t\" \"$1\"; };";

#[test]
fn while_claude_runs_the_terminal_is_in_the_foreground_for_its_own_group_and_afterwards_the_pane_process_becomes_the_shell() {
    let Some(mut setup) = start(
        |out| {
            FakeClaude::Sh(format!(
                "{WRITER} w '{0}.argv0' \"$0\"; w '{0}.claude' $$; while [ ! -f '{0}.cgo' ]; do sleep 0.02; done",
                out.display()
            ))
        },
        |_, _, _| {},
    ) else {
        return unavailable();
    };
    let out = setup.out.clone();
    let agentctl = i64::from(setup.agentctl.id());

    let argv0 = wait_for(&file(&out, "argv0"));
    let claude = pid_of(&out, "claude");
    // 実行中: Zellij が前面のプロセスで見つける Claude は、arg0 が `claude` で、agentctl（ペインの子）とは別のグループ
    assert_eq!(argv0, "claude");
    assert_eq!(process_group(claude), claude, "claude leads its own group");
    assert_eq!(setup.foreground(), claude, "the terminal's foreground group is claude's");
    assert_ne!(setup.foreground(), agentctl, "and it is not the pane process's group");

    // 終わったあと: ペインの子の pid のまま、シェルに置き換わり、前面はそのシェル
    release_claude(&out);
    let shell = pid_of(&out, "shell");
    assert_eq!(shell, agentctl, "the shell is the pane process");
    assert_eq!(process_group(shell), agentctl);
    assert_eq!(setup.foreground(), agentctl, "and it leads the foreground group");
    assert!(same_modes(&setup.initial, &setup.terminal_modes()));
    release_shell(&out);
    assert!(setup.agentctl.wait().unwrap().success());
    assert!(
        !String::from_utf8_lossy(&setup.output.lock().unwrap()).contains("\x1b[?1049l"),
        "a claude that ended normally gets no mode reset"
    );
    drop(setup.world);
}

#[test]
fn a_ctrl_c_while_claude_runs_ends_claude_and_not_the_pane_which_becomes_the_shell() {
    let Some(mut setup) = start(|out| FakeClaude::Sh(format!("{WRITER} w '{0}.ready' 1; sleep 30", out.display())), |_, _, _| {}) else {
        return unavailable();
    };
    let out = setup.out.clone();
    release_shell(&out);
    let agentctl = i64::from(setup.agentctl.id());
    wait_for(&file(&out, "ready"));

    // 端末が、前面（claude）のグループに SIGINT を送る
    setup.pty.master.write_all(b"\x03").unwrap();

    assert_eq!(pid_of(&out, "shell"), agentctl);
    assert!(setup.agentctl.wait().unwrap().success());
}

/// 設定・git の読み込みや Zellij への依頼の間（Claude を起動する前）に Ctrl-c を押しても、ペインの子（agentctl）は死なない。
#[test]
fn a_ctrl_c_while_agentctl_is_still_setting_up_does_not_end_the_pane() {
    let Some(mut setup) = start(
        |out| FakeClaude::Script(format!("{WRITER} w '{0}.claude' $$", out.display())),
        |world, out, command| {
            // 最初の呼び出し（起動前の `set-resurrect-command`）だけ、遅くする
            let slow =
                world.script("slow-zellij", &format!("if [ ! -f '{0}.slow' ]; then echo 1 > '{0}.slow'; sleep 3; fi", out.display()));
            command.env("AGENTCTL_ZELLIJ_BIN", slow).env("ZELLIJ_SESSION_NAME", "main").env("ZELLIJ_PANE_ID", "3");
            command.env("XDG_STATE_HOME", world.root.join("state"));
        },
    ) else {
        return unavailable();
    };
    let out = setup.out.clone();
    release_shell(&out);
    let agentctl = i64::from(setup.agentctl.id());
    wait_for(&file(&out, "slow"));

    // まだ Claude は起動していない。前面は agentctl のグループ
    setup.pty.master.write_all(b"\x03").unwrap();

    // 準備中の Ctrl-c は無視され、Claude はそのまま起動する
    assert_eq!(pid_of(&out, "shell"), agentctl, "the pane process survived and became the shell");
    assert!(file(&out, "claude").exists(), "claude was started all the same");
    assert!(setup.agentctl.wait().unwrap().success());
}

/// Claude が SIGKILL で死ぬと、raw モードなどの設定も、代替画面などのモードも、戻されないまま残る。
#[test]
fn when_claude_is_killed_the_terminal_settings_come_back_and_the_modes_it_left_are_reset() {
    let Some(mut setup) =
        start(|out| FakeClaude::Sh(format!("{WRITER} w '{0}.claude' $$; stty raw -echo -isig; kill -9 $$", out.display())), |_, _, _| {})
    else {
        return unavailable();
    };
    let out = setup.out.clone();
    let agentctl = i64::from(setup.agentctl.id());

    // シェルが前面にいる間に調べる
    assert_eq!(pid_of(&out, "shell"), agentctl);

    assert!(same_modes(&setup.initial, &setup.terminal_modes()), "the terminal is as it was before claude");
    release_shell(&out);
    assert!(setup.agentctl.wait().unwrap().success());
    for reset in ["\x1b[?1049l", "\x1b[?2026l", "\x1b[0m"] {
        assert!(output_contains(&setup, reset), "{reset:?} is written");
    }
}

/// 起動前の「無視する」は、Claude にもシェルにも持ち込まない。シェルで Ctrl-c を押せば、シェルは SIGINT で終わる。
#[test]
fn the_shell_the_pane_becomes_has_the_default_signal_handling_back() {
    use std::os::unix::process::ExitStatusExt;
    let Some(mut setup) = start(|out| FakeClaude::Sh(format!("{WRITER} w '{0}.claude' $$", out.display())), |_, _, _| {}) else {
        return unavailable();
    };
    let out = setup.out.clone();
    pid_of(&out, "shell");

    // シェルが前面にいる間の Ctrl-c
    setup.pty.master.write_all(b"\x03").unwrap();

    let status = setup.agentctl.wait().unwrap();
    assert_eq!(status.signal(), Some(libc::SIGINT), "SIGINT is not ignored any more in the shell: {status:?}");
}
