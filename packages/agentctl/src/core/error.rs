use std::fmt;
use std::path::Path;

use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    NotFound,
    /// 現在のグループや Nix 管理の項目など、断る決まりのもの。
    Refused,
    Dirty,
    Unmerged,
    NotInZellij,
    /// 入力や設定が正しくない、リポジトリでない、など。
    Invalid,
    Io,
}

/// `--json` のときは `{"error": {kind, message, files?}}` として標準出力に出す。
#[derive(Debug, Clone, Serialize)]
pub struct Error {
    pub kind: Kind,
    pub message: String,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
}

impl Error {
    pub fn new(kind: Kind, message: impl Into<String>) -> Self {
        Self { kind, message: message.into(), files: Vec::new() }
    }

    pub fn invalid(message: impl Into<String>) -> Self {
        Self::new(Kind::Invalid, message)
    }

    pub fn process(message: impl Into<String>) -> Self {
        Self::new(Kind::Io, message)
    }

    pub fn io(action: &str, path: &Path, error: std::io::Error) -> Self {
        Self::process(format!("failed to {action} {}: {error}", path.display()))
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
