use std::ffi::OsString;
use std::path::PathBuf;

use crate::core::error::Error;

#[derive(Debug, Clone)]
pub struct Invocation {
    pub dir: PathBuf,
    /// `None` のときは `CLAUDE_CONFIG_DIR` を渡さず、継承していても外す。
    pub config_dir: Option<PathBuf>,
    pub args: Vec<OsString>,
}

pub trait Claude {
    fn exec(&self, invocation: &Invocation) -> Error;
}
