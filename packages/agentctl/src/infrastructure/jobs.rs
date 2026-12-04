//! シェルのジョブ制御と同じ手順で、Claude を端末の前面のジョブとして動かす（libc）。

use std::cell::RefCell;
use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::fd::AsRawFd;
use std::os::unix::process::CommandExt;
use std::process::Command;

use super::claude::claude_command;
use crate::core::error::{Error, Result};
use crate::core::ports::claude::Invocation;
use crate::core::ports::jobs::{Jobs, Wait};

/// 前面を切り替えるとき（`tcsetpgrp`）に、自分が止められないよう無視する、端末のシグナル。
const JOB_SIGNALS: [libc::c_int; 5] = [libc::SIGINT, libc::SIGQUIT, libc::SIGTSTP, libc::SIGTTOU, libc::SIGTTIN];

/// Claude がシグナルで死んだとき（SIGKILL など）、自分では戻せなかった端末のモードを戻す制御シーケンス。
/// 端末（Zellij のペイン）は、Claude が有効にしたモードを覚えたままなので、シェルに戻っても、そのままだと
/// 画面が代替画面のまま、貼り付けが括られる、フォーカスやマウスやキーの報告が入力に混ざる、といった状態になる。
const TERMINAL_MODE_RESET: &[u8] = concat!(
    "\x1b[?1049l",                                  // 代替画面を抜ける
    "\x1b[?2004l",                                  // bracketed paste を切る
    "\x1b[?1004l",                                  // フォーカスの通知を切る
    "\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l", // マウスの報告を切る
    "\x1b[?1l",                                     // アプリケーションのカーソルキーを切る
    "\x1b[<9u",                                     // kitty keyboard protocol の設定を戻す（積んだ分を捨てる。多めでも害はない）
    "\x1b[>4;0m",                                   // xterm の modifyOtherKeys を切る
    "\x1b[?25h",                                    // カーソルを出す
    "\x1b[?2026l",                                  // 同期出力を切る（入れたまま死ぬと、画面が更新されなくなる）
    "\x1b[0m",                                      // 文字の属性を戻す
)
.as_bytes();

pub struct RealJobs {
    claude_bin: OsString,
    /// Claude を起動する前の端末の設定。
    saved: RefCell<Option<libc::termios>>,
}

impl RealJobs {
    pub fn new(claude_bin: OsString) -> Self {
        Self { claude_bin, saved: RefCell::new(None) }
    }
}

/// 制御端末。無ければ（端末のないところで動かしたとき）、前面の操作は飛ばす。
fn controlling_terminal() -> Option<File> {
    OpenOptions::new().read(true).write(true).open("/dev/tty").ok()
}

fn set_foreground(terminal: &File, group: libc::pid_t) {
    // 背景のグループからでも、SIGTTOU を無視していれば切り替えられる。失敗しても（端末が閉じたなど）続ける
    unsafe { libc::tcsetpgrp(terminal.as_raw_fd(), group) };
}

fn set_signals(handler: libc::sighandler_t) {
    for signal in JOB_SIGNALS {
        unsafe { libc::signal(signal, handler) };
    }
}

impl Jobs for RealJobs {
    fn ignore_job_signals(&self) {
        set_signals(libc::SIG_IGN);
    }

    fn restore_job_signals(&self) {
        set_signals(libc::SIG_DFL);
    }

    fn spawn(&self, invocation: &Invocation) -> Result<u32> {
        let terminal = controlling_terminal();
        let terminal_fd = terminal.as_ref().map(AsRawFd::as_raw_fd);
        let mut command: Command = claude_command(&self.claude_bin, invocation);
        // 新しいプロセスグループ（`setpgid(0, 0)`）にして、そのグループを端末の前面にしてから exec する。
        // 制御端末が開けないときは、前面を切り替えられないので、グループは分けない（背景のグループになって止まるのを避ける）。
        // 無視にした端末のシグナルは exec しても引き継がれるので、既定に戻す。
        if terminal.is_some() {
            command.process_group(0);
        }
        unsafe {
            command.pre_exec(move || {
                if let Some(fd) = terminal_fd {
                    libc::tcsetpgrp(fd, libc::getpid());
                }
                for signal in JOB_SIGNALS {
                    libc::signal(signal, libc::SIG_DFL);
                }
                Ok(())
            });
        }
        let child = command.spawn().map_err(|error| Error::process(format!("failed to start claude: {error}")))?;
        Ok(child.id())
    }

    fn save_terminal(&self) {
        let Some(terminal) = controlling_terminal() else { return };
        let mut attributes: libc::termios = unsafe { std::mem::zeroed() };
        if unsafe { libc::tcgetattr(terminal.as_raw_fd(), &mut attributes) } == 0 {
            *self.saved.borrow_mut() = Some(attributes);
        }
    }

    fn restore_terminal(&self, killed: bool) {
        let Some(terminal) = controlling_terminal() else { return };
        let fd = terminal.as_raw_fd();
        if killed {
            unsafe { libc::write(fd, TERMINAL_MODE_RESET.as_ptr().cast(), TERMINAL_MODE_RESET.len()) };
        }
        if let Some(attributes) = self.saved.borrow().as_ref() {
            // 出力が掃けてから戻す
            unsafe { libc::tcsetattr(fd, libc::TCSADRAIN, attributes) };
        }
        if killed {
            // Claude が読み残した入力（キー入力や、端末の応答）は、シェルに渡さない
            unsafe { libc::tcflush(fd, libc::TCIFLUSH) };
        }
    }

    fn wait(&self, pid: u32) -> Result<Wait> {
        loop {
            let mut status = 0;
            let waited = unsafe { libc::waitpid(pid as libc::pid_t, &mut status, libc::WUNTRACED) };
            if waited < 0 {
                let error = std::io::Error::last_os_error();
                if error.kind() == std::io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(Error::process(format!("failed to wait for claude: {error}")));
            }
            if libc::WIFSTOPPED(status) {
                return Ok(Wait::Stopped);
            }
            if libc::WIFEXITED(status) {
                return Ok(Wait::Exited);
            }
            if libc::WIFSIGNALED(status) {
                return Ok(Wait::Killed);
            }
        }
    }

    fn resume(&self, pid: u32) {
        if let Some(terminal) = controlling_terminal() {
            set_foreground(&terminal, pid as libc::pid_t);
        }
        unsafe {
            libc::kill(-(pid as libc::pid_t), libc::SIGCONT);
            libc::kill(pid as libc::pid_t, libc::SIGCONT);
        }
    }

    fn reclaim_foreground(&self) {
        if let Some(terminal) = controlling_terminal() {
            set_foreground(&terminal, unsafe { libc::getpgrp() });
        }
    }

    fn exec_shell(&self, shell: &str) -> Error {
        // 失敗しても、ペインがすぐ閉じる（`close_on_exit`）と理由が見えないので、標準エラー出力に出し、ほかのシェルを試す
        let mut last = Error::process("no shell to start");
        let fallbacks = [std::env::var("SHELL").ok(), Some("/bin/sh".to_string())];
        for candidate in std::iter::once(shell.to_string()).chain(fallbacks.into_iter().flatten()) {
            let error = Command::new(&candidate).exec();
            eprintln!("agentctl: failed to exec {candidate}: {error}");
            last = Error::process(format!("failed to exec {candidate}: {error}"));
        }
        last
    }
}
