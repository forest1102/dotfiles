use std::fs;
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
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

    fn exists(&self, path: &Path) -> bool {
        path.exists()
    }

    fn remove_file(&self, path: &Path) {
        let _ = fs::remove_file(path);
    }

    fn private_dir(&self, dir: &Path, like: &Path) -> Result<()> {
        fs::DirBuilder::new().recursive(true).mode(0o700).create(dir).map_err(|error| Error::io("create", dir, error))?;
        let owner = |path: &Path| fs::metadata(path).map(|meta| meta.uid()).map_err(|error| Error::io("inspect", path, error));
        if owner(dir)? != owner(like)? {
            return Err(Error::invalid(format!("{} is not owned by you; refusing to put Neovim sockets in it", dir.display())));
        }
        fs::set_permissions(dir, fs::Permissions::from_mode(0o700)).map_err(|error| Error::io("protect", dir, error))
    }
}
