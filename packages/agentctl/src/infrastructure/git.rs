use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::core::domain::porcelain;
use crate::core::domain::worktree::{self, Listed};
use crate::core::error::{Error, Kind, Result};
use crate::core::ports::git::{Git, Repo};

impl From<nvw::NvwError> for Error {
    fn from(error: nvw::NvwError) -> Self {
        Self::process(error.to_string())
    }
}

pub struct RealGit;

/// リポジトリの `.worktree/init.sh`（依存のインストールなど）。失敗しても worktree は残す。
fn run_init_script(main_root: &Path, worktree: &Path, branch: &str, base: &str) {
    let script = main_root.join(".worktree/init.sh");
    if !script.is_file() {
        return;
    }
    let mut command = Command::new("sh");
    command.arg(&script).current_dir(worktree).stdin(Stdio::null()).stdout(Stdio::from(std::io::stderr()));
    command.envs(nvw::init_environment(main_root, worktree, branch, base));
    match command.status() {
        Ok(status) if status.success() => {}
        Ok(status) => eprintln!("agentctl: warning: .worktree/init.sh failed with {status}"),
        Err(error) => eprintln!("agentctl: warning: failed to run .worktree/init.sh: {error}"),
    }
}

fn run(cwd: &Path, args: &[&str]) -> Result<String> {
    Ok(nvw::git_output(cwd, args)?)
}

fn succeeds(cwd: &Path, args: &[&str]) -> bool {
    nvw::git_output(cwd, args).is_ok()
}

impl Git for RealGit {
    fn repo(&self, cwd: &Path) -> Option<Repo> {
        // 今の worktree のルート、git dir、common dir の 3 行。ふつうのリポジトリでは、これ 1 回でメインのルートまで決まる
        let base = nvw::REPO_PATHS_ARGS;
        // 最初のコミットがない場所では HEAD を解決できないため、枝なしで引き直す
        let (lines, with_head) = match run(cwd, &[&base[..], &["--symbolic-full-name", "HEAD"]].concat()) {
            Ok(text) => (text, true),
            Err(_) => (run(cwd, &base).ok()?, false),
        };
        let mut lines = lines.lines();
        let toplevel = PathBuf::from(lines.next()?);
        let main_root = nvw::main_root(&toplevel, Path::new(lines.next()?), Path::new(lines.next()?))?;
        let branch = lines.next().filter(|_| with_head).and_then(|name| name.strip_prefix("refs/heads/")).map(str::to_string);
        Some(Repo { toplevel, main_root, branch })
    }

    fn commit_exists(&self, main_root: &Path, reference: &str) -> bool {
        !reference.starts_with('-') && succeeds(main_root, &["rev-parse", "--verify", "--quiet", &format!("{reference}^{{commit}}")])
    }

    fn default_ref(&self, main_root: &Path) -> Option<String> {
        let reference = run(main_root, &["symbolic-ref", "--short", "refs/remotes/origin/HEAD"]).ok()?;
        self.commit_exists(main_root, &reference).then_some(reference)
    }

    fn head(&self, cwd: &Path) -> Result<String> {
        run(cwd, &["rev-parse", "HEAD"])
    }

    fn branch_exists(&self, main_root: &Path, branch: &str) -> bool {
        succeeds(main_root, &["show-ref", "--verify", "--quiet", &format!("refs/heads/{branch}")])
    }

    fn add_worktree(&self, main_root: &Path, path: &Path, branch: &str, base: &str) -> Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|error| Error::io("create", parent, error))?;
        }
        let args = nvw::worktree_add_args(self.branch_exists(main_root, branch), path, branch, base);
        run(main_root, &args.iter().map(String::as_str).collect::<Vec<_>>()).map_err(|error| {
            if error.message.contains("already checked out") || error.message.contains("already used by worktree") {
                Error::new(Kind::Refused, error.message)
            } else {
                error
            }
        })?;
        // リモート追跡ブランチを元にすると upstream が付き、あとの push が別の枝に向かってしまう
        if succeeds(main_root, &["rev-parse", "--abbrev-ref", &format!("{branch}@{{upstream}}")]) {
            run(main_root, &["branch", "--unset-upstream", branch])?;
        }
        run_init_script(main_root, path, branch, base);
        Ok(())
    }

    fn changed_files(&self, worktree: &Path) -> Result<Vec<String>> {
        if !worktree.is_dir() {
            return Ok(Vec::new());
        }
        // `-z` ではパスに引用符もエスケープも付かず、リネームは新しいパスと古いパスの 2 レコードになる
        Ok(porcelain::parse_porcelain_z(&run(worktree, &["status", "--porcelain", "-z"])?))
    }

    fn ignored_count(&self, worktree: &Path) -> usize {
        run(worktree, &["ls-files", "--others", "--ignored", "--exclude-standard"]).map_or(0, |text| text.lines().count())
    }

    fn branch_merged(&self, main_root: &Path, branch: &str) -> Option<bool> {
        self.branch_exists(main_root, branch).then(|| succeeds(main_root, &["merge-base", "--is-ancestor", branch, "HEAD"]))
    }

    fn remove_worktree(&self, main_root: &Path, path: &Path, force: bool) -> Result<()> {
        // ディレクトリが既に無いときは、その worktree の登録だけを消す（全体の prune はしない）
        let force = force || !path.exists();
        let path = path.to_string_lossy();
        let mut args = vec!["worktree", "remove"];
        if force {
            args.push("--force");
        }
        args.push(&path);
        run(main_root, &args).map(drop)
    }

    fn delete_branch(&self, main_root: &Path, branch: &str, force: bool) -> Result<bool> {
        if run(main_root, &["branch", "--show-current"]).is_ok_and(|current| current == branch) || !self.branch_exists(main_root, branch) {
            return Ok(false);
        }
        run(main_root, &["branch", if force { "-D" } else { "-d" }, branch])?;
        Ok(true)
    }

    fn worktrees(&self, main_root: &Path) -> Result<Vec<Listed>> {
        run(main_root, &["worktree", "list", "--porcelain"]).map(|text| worktree::parse_list(&text))
    }
}
