use std::process::Command;
use std::time::{Duration, Instant};

use agentctl::infrastructure::run_with_timeout;

#[test]
fn a_process_that_outlives_the_timeout_is_killed_and_reported_as_timed_out() {
    let start = Instant::now();

    let result = run_with_timeout(Command::new("sleep").arg("30"), Duration::from_millis(100)).unwrap();

    assert!(result.is_none());
    assert!(start.elapsed() < Duration::from_secs(10), "it did not wait for the process");
}

#[test]
fn output_larger_than_a_pipe_is_read_in_full_while_the_process_runs() {
    // パイプの上限（64KB）を超える出力。読まずに待つと、子が書き込みで止まり、時間切れになる
    let script = "head -c 300000 /dev/zero | tr '\\0' 'x'; echo done >&2";

    let output = run_with_timeout(Command::new("sh").args(["-c", script]), Duration::from_secs(20)).unwrap().expect("it finished");

    assert_eq!((output.stdout.len(), String::from_utf8_lossy(&output.stderr).trim()), (300_000, "done"));
}
