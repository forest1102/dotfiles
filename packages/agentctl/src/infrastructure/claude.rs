use std::ffi::{OsStr, OsString};
use std::os::unix::process::CommandExt;
use std::process::Command;

use crate::core::domain::pane_cwd::HOOKED_ENV;
use crate::core::error::Error;
use crate::core::ports::claude::{Claude, Invocation};

pub struct RealClaude {
    pub bin: OsString,
}

/// `claude` の起動（exec でも、子として動かすのでも同じ）。
pub fn claude_command(bin: &OsStr, invocation: &Invocation) -> Command {
    let mut command = Command::new(bin);
    // ペインの前面のプロセスの名前（Zellij の `pane_command`）で Claude を見つけるので、実行ファイルのパスや
    // ラッパーの名前が何であっても、argv[0] は `claude` にする
    command.arg0("claude").args(&invocation.args).current_dir(&invocation.dir);
    if let Some(mark) = &invocation.hooked {
        command.env(HOOKED_ENV, mark);
    }
    match &invocation.config_dir {
        // 設定すると Keychain の項目名とグローバル設定の場所が変わるため、既定のアカウントでは外す
        Some(dir) => command.env("CLAUDE_CONFIG_DIR", dir),
        None => command.env_remove("CLAUDE_CONFIG_DIR"),
    };
    command
}

impl Claude for RealClaude {
    fn exec(&self, invocation: &Invocation) -> Error {
        Error::process(format!("failed to exec claude: {}", claude_command(&self.bin, invocation).exec()))
    }
}
