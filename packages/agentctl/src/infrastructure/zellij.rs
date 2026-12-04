use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use agentctl_types::Split;

use super::process::run_with_timeout;
use crate::core::domain::groups::{parse_sessions, SessionInfo};
use crate::core::domain::pane::PaneInfo;
use crate::core::domain::pane_cwd::HOOKED_ENV;
use crate::core::error::{Error, Result};
use crate::core::ports::zellij::Zellij;

/// 固まったセッションが一覧全体や Claude の hook を止めないよう、zellij の呼び出しにはすべて時間の上限を付ける。
const SESSION_TIMEOUT: Duration = Duration::from_secs(5);

fn zellij_ok(mut command: Command, what: &str, timeout: Duration) -> Result<()> {
    let output = run_with_timeout(&mut command, timeout)
        .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
        .ok_or_else(|| Error::process(format!("zellij {what} timed out")))?;
    if output.status.success() {
        return Ok(());
    }
    Err(Error::process(format!("zellij {what} failed: {}", String::from_utf8_lossy(&output.stderr).trim())))
}

pub struct RealZellij {
    pub bin: OsString,
    /// 1 回の呼び出しの上限。
    pub timeout: Duration,
}

impl RealZellij {
    /// 上限は既定の 5 秒。
    pub fn new(bin: impl Into<OsString>) -> Self {
        Self { bin: bin.into(), timeout: SESSION_TIMEOUT }
    }

    /// セッションを指して `zellij action …` を実行し、標準出力を返す。名前は `--session=` でつなぎ、`-` 始まりでも取り違えさせない。
    fn session_action(&self, session: &str, args: &[&str]) -> Result<String> {
        let args: Vec<OsString> = args.iter().map(OsString::from).collect();
        self.session_action_os(session, &args)
    }

    /// `session_action` の、UTF-8 でないパスも崩さない版。
    fn session_action_os(&self, session: &str, args: &[OsString]) -> Result<String> {
        self.action_os(Some(session), args)
    }

    /// `zellij [--session=S] action …` を、時間の上限付きで実行する。`session` が無ければ、自分のセッション（環境変数）。
    fn action_os(&self, session: Option<&str>, args: &[OsString]) -> Result<String> {
        let mut command = Command::new(&self.bin);
        if let Some(session) = session {
            command.arg(format!("--session={session}"));
        }
        command.arg("action").args(args);
        let what = args.first().map_or_else(|| "action".into(), |arg| arg.to_string_lossy());
        let place = session.map(|session| format!(" in {session}")).unwrap_or_default();
        let output = run_with_timeout(&mut command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
            .ok_or_else(|| Error::process(format!("zellij {what} timed out{place}")))?;
        if !output.status.success() {
            return Err(Error::process(format!("zellij {what} failed{place}: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }
}

impl Zellij for RealZellij {
    fn active(&self) -> bool {
        std::env::var_os("ZELLIJ").is_some_and(|value| !value.is_empty())
    }

    fn new_tab(&self, name: &str, cwd: &Path, layout: &str, focus: bool) -> Result<Option<u64>> {
        // レイアウトのファイルは `new-tab` が読むだけなので、使い終わったら（この関数を出るとき）消える
        let layout_file = tempfile::Builder::new()
            .suffix(".kdl")
            .tempfile()
            .map_err(|error| Error::process(format!("failed to create a layout file: {error}")))?;
        std::fs::write(layout_file.path(), layout).map_err(|error| Error::io("write", layout_file.path(), error))?;
        let mut command = Command::new(&self.bin);
        command.args(["action", "new-tab"]);
        if !focus {
            command.arg("--no-focus");
        }
        // `=` でつなぎ、`-` で始まる名前を別の引数と取り違えさせない
        let mut with_value = |flag: &str, value: &Path| {
            let mut arg = OsString::from(format!("--{flag}="));
            arg.push(value);
            command.arg(arg);
        };
        with_value("name", Path::new(name));
        with_value("cwd", cwd);
        with_value("layout", layout_file.path());
        let output = run_with_timeout(&mut command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
            .ok_or_else(|| Error::process("zellij new-tab timed out"))?;
        if !output.status.success() {
            return Err(Error::process(format!("zellij new-tab failed: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).trim().parse().ok())
    }

    fn new_pane(&self, session: Option<&str>, split: Split, cwd: Option<&Path>) -> Result<()> {
        let mut args: Vec<OsString> = ["new-pane", "--direction", split.name()].map(OsString::from).to_vec();
        if let Some(cwd) = cwd {
            // `=` でつなぎ、`-` で始まるパスを別の引数と取り違えさせない。UTF-8 でないパスも、そのまま渡す
            let mut arg = OsString::from("--cwd=");
            arg.push(cwd);
            args.push(arg);
        }
        self.action_os(session, &args).map(drop)
    }

    fn set_resurrect_command(&self, session: Option<&str>, pane_id: u32, cwd: &Path, command: &str) -> Result<()> {
        // `=` でつなぎ、`-` で始まるパスを別の引数と取り違えさせない。UTF-8 でないパスも、そのまま渡す
        let mut cwd_arg = OsString::from("--cwd=");
        cwd_arg.push(cwd);
        let args: Vec<OsString> = vec![
            "set-resurrect-command".into(),
            "--pane-id".into(),
            format!("terminal_{pane_id}").into(),
            cwd_arg,
            "--".into(),
            command.into(),
        ];
        self.action_os(session, &args).map(drop)
    }

    fn clear_resurrect_command(&self, session: Option<&str>, pane_id: u32) -> Result<()> {
        let args: Vec<OsString> =
            vec!["set-resurrect-command".into(), "--pane-id".into(), format!("terminal_{pane_id}").into(), "--clear".into()];
        self.action_os(session, &args).map(drop)
    }

    fn pipe(&self, session: Option<&str>, name: &str, payload: &str) -> Result<()> {
        // hook から呼ばれるので、固まった Zellij でも Claude を待たせないよう、時間の上限を付ける。
        // 本文は `--` の後ろに置き、`-` で始まっても引数と取り違えさせない
        let mut command = Command::new(&self.bin);
        if let Some(session) = session {
            command.arg(format!("--session={session}"));
        }
        command.args(["pipe", "--name", name, "--", payload]);
        let place = session.map(|session| format!(" in {session}")).unwrap_or_default();
        let output = run_with_timeout(&mut command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
            .ok_or_else(|| Error::process(format!("zellij pipe timed out{place}")))?;
        if !output.status.success() {
            return Err(Error::process(format!("zellij pipe failed{place}: {}", String::from_utf8_lossy(&output.stderr).trim())));
        }
        Ok(())
    }

    fn sessions(&self) -> Result<Vec<SessionInfo>> {
        let mut command = Command::new(&self.bin);
        command.args(["list-sessions", "--no-formatting"]);
        let output = run_with_timeout(&mut command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
            .ok_or_else(|| Error::process("zellij list-sessions timed out"))?;
        let text = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        // セッションが 1 つもないと、Zellij はその旨を出して異常終了する
        if !output.status.success() {
            if format!("{text}{stderr}").contains("No active zellij sessions") {
                return Ok(Vec::new());
            }
            return Err(Error::process(format!("zellij list-sessions failed: {}", stderr.trim())));
        }
        Ok(parse_sessions(&text))
    }

    fn list_panes(&self, session: &str) -> Result<Vec<PaneInfo>> {
        let json = self.session_action(session, &["list-panes", "--all", "--json"])?;
        serde_json::from_str(&json).map_err(|error| Error::process(format!("failed to read the panes of {session}: {error}")))
    }

    fn dump_screen(&self, session: &str, pane_id: u32) -> Result<String> {
        self.session_action(session, &["dump-screen", "--pane-id", &format!("terminal_{pane_id}")])
    }

    fn close_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        self.session_action(session, &["close-pane", "--pane-id", &format!("terminal_{pane_id}")]).map(drop)
    }

    fn close_tab(&self, session: &str, tab_id: u64) -> Result<()> {
        self.session_action(session, &["close-tab", "--tab-id", &tab_id.to_string()]).map(drop)
    }

    fn focus_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        self.session_action(session, &["focus-pane-id", &format!("terminal_{pane_id}")]).map(drop)
    }

    fn create_session(&self, name: &str, cwd: &Path) -> Result<()> {
        // 名前は `domain::groups::validate_name` で `-` 始まりを断っているので、位置引数のまま渡せる
        let mut command = Command::new(&self.bin);
        command.args(["attach", "--create-background"]).arg(name).current_dir(cwd);
        // サーバーは作った側の環境を引き継ぐ。`claude` の目印が漏れると、そのセッションの Claude に hooks が付かなくなる
        command.env_remove(HOOKED_ENV);
        // コマンドはサーバーの起動を待たずに戻る。応えるようになるまでは `session_ready` で確かめる
        zellij_ok(command, "attach --create-background", self.timeout)
    }

    fn session_ready(&self, name: &str) -> bool {
        let listed = self.sessions().is_ok_and(|sessions| sessions.iter().any(|session| session.name == name));
        listed && self.session_action(name, &["list-tabs"]).is_ok()
    }

    fn switch_session(&self, name: &str, cwd: Option<&Path>) -> Result<()> {
        let mut command = Command::new(&self.bin);
        command.args(["action", "switch-session"]);
        if let Some(cwd) = cwd {
            let mut arg = OsString::from("--cwd=");
            arg.push(cwd);
            command.arg(arg);
        }
        command.arg("--").arg(name);
        zellij_ok(command, "action switch-session", self.timeout)
    }

    fn delete_session(&self, name: &str) -> Result<()> {
        let mut command = Command::new(&self.bin);
        command.args(["delete-session", "--force", "--"]).arg(name);
        // 作った直後は、止めたあとの削除が「見つからない」で失敗することがある。セッションが消えていれば目的は果たせている
        zellij_ok(command, "delete-session", self.timeout).or_else(|error| match self.sessions() {
            Ok(sessions) if sessions.iter().all(|session| session.name != name) => Ok(()),
            _ => Err(error),
        })
    }
}
