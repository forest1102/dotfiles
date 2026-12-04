//! Claude が今いるディレクトリ（EnterWorktree などで移った先）の記録。Zellij のセッションとペインごとに 1 ファイル。
//! Claude Code の hooks が書き、`new-pane` が読む。

use std::ffi::OsString;
use std::path::{Path, PathBuf};

use anodized::spec;
use serde::Serialize;
use serde_json::{json, Value};

use super::shell::shell_word;

/// 記録のファイル。セッション名はパスの 1 要素にしかならない名前だけ受ける（外に出さない）。ペイン ID は数字だけ。
pub fn record_path(state_dir: &Path, session: &str, pane: &str) -> Option<PathBuf> {
    let safe_session = !session.is_empty() && session != "." && session != ".." && !session.contains(['/', '\\', '\0']);
    let safe_pane = !pane.is_empty() && pane.len() <= 10 && pane.bytes().all(|byte| byte.is_ascii_digit());
    (safe_session && safe_pane).then(|| state_dir.join("panes").join(session).join(pane))
}

/// 目印の値。セッションとペインの組（環境変数 `HOOKED_ENV` に入れる）。
pub fn mark(session: &str, pane: &str) -> String {
    format!("{session}/{pane}")
}

/// hook の入力（標準入力の JSON）から読むもの。JSON として読めなければ、どちらも無い。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HookInput {
    /// 今いるディレクトリ。`CwdChanged` は `new_cwd`（移った先）を優先し、無ければ `cwd`。絶対パスだけ受ける。
    pub cwd: Option<PathBuf>,
    /// `session_id`（空は無いのと同じ）。
    pub session_id: Option<String>,
}

impl HookInput {
    pub fn parse(stdin: &str) -> Self {
        let Ok(value) = serde_json::from_str::<Value>(stdin) else { return Self::default() };
        let absolute = |key: &str| {
            let cwd = PathBuf::from(value.get(key)?.as_str()?);
            (cwd.is_absolute() && !cwd.as_os_str().as_encoded_bytes().contains(&0)).then_some(cwd)
        };
        Self {
            cwd: absolute("new_cwd").or_else(|| absolute("cwd")),
            session_id: value.get("session_id").and_then(Value::as_str).filter(|id| !id.is_empty()).map(str::to_string),
        }
    }
}

/// `claude` の環境に付ける目印。ある環境で起動した `claude`（外側の Claude の Bash ツールの中など）には、hooks を重ねて付けない。
pub const HOOKED_ENV: &str = "AGENTCTL_PANE_CWD_HOOKED";

/// ペインの記録（JSON）。`session_id` は、記録した Claude のセッション（ほかのセッションの終わりで消さないため）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub cwd: PathBuf,
    pub session_id: Option<String>,
}

impl Record {
    pub fn to_text(&self) -> String {
        let mut value = json!({ "cwd": self.cwd });
        if let Some(id) = &self.session_id {
            value["session_id"] = json!(id);
        }
        value.to_string()
    }

    /// hook の入力と同じ形で読む（`session_id` の空は無いのと同じ）。
    pub fn parse(text: &str) -> Option<Self> {
        let HookInput { cwd, session_id } = HookInput::parse(text);
        Some(Self { cwd: cwd?, session_id })
    }
}

/// サイドバー（`zellij-workspaces`）に、ペインの Claude が今いるディレクトリを知らせる pipe の名前。
pub const SIDEBAR_PIPE: &str = "workspaces-cwd";

/// `SIDEBAR_PIPE` の本文。キーは `pane`, `cwd` の順。`cwd` が無いのは、Claude がそのペインを去った（知らせた値の取り消し）。
/// パスは UTF-8 であること（JSON の文字列にできないパスは、呼ぶ側で送らない。`null` にすると取り消しの意味になってしまう）。
#[spec(
    requires: cwd.is_none_or(|cwd| cwd.to_str().is_some()),
)]
pub fn sidebar_payload(pane: u32, cwd: Option<&Path>) -> String {
    #[derive(Serialize)]
    struct Payload<'a> {
        pane: u32,
        cwd: Option<&'a str>,
    }
    serde_json::to_string(&Payload { pane, cwd: cwd.and_then(Path::to_str) }).unwrap_or_default()
}

/// `claude --settings` に足す JSON。cwd が変わりうる場面で記録し、セッションの終わりで消す。
/// イベント名・入力の形は https://code.claude.com/docs/en/hooks のとおり。ユーザーの hooks とは併合される。
pub fn hook_settings(self_cmd: &str) -> String {
    let run = |sub: &str| json!([{ "type": "command", "command": format!("{} pane-cwd {sub}", shell_word(self_cmd)) }]);
    let record = || json!([{ "hooks": run("record") }]);
    json!({
        "hooks": {
            "SessionStart": record(),
            "CwdChanged": record(),
            "PostToolUse": [{ "matcher": "EnterWorktree|ExitWorktree", "hooks": run("record") }],
            "SessionEnd": [{ "hooks": run("forget") }],
        }
    })
    .to_string()
}

/// 利用者が自分で `--settings` を渡しているか（重ねて渡したときの扱いは確かめられていないので、そのときは足さない）。
pub fn has_settings_flag(args: &[OsString]) -> bool {
    args.iter().any(|arg| {
        let bytes = arg.as_encoded_bytes();
        bytes == b"--settings" || bytes.starts_with(b"--settings=")
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_record_lives_under_the_state_dir_per_session_and_pane() {
        assert_eq!(record_path(Path::new("/s"), "main", "12"), Some(PathBuf::from("/s/panes/main/12")));
        assert_eq!(record_path(Path::new("/s"), "-odd name", "0"), Some(PathBuf::from("/s/panes/-odd name/0")));
    }

    #[test]
    fn a_session_or_pane_that_could_leave_the_directory_has_no_record() {
        for session in ["", ".", "..", "a/b", "../x", "/abs", "a\\b", "a\0b"] {
            assert_eq!(record_path(Path::new("/s"), session, "1"), None, "{session:?}");
        }
        for pane in ["", "x", "-1", "1/2", "..", "1.0", "12345678901"] {
            assert_eq!(record_path(Path::new("/s"), "main", pane), None, "{pane:?}");
        }
    }

    #[test]
    fn the_cwd_is_read_from_the_hook_input_and_only_when_absolute() {
        let input = r#"{"session_id":"a","cwd":"/w/feat","hook_event_name":"SessionStart","source":"startup"}"#;
        assert_eq!(HookInput::parse(input).cwd, Some(PathBuf::from("/w/feat")));
        for bad in ["", "nonsense", "{}", r#"{"cwd":3}"#, r#"{"cwd":""}"#, r#"{"cwd":"rel/dir"}"#, r#"{"cwd":"/a\u0000b"}"#, "[]"] {
            assert_eq!(HookInput::parse(bad).cwd, None, "{bad:?}");
        }
    }

    /// hooks の形を固定する（イベント名と matcher は Claude Code の仕様）。
    #[test]
    fn the_hook_settings_record_on_start_directory_change_and_worktree_tools_and_forget_at_the_end() {
        let settings: Value = serde_json::from_str(&hook_settings("agentctl")).unwrap();
        let command = |event: &str| settings["hooks"][event][0]["hooks"][0].clone();
        assert_eq!(command("SessionStart"), json!({"type": "command", "command": "agentctl pane-cwd record"}));
        assert_eq!(command("CwdChanged"), json!({"type": "command", "command": "agentctl pane-cwd record"}));
        assert_eq!(command("PostToolUse"), json!({"type": "command", "command": "agentctl pane-cwd record"}));
        assert_eq!(settings["hooks"]["PostToolUse"][0]["matcher"], "EnterWorktree|ExitWorktree");
        assert_eq!(command("SessionEnd"), json!({"type": "command", "command": "agentctl pane-cwd forget"}));
        assert_eq!(settings["hooks"].as_object().unwrap().len(), 4);
        assert!(settings["hooks"]["SessionStart"][0].get("matcher").is_none());
    }

    #[test]
    fn the_program_in_a_hook_command_is_one_shell_word() {
        let settings: Value = serde_json::from_str(&hook_settings("/nix/store/x-agentctl/bin/agentctl")).unwrap();
        assert_eq!(settings["hooks"]["SessionEnd"][0]["hooks"][0]["command"], "/nix/store/x-agentctl/bin/agentctl pane-cwd forget");
        let settings: Value = serde_json::from_str(&hook_settings("/my dir/it's")).unwrap();
        assert_eq!(settings["hooks"]["SessionEnd"][0]["hooks"][0]["command"], "'/my dir/it'\\''s' pane-cwd forget");
    }

    #[test]
    fn a_record_is_json_with_the_cwd_and_the_session_id() {
        let record = Record { cwd: "/w/feat".into(), session_id: Some("abc".into()) };
        assert_eq!(Record::parse(&record.to_text()), Some(record));
        let bare = Record { cwd: "/w/feat".into(), session_id: None };
        assert_eq!(Record::parse(&bare.to_text()), Some(bare.clone()));
        assert_eq!(Record::parse(r#"{"cwd":"/w/feat","session_id":""}"#), Some(bare.clone()));
        for bad in ["", "/w/feat", "rel/dir", "{", r#"{"session_id":"a"}"#, r#"{"cwd":"rel"}"#] {
            assert_eq!(Record::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn the_new_directory_of_a_directory_change_wins_over_cwd() {
        let change = r#"{"hook_event_name":"CwdChanged","cwd":"/w/a/src","old_cwd":"/w/a","new_cwd":"/w/a/src"}"#;
        assert_eq!(HookInput::parse(change).cwd, Some(PathBuf::from("/w/a/src")));
        assert_eq!(HookInput::parse(r#"{"cwd":"/w/old","new_cwd":"/w/new"}"#).cwd, Some(PathBuf::from("/w/new")));
        for unusable in [r#"{"cwd":"/w/old","new_cwd":"rel"}"#, r#"{"cwd":"/w/old","new_cwd":3}"#, r#"{"cwd":"/w/old","new_cwd":""}"#] {
            assert_eq!(HookInput::parse(unusable).cwd, Some(PathBuf::from("/w/old")), "{unusable}");
        }
    }

    #[test]
    fn the_session_id_of_a_hook_input_is_read_when_present() {
        assert_eq!(HookInput::parse(r#"{"session_id":"abc","cwd":"/w"}"#).session_id.as_deref(), Some("abc"));
        for bad in ["", "nonsense", "{}", r#"{"session_id":3}"#, r#"{"session_id":""}"#] {
            assert_eq!(HookInput::parse(bad).session_id, None, "{bad:?}");
        }
    }

    #[test]
    fn the_sidebar_is_told_the_pane_and_its_directory_or_null_when_claude_left() {
        assert_eq!(SIDEBAR_PIPE, "workspaces-cwd");
        assert_eq!(sidebar_payload(12, Some(Path::new("/w/feat"))), r#"{"pane":12,"cwd":"/w/feat"}"#);
        assert_eq!(sidebar_payload(12, None), r#"{"pane":12,"cwd":null}"#);
        assert_eq!(sidebar_payload(0, Some(Path::new(r#"/w/a "b""#))), r#"{"pane":0,"cwd":"/w/a \"b\""}"#);
    }

    #[test]
    fn a_settings_flag_in_either_form_is_recognised() {
        let args = |list: &[&str]| list.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(has_settings_flag(&args(&["--settings", "x.json"])));
        assert!(has_settings_flag(&args(&["-p", "--settings={}"])));
        assert!(!has_settings_flag(&args(&["--setting", "--settings-x", "-p", "--model", "x"])));
        assert!(!has_settings_flag(&[]));
    }
}
