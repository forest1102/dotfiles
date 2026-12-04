use std::ffi::{OsStr, OsString};
use std::path::Path;
use std::process::{Command, Output};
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

/// `--<flag>=<value>` の 1 語。`=` でつなぎ、`-` で始まる値を別の引数と取り違えさせない。UTF-8 でないパスも、そのまま渡す。
fn flag_value(flag: &str, value: impl AsRef<OsStr>) -> OsString {
    let mut arg = OsString::from(format!("--{flag}="));
    arg.push(value);
    arg
}

/// エラーに添える、指したセッション（` in S`）。自分のセッションなら空。
fn place(session: Option<&str>) -> String {
    session.map(|session| format!(" in {session}")).unwrap_or_default()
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

    /// `zellij [--session=S] <args>` のコマンド。名前は `--session=` でつなぎ、`-` 始まりでも取り違えさせない。
    /// `session` が無ければ、自分のセッション（環境変数）。
    fn command(&self, session: Option<&str>, args: &[impl AsRef<OsStr>]) -> Command {
        let mut command = Command::new(&self.bin);
        if let Some(session) = session {
            command.arg(format!("--session={session}"));
        }
        command.args(args);
        command
    }

    /// `command` を時間の上限付きで実行する。終わり方は見ない。エラーには `what`（コマンドの名前）と、指したならセッションを添える。
    fn run(&self, command: &mut Command, what: &str, session: Option<&str>) -> Result<Output> {
        run_with_timeout(command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run zellij: {error}")))?
            .ok_or_else(|| Error::process(format!("zellij {what} timed out{}", place(session))))
    }

    /// `run` に加えて、失敗の終わり方もエラーにし、標準出力を返す。
    fn run_ok(&self, command: &mut Command, what: &str, session: Option<&str>) -> Result<String> {
        let output = self.run(command, what, session)?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr);
            return Err(Error::process(format!("zellij {what} failed{}: {}", place(session), stderr.trim())));
        }
        Ok(String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// `zellij [--session=S] action <args>` を実行し、標準出力を返す。
    fn action(&self, session: Option<&str>, args: &[impl AsRef<OsStr>]) -> Result<String> {
        let what = args.first().map_or_else(|| "action".into(), |arg| arg.as_ref().to_string_lossy());
        let mut command = self.command(session, &["action"]);
        command.args(args);
        self.run_ok(&mut command, &what, session)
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
        let mut command = self.command(None, &["action", "new-tab"]);
        if !focus {
            command.arg("--no-focus");
        }
        command.args([flag_value("name", name), flag_value("cwd", cwd), flag_value("layout", layout_file.path())]);
        Ok(self.run_ok(&mut command, "new-tab", None)?.trim().parse().ok())
    }

    fn new_pane(&self, session: Option<&str>, split: Split, cwd: Option<&Path>) -> Result<()> {
        let mut args: Vec<OsString> = ["new-pane", "--direction", split.name()].map(OsString::from).to_vec();
        args.extend(cwd.map(|cwd| flag_value("cwd", cwd)));
        self.action(session, &args).map(drop)
    }

    fn set_resurrect_command(&self, session: Option<&str>, pane_id: u32, cwd: &Path, command: &str) -> Result<()> {
        let args: Vec<OsString> = vec![
            "set-resurrect-command".into(),
            "--pane-id".into(),
            format!("terminal_{pane_id}").into(),
            flag_value("cwd", cwd),
            "--".into(),
            command.into(),
        ];
        self.action(session, &args).map(drop)
    }

    fn clear_resurrect_command(&self, session: Option<&str>, pane_id: u32) -> Result<()> {
        self.action(session, &["set-resurrect-command", "--pane-id", &format!("terminal_{pane_id}"), "--clear"]).map(drop)
    }

    fn pipe(&self, session: Option<&str>, name: &str, payload: &str) -> Result<()> {
        // hook から呼ばれるので、固まった Zellij でも Claude を待たせないよう、時間の上限を付ける。
        // 本文は `--` の後ろに置き、`-` で始まっても引数と取り違えさせない
        self.run_ok(&mut self.command(session, &["pipe", "--name", name, "--", payload]), "pipe", session).map(drop)
    }

    fn sessions(&self) -> Result<Vec<SessionInfo>> {
        let output = self.run(&mut self.command(None, &["list-sessions", "--no-formatting"]), "list-sessions", None)?;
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
        let json = self.action(Some(session), &["list-panes", "--all", "--json"])?;
        serde_json::from_str(&json).map_err(|error| Error::process(format!("failed to read the panes of {session}: {error}")))
    }

    fn dump_screen(&self, session: &str, pane_id: u32) -> Result<String> {
        self.action(Some(session), &["dump-screen", "--pane-id", &format!("terminal_{pane_id}")])
    }

    fn close_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        self.action(Some(session), &["close-pane", "--pane-id", &format!("terminal_{pane_id}")]).map(drop)
    }

    fn close_tab(&self, session: &str, tab_id: u64) -> Result<()> {
        self.action(Some(session), &["close-tab", "--tab-id", &tab_id.to_string()]).map(drop)
    }

    fn focus_pane(&self, session: &str, pane_id: u32) -> Result<()> {
        self.action(Some(session), &["focus-pane-id", &format!("terminal_{pane_id}")]).map(drop)
    }

    fn create_session(&self, name: &str, cwd: &Path) -> Result<()> {
        // 名前は `domain::groups::validate_name` で `-` 始まりを断っているので、位置引数のまま渡せる
        let mut command = self.command(None, &["attach", "--create-background", name]);
        command.current_dir(cwd);
        // サーバーは作った側の環境を引き継ぐ。`claude` の目印が漏れると、そのセッションの Claude に hooks が付かなくなる
        command.env_remove(HOOKED_ENV);
        // コマンドはサーバーの起動を待たずに戻る。応えるようになるまでは `session_ready` で確かめる
        self.run_ok(&mut command, "attach --create-background", None).map(drop)
    }

    fn session_ready(&self, name: &str) -> bool {
        let listed = self.sessions().is_ok_and(|sessions| sessions.iter().any(|session| session.name == name));
        listed && self.action(Some(name), &["list-tabs"]).is_ok()
    }

    fn switch_session(&self, name: &str, cwd: Option<&Path>) -> Result<()> {
        let mut command = self.command(None, &["action", "switch-session"]);
        command.args(cwd.map(|cwd| flag_value("cwd", cwd))).args(["--", name]);
        self.run_ok(&mut command, "action switch-session", None).map(drop)
    }

    fn delete_session(&self, name: &str) -> Result<()> {
        let mut command = self.command(None, &["delete-session", "--force", "--", name]);
        // 作った直後は、止めたあとの削除が「見つからない」で失敗することがある。セッションが消えていれば目的は果たせている
        self.run_ok(&mut command, "delete-session", None).map(drop).or_else(|error| match self.sessions() {
            Ok(sessions) if sessions.iter().all(|session| session.name != name) => Ok(()),
            _ => Err(error),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::ffi::OsStrExt;

    #[test]
    fn a_flag_value_is_one_word_that_keeps_bytes_that_are_not_utf8() {
        assert_eq!(flag_value("cwd", Path::new("/-x y")), OsString::from("--cwd=/-x y"));
        let dir = OsStr::from_bytes(b"/d\xff\xfe");
        assert_eq!(flag_value("cwd", dir).as_bytes(), b"--cwd=/d\xff\xfe");
    }
}
