use std::path::{Path, PathBuf};

use crate::common::contract::files::{files_contract, FilesHarness};
use crate::common::FakeFiles;

struct FakeFilesHarness(FakeFiles);

impl FilesHarness for FakeFilesHarness {
    type F = FakeFiles;
    fn files(&self) -> &FakeFiles {
        &self.0
    }
    fn root(&self) -> PathBuf {
        self.0.mkdir_p(Path::new("/t")).unwrap();
        PathBuf::from("/t")
    }
    fn symlink(&self, link: &Path, target: &Path) {
        self.0.symlink(link, target);
    }
}

#[test]
fn the_fake_files_keep_the_files_contract() {
    files_contract(|| FakeFilesHarness(FakeFiles::default()));
}
