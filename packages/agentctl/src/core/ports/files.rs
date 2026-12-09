use std::path::{Path, PathBuf};

use crate::core::error::Result;

pub trait Files {
    fn read(&self, path: &Path) -> Result<Option<String>>;
    /// 親のディレクトリを作り、一時ファイルに書いてから置き換える（途中の内容は、ほかから読めない）。
    fn write(&self, path: &Path, text: &str) -> Result<()>;
    /// 実体のパス（シンボリックリンクをたどる）。無ければエラー。
    fn resolve(&self, path: &Path) -> Result<PathBuf>;
    /// 今のディレクトリを基準にした絶対パス。無くてもよく、シンボリックリンクはたどらない。
    fn absolute(&self, path: &Path) -> Result<PathBuf>;
    fn is_dir(&self, path: &Path) -> bool;
}
