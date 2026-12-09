use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use crate::core::error::{Error, Result};
use crate::core::ports::files::Files;

pub struct RealFiles;

impl Files for RealFiles {
    fn read(&self, path: &Path) -> Result<Option<String>> {
        match fs::read_to_string(path) {
            Ok(text) => Ok(Some(text)),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(Error::io("read", path, error)),
        }
    }

    fn write(&self, path: &Path, text: &str) -> Result<()> {
        let dir = path.parent().unwrap_or(Path::new("."));
        fs::create_dir_all(dir).map_err(|error| Error::io("create", dir, error))?;
        let mut temp = tempfile::NamedTempFile::new_in(dir).map_err(|error| Error::io("write", path, error))?;
        temp.write_all(text.as_bytes()).map_err(|error| Error::io("write", path, error))?;
        temp.persist(path).map_err(|error| Error::io("replace", path, error.error))?;
        Ok(())
    }

    fn resolve(&self, path: &Path) -> Result<PathBuf> {
        fs::canonicalize(path).map_err(|error| Error::io("resolve", path, error))
    }

    fn absolute(&self, path: &Path) -> Result<PathBuf> {
        std::path::absolute(path).map_err(|error| Error::io("resolve", path, error))
    }

    fn is_dir(&self, path: &Path) -> bool {
        path.is_dir()
    }
}
