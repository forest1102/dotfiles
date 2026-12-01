use std::path::Path;

use crate::core::error::Result;

pub trait Editor {
    fn eval(&self, socket: &Path, expr: &str) -> Result<()>;
}
