use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Once;

use tempfile::TempDir;

use super::{p, AGENTS_WASM, WORKSPACES_WASM};

/// Unix ソケットのパスは 104 バイトまでなので、ソケットを置くディレクトリは `/tmp` の下に作る
/// （macOS の一時ディレクトリは、それだけで 50 バイト近い）。`/tmp` に書けなければ一時ディレクトリに作る。
pub struct ShortDir(TempDir);

impl ShortDir {
    pub fn new() -> Self {
        let dir = tempfile::Builder::new().prefix("ac").tempdir_in("/tmp").or_else(|_| tempfile::tempdir());
        Self(dir.expect("temporary directory"))
    }

    pub fn path(&self) -> &Path {
        self.0.path()
    }
}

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
    pub fn with_origin(self) -> Self {
        let bare = self.path.with_extension("origin.git");
        fs::create_dir_all(&bare).unwrap();
        git(&bare, &["init", "--bare", "-b", "main"]);
        git(&self.path, &["remote", "add", "origin", p(&bare)]);
        git(&self.path, &["push", "origin", "main"]);
        git(&self.path, &["remote", "set-head", "origin", "main"]);
        self
    }

    pub fn worktree(&self, branch: &str) -> PathBuf {
        let path = self.path.join(".claude/worktrees").join(branch.replace('/', "-"));
        git(&self.path, &["worktree", "add", "-b", branch, p(&path)]);
        path.canonicalize().unwrap()
    }

    pub fn commit(&self, message: &str) {
        commit_in(&self.path, message);
    }
}

pub struct RealWorld {
    _dir: TempDir,
    pub root: PathBuf,
    pub home: PathBuf,
    pub config_file: PathBuf,
    sockets: ShortDir,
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
        Self { config_file: root.join("config.toml"), sockets: ShortDir::new(), home, root, _dir: dir }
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
            .env("XDG_RUNTIME_DIR", self.sockets.path())
            .env("XDG_CONFIG_HOME", self.root.join("xdg-config"))
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("AGENTCTL_CONFIG", &self.config_file)
            .env("AGENTCTL_WORKSPACES_WASM", WORKSPACES_WASM)
            .env("AGENTCTL_AGENTS_WASM", AGENTS_WASM)
            .env(
                "AGENTCTL_ZELLIJ_BIN",
                self.script(
                    "zellij",
                    "case \"$1\" in list-sessions) echo 'No active zellij sessions found.' >&2; exit 1;; action) echo 7;; esac",
                ),
            )
            .env("ZELLIJ", "0");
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
