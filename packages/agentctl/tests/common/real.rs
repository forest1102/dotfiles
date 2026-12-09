use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use tempfile::TempDir;

use super::p;

pub fn write(path: &Path, content: &str) {
    fs::create_dir_all(path.parent().expect("a parent directory")).unwrap();
    fs::write(path, content).unwrap();
}

pub fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git").args(args).current_dir(dir).output().expect("git runs");
    assert!(output.status.success(), "git {args:?}: {}", String::from_utf8_lossy(&output.stderr));
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

pub fn commit_in(dir: &Path, message: &str) {
    git(dir, &["-c", "user.name=t", "-c", "user.email=t@t", "-c", "commit.gpgsign=false", "commit", "--allow-empty", "-m", message]);
}

pub struct RealRepo {
    pub path: PathBuf,
}

impl RealRepo {
    /// リポジトリの外に worktree を作る。
    pub fn worktree_outside(&self, name: &str) -> PathBuf {
        let path = self.path.with_file_name(format!("{name}-trees")).join(name);
        git(&self.path, &["worktree", "add", "-b", name, p(&path)]);
        path.canonicalize().unwrap()
    }
}

pub struct RealWorld {
    _dir: TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    pub config_file: PathBuf,
}

static ISOLATE_GIT: Once = Once::new();

impl RealWorld {
    pub fn new() -> Self {
        // 利用者の ~/.gitconfig（除外の設定など）が結果を変えないようにする。最初のテストが、ほかのテストの git より先に 1 度だけ設定する
        ISOLATE_GIT.call_once(|| {
            std::env::set_var("GIT_CONFIG_GLOBAL", "/dev/null");
            std::env::set_var("GIT_CONFIG_NOSYSTEM", "1");
            // git のフックの中などで動かしても、別のリポジトリを指さないようにする
            for var in
                ["GIT_DIR", "GIT_WORK_TREE", "GIT_INDEX_FILE", "GIT_COMMON_DIR", "GIT_OBJECT_DIRECTORY", "GIT_NAMESPACE", "GIT_PREFIX"]
            {
                std::env::remove_var(var);
            }
        });
        let dir = TempDir::new().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let home = root.join("home");
        fs::create_dir_all(&home).unwrap();
        Self { config_file: root.join("config.toml"), home, root, _dir: dir }
    }

    pub fn repo(&self, name: &str) -> RealRepo {
        let path = self.root.join(name);
        fs::create_dir_all(&path).unwrap();
        git(&path, &["init", "-b", "main"]);
        write(&path.join("README.md"), "hello\n");
        git(&path, &["add", "README.md"]);
        commit_in(&path, "initial");
        RealRepo { path }
    }

    pub fn config(&self, toml: &str) {
        write(&self.config_file, toml);
    }

    pub fn binary(&self, args: &[&str]) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_agentctl"));
        command
            .args(args)
            .env_clear()
            .env("PATH", std::env::var_os("PATH").unwrap_or_default())
            .env("HOME", &self.home)
            .env("TMPDIR", std::env::temp_dir())
            .env("XDG_CONFIG_HOME", self.root.join("xdg-config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENTCTL_CONFIG", &self.config_file);

        command
    }

    pub fn script(&self, name: &str, body: &str) -> PathBuf {
        script_in(&self.root, name, body)
    }
}

pub fn script_in(dir: &Path, name: &str, body: &str) -> PathBuf {
    let path = dir.join(name);
    write(&path, &format!("#!/bin/sh\n{body}\n"));
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
    path
}
