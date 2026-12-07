use std::ffi::OsString;
use std::path::Path;
use std::process::Command;
use std::time::Duration;

use super::process::run_with_timeout;
use crate::core::error::{Error, Result};
use crate::core::ports::editor::Editor;

/// 応えない Neovim で止まらないよう、1 回の呼び出しに付ける既定の上限。
const EVAL_TIMEOUT: Duration = Duration::from_secs(5);

pub struct RealEditor {
    pub bin: OsString,
    /// 1 回の呼び出しの上限。
    pub timeout: Duration,
}

impl RealEditor {
    /// 上限は既定の 5 秒。
    pub fn new(bin: impl Into<OsString>) -> Self {
        Self { bin: bin.into(), timeout: EVAL_TIMEOUT }
    }
}

impl Editor for RealEditor {
    fn eval(&self, socket: &Path, expr: &str) -> Result<()> {
        let mut command = Command::new(&self.bin);
        command.arg("--server").arg(socket).args(["--remote-expr", expr]);
        let output = run_with_timeout(&mut command, self.timeout)
            .map_err(|error| Error::process(format!("failed to run nvim: {error}")))?
            .ok_or_else(|| Error::process("nvim --remote-expr timed out"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(Error::process(format!("nvim failed: {}", String::from_utf8_lossy(&output.stderr).trim())))
        }
    }
}
