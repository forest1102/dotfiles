use std::path::Path;
use std::process::Command;

use nvw::ensure_worktree;
use tempfile::TempDir;

fn run_git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("git should run");

    assert!(
        output.status.success(),
        "git {:?} failed\nstdout:\n{}\nstderr:\n{}",
        args,
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn init_repo() -> TempDir {
    let temp = TempDir::new().expect("tempdir should be created");
    run_git(temp.path(), &["init"]);
    run_git(
        temp.path(),
        &["config", "user.email", "nvw@example.invalid"],
    );
    run_git(temp.path(), &["config", "user.name", "nvw"]);
    std::fs::write(temp.path().join("README.md"), "hello\n").expect("readme should be written");
    run_git(temp.path(), &["add", "README.md"]);
    run_git(temp.path(), &["commit", "-m", "initial"]);
    temp
}

#[test]
fn creates_new_branch_worktree_and_returns_path() {
    let repo = init_repo();
    let repo_path = repo
        .path()
        .canonicalize()
        .expect("repo path should resolve");

    let path = ensure_worktree(repo.path(), "feature/example", "HEAD")
        .expect("worktree should be created");

    assert_eq!(path, repo_path.join(".worktree").join("feature-example"));
    assert!(path.is_dir());
    run_git(
        repo.path(),
        &[
            "show-ref",
            "--verify",
            "--quiet",
            "refs/heads/feature/example",
        ],
    );
}

#[test]
fn reuses_existing_worktree_without_rerunning_init_script() {
    let repo = init_repo();
    let worktree_dir = repo.path().join(".worktree");
    std::fs::create_dir_all(&worktree_dir).expect("worktree dir should be created");
    std::fs::write(
        worktree_dir.join("init.sh"),
        "printf x >> \"$WORKTREE_MAIN_ROOT/.worktree/init-count\"\n",
    )
    .expect("init script should be written");

    let first = ensure_worktree(repo.path(), "feature/reuse", "HEAD")
        .expect("first ensure should create worktree");
    let second = ensure_worktree(repo.path(), "feature/reuse", "HEAD")
        .expect("second ensure should reuse worktree");

    assert_eq!(first, second);
    assert_eq!(
        std::fs::read_to_string(worktree_dir.join("init-count")).expect("init count should exist"),
        "x"
    );
}

/// 署名などの利用者の設定に左右されない git。ローカルのパスからの submodule も許す。
fn isolated_git(dir: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=nvw",
            "-c",
            "user.email=nvw@example.invalid",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "protocol.file.allow=always",
        ])
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn creates_the_worktree_under_the_submodule_not_under_the_superprojects_git_dir() {
    let temp = TempDir::new().expect("tempdir should be created");
    let root = temp.path().canonicalize().unwrap();
    for name in ["sub", "super"] {
        std::fs::create_dir(root.join(name)).unwrap();
        isolated_git(&root.join(name), &["init", "-b", "main"]);
        isolated_git(
            &root.join(name),
            &["commit", "--allow-empty", "-m", "initial"],
        );
    }
    isolated_git(
        &root.join("super"),
        &["submodule", "add", root.join("sub").to_str().unwrap(), "s"],
    );
    let submodule = root.join("super/s");

    let path =
        ensure_worktree(&submodule, "feature/x", "HEAD").expect("worktree should be created");

    assert_eq!(path, submodule.join(".worktree/feature-x"));
    assert!(path.join(".git").exists());
}

#[test]
fn refuses_a_linked_worktree_of_a_repository_with_a_separate_git_dir() {
    let temp = TempDir::new().expect("tempdir should be created");
    let root = temp.path().canonicalize().unwrap();
    isolated_git(
        &root,
        &[
            "init",
            "-b",
            "main",
            "--separate-git-dir",
            root.join("store.git").to_str().unwrap(),
            "sep",
        ],
    );
    isolated_git(
        &root.join("sep"),
        &["commit", "--allow-empty", "-m", "initial"],
    );
    isolated_git(
        &root.join("sep"),
        &[
            "worktree",
            "add",
            "-b",
            "w",
            root.join("sepwt").to_str().unwrap(),
        ],
    );

    // メインの中からは、メインの下に作れる
    assert_eq!(
        ensure_worktree(&root.join("sep"), "a", "HEAD").expect("worktree should be created"),
        root.join("sep/.worktree/a")
    );
    // linked worktree の中からは、メインの場所が分からないので、誤った場所に作らずに断る
    let error =
        ensure_worktree(&root.join("sepwt"), "b", "HEAD").expect_err("main worktree is unknown");
    assert!(
        error
            .to_string()
            .contains("could not determine main worktree"),
        "{error}"
    );
    assert!(!root.join("store.git/.worktree").exists() && !root.join(".worktree").exists());
}
