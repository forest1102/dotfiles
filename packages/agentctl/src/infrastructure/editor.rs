use std::ffi::OsString;
use std::path::Path;
use std::process::Command;

use crate::core::error::{Error, Result};
use crate::core::ports::editor::Editor;

pub struct RealEditor {
    pub bin: OsString,
}

impl Editor for RealEditor {
    fn eval(&self, socket: &Path, expr: &str) -> Result<()> {
        let output = Command::new(&self.bin)
            .arg("--server")
            .arg(socket)
            .args(["--remote-expr", expr])
            .output()
            .map_err(|error| Error::process(format!("failed to run nvim: {error}")))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(Error::process(format!("nvim failed: {}", String::from_utf8_lossy(&output.stderr).trim())))
        }
    }
}
