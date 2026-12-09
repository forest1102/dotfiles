use std::path::{Path, PathBuf};

use crate::core::ports::git::{Git, Repo};

pub struct RealGit;

impl Git for RealGit {
    fn repo(&self, cwd: &Path) -> Option<Repo> {
        // 今の worktree のルート、git dir、common dir の 3 行。ふつうのリポジトリでは、これ 1 回でメインのルートまで決まる
        let base = nvw::REPO_PATHS_ARGS;
        // 最初のコミットがない場所では HEAD を解決できないため、枝なしで引き直す
        let (lines, with_head) = match nvw::git_output(cwd, [&base[..], &["--symbolic-full-name", "HEAD"]].concat()) {
            Ok(text) => (text, true),
            Err(_) => (nvw::git_output(cwd, base).ok()?, false),
        };
        let mut lines = lines.lines();
        let toplevel = PathBuf::from(lines.next()?);
        let main_root = nvw::main_root(&toplevel, Path::new(lines.next()?), Path::new(lines.next()?))?;
        let branch = lines.next().filter(|_| with_head).and_then(|name| name.strip_prefix("refs/heads/")).map(str::to_string);
        Some(Repo { toplevel, main_root, branch })
    }
}
