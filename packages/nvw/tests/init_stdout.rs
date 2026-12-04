use std::path::Path;
use std::process::{Command, Stdio};

use rmpv::Value;

use tempfile::TempDir;

fn run_git(repo: &Path, args: &[&str]) {
    let output = Command::new("git")
        .args(args)
        .current_dir(repo)
        .output()
        .expect("git should run");
    assert!(
        output.status.success(),
        "git {args:?} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn init_script_stdout_goes_to_stderr() {
    let temp = TempDir::new().expect("tempdir should be created");
    let repo = temp.path();
    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "nvw@example.invalid"]);
    run_git(repo, &["config", "user.name", "nvw"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    run_git(repo, &["add", "README.md"]);
    run_git(repo, &["commit", "-m", "initial"]);
    std::fs::create_dir_all(repo.join(".worktree")).unwrap();
    std::fs::write(
        repo.join(".worktree/init.sh"),
        "echo INIT-STDOUT-NOISE\necho INIT-STDERR-NOISE >&2\n",
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_nvw"))
        .env("NVW_RPLUGIN", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("nvw-rplugin should start");
    let request = Value::Array(vec![
        Value::from(0),
        Value::from(1),
        Value::from("NvwEnsure"),
        Value::Array(vec![
            Value::from(repo.to_string_lossy().into_owned()),
            Value::from("feature/noise"),
            Value::from("HEAD"),
        ]),
    ]);
    rmpv::encode::write_value(child.stdin.as_mut().unwrap(), &request).unwrap();
    drop(child.stdin.take());

    let output = child.wait_with_output().expect("nvw should finish");

    assert!(output.status.success());
    // stdout must hold exactly one msgpack response and no init.sh noise.
    let mut cursor = std::io::Cursor::new(output.stdout.clone());
    let response = rmpv::decode::read_value(&mut cursor).expect("stdout should be msgpack");
    assert_eq!(
        cursor.position() as usize,
        output.stdout.len(),
        "extra stdout bytes"
    );
    assert!(response.as_array().unwrap()[2].is_nil(), "{response:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("INIT-STDOUT-NOISE"), "stderr: {stderr}");
    assert!(stderr.contains("INIT-STDERR-NOISE"));
}

/// rplugin の標準入力は Neovim からの RPC の通り道なので、init.sh には渡さない。
/// 渡すと、標準入力を読むスクリプトが RPC の入力を待ち続け（または読み取り）、応答が返らない。
#[test]
fn init_script_gets_no_stdin_so_it_cannot_wait_on_the_rpc_channel() {
    let temp = TempDir::new().expect("tempdir should be created");
    let repo = temp.path();
    run_git(repo, &["init"]);
    run_git(repo, &["config", "user.email", "nvw@example.invalid"]);
    run_git(repo, &["config", "user.name", "nvw"]);
    std::fs::write(repo.join("README.md"), "hello\n").unwrap();
    run_git(repo, &["add", "README.md"]);
    run_git(repo, &["commit", "-m", "initial"]);
    std::fs::create_dir_all(repo.join(".worktree")).unwrap();
    std::fs::write(
        repo.join(".worktree/init.sh"),
        "cat > \"$WORKTREE_MAIN_ROOT/.worktree/stdin-seen\"\n",
    )
    .unwrap();

    let mut child = Command::new(env!("CARGO_BIN_EXE_nvw"))
        .env("NVW_RPLUGIN", "1")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("nvw-rplugin should start");
    let request = Value::Array(vec![
        Value::from(0),
        Value::from(1),
        Value::from("NvwEnsure"),
        Value::Array(vec![
            Value::from(repo.to_string_lossy().into_owned()),
            Value::from("feature/stdin"),
            Value::from("HEAD"),
        ]),
    ]);
    // Neovim と同じく、標準入力は開いたままにして応答を待つ
    let mut stdin = child.stdin.take().unwrap();
    rmpv::encode::write_value(&mut stdin, &request).unwrap();
    let mut stdout = child.stdout.take().unwrap();
    let (sender, receiver) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ =
            sender.send(rmpv::decode::read_value(&mut stdout).map_err(|error| error.to_string()));
    });

    let response = receiver.recv_timeout(std::time::Duration::from_secs(20));
    let _ = child.kill();
    let _ = child.wait();

    let response = response
        .expect("nvw answers while its stdin stays open")
        .expect("the response is msgpack");
    assert!(response.as_array().unwrap()[2].is_nil(), "{response:?}");
    assert_eq!(
        std::fs::read_to_string(repo.join(".worktree/stdin-seen")).unwrap(),
        ""
    );
}
