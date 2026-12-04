use std::path::{Path, PathBuf};

use agentctl::core::error::Kind;
use agentctl::core::ports::files::Files;

pub trait FilesHarness {
    type F: Files;
    fn files(&self) -> &Self::F;
    fn root(&self) -> PathBuf;
    fn symlink(&self, link: &Path, target: &Path);
}

pub fn files_contract<H: FilesHarness>(make: impl Fn() -> H) {
    let h = make();
    let (files, root) = (h.files(), h.root());

    let file = root.join("a/b/c.toml");
    assert_eq!(files.read(&file).unwrap(), None);
    files.write(&file, "x = 1\n").unwrap();
    assert_eq!(files.read(&file).unwrap().as_deref(), Some("x = 1\n"));
    files.write(&file, "y = 2\n").unwrap();
    assert_eq!(files.read(&file).unwrap().as_deref(), Some("y = 2\n"));
    assert!(files.is_dir(&root.join("a/b")) && !files.is_dir(&file));
    assert!(files.exists(&file) && files.exists(&root.join("a")) && !files.exists(&root.join("nope")));

    assert!(files.read(&root.join("a")).is_err());
    assert!(files.write(&root.join("a"), "x").is_err());
    assert!(files.write(&file.join("d"), "x").is_err());
    assert_eq!(files.read(&file).unwrap().as_deref(), Some("y = 2\n"), "a failed write leaves the content");

    assert_eq!(files.resolve(&root.join("a")).unwrap(), root.join("a"));
    assert_eq!(files.resolve(&file).unwrap(), file);
    assert!(files.resolve(&root.join("nope")).is_err());
    // 無いパスも、そのまま絶対パスにする
    assert_eq!(files.absolute(&root.join("nope/x")).unwrap(), root.join("nope/x"));
    let relative = files.absolute(Path::new("nope/x")).unwrap();
    assert!(relative.is_absolute() && relative.ends_with("nope/x"), "{}", relative.display());

    let target = root.join("a");
    let link = root.join("link");
    h.symlink(&link, &target);
    assert_eq!(files.resolve(&link).unwrap(), target);
    assert_eq!(files.resolve(&link.join("b")).unwrap(), target.join("b"));
    assert_eq!(files.resolve(&root.join("a/../a/b")).unwrap(), target.join("b"));
    assert!(files.is_dir(&link));

    files.remove_file(&file);
    files.remove_file(&file);
    assert!(!files.exists(&file));
    files.remove_file(&root.join("a"));
    assert!(files.is_dir(&root.join("a")));

    let private = root.join("x/y/private");
    files.private_dir(&private, &root).unwrap();
    files.private_dir(&private, &root).unwrap();
    assert!(files.is_dir(&private));
    files.write(&root.join("blocker"), "x").unwrap();
    assert_eq!(files.private_dir(&root.join("blocker/s"), &root).unwrap_err().kind, Kind::Io);
}
