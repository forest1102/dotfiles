use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

use agentctl::core::ports::files::Files;
use agentctl::infrastructure::RealFiles;

use crate::common::contract::files::{files_contract, FilesHarness};
use crate::common::real::RealWorld;

struct RealFilesHarness(RealWorld);

impl FilesHarness for RealFilesHarness {
    type F = RealFiles;
    fn files(&self) -> &RealFiles {
        &RealFiles
    }
    fn root(&self) -> PathBuf {
        self.0.root.clone()
    }
    fn symlink(&self, link: &std::path::Path, target: &std::path::Path) {
        std::os::unix::fs::symlink(target, link).unwrap();
    }
}

#[test]
fn the_real_files_keep_the_files_contract() {
    files_contract(|| RealFilesHarness(RealWorld::new()));
}

#[test]
fn a_private_directory_is_only_for_its_owner() {
    let world = RealWorld::new();
    let dir = world.root.join("sockets/agentctl");

    RealFiles.private_dir(&dir, &world.home).unwrap();

    assert_eq!(std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777, 0o700);
}

#[test]
fn a_written_file_replaces_the_old_one_whole_and_leaves_no_temporary_file() {
    let world = RealWorld::new();
    let file = world.root.join("data/projects.toml");
    RealFiles.write(&file, "old\n").unwrap();

    RealFiles.write(&file, "new\n").unwrap();

    assert_eq!(std::fs::read_to_string(&file).unwrap(), "new\n");
    assert_eq!(std::fs::read_dir(file.parent().unwrap()).unwrap().count(), 1);
}
