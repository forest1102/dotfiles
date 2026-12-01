use std::ffi::OsString;
use std::os::unix::process::CommandExt;
use std::process::Command;

use crate::core::error::Error;
use crate::core::ports::claude::{Claude, Invocation};

pub struct RealClaude {
    pub bin: OsString,
}

impl Claude for RealClaude {
    fn exec(&self, invocation: &Invocation) -> Error {
        let mut command = Command::new(&self.bin);
        // ペインの前面のプロセスの名前（Zellij の `pane_command`）で Claude を見つけるので、実行ファイルのパスや
        // ラッパーの名前が何であっても、argv[0] は `claude` にする
        command.arg0("claude").args(&invocation.args).current_dir(&invocation.dir);
        match &invocation.config_dir {
            // 設定すると Keychain の項目名とグローバル設定の場所が変わるため、既定のアカウントでは外す
            Some(dir) => command.env("CLAUDE_CONFIG_DIR", dir),
            None => command.env_remove("CLAUDE_CONFIG_DIR"),
        };
        Error::process(format!("failed to exec claude: {}", command.exec()))
    }
}
