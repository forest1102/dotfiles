use std::ffi::OsString;
use std::path::PathBuf;

use crate::core::error::Error;

#[derive(Debug, Clone)]
pub struct Invocation {
    pub dir: PathBuf,
    /// `None` のときは `CLAUDE_CONFIG_DIR` を渡さず、継承していても外す。
    pub config_dir: Option<PathBuf>,
    pub args: Vec<OsString>,
    /// pane-cwd の hooks を付けた。`claude` の中でさらに起動した `claude` に重ねて付けないよう、環境に目印を付ける。
    pub hooked: Option<String>,
}

pub trait Claude {
    fn exec(&self, invocation: &Invocation) -> Error;
}
