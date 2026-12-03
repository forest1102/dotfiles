use std::cell::RefCell;

use agentctl::core::error::{Error, Result};
use agentctl::core::ports::claude::Invocation;
use agentctl::core::ports::jobs::{Jobs, Wait};

/// 手順（呼ばれた順）を残す。`wait` は、決めた結果を順に返す（尽きたら `Exited`）。
#[derive(Default)]
pub struct FakeJobs {
    events: RefCell<Vec<String>>,
    spawned: RefCell<Option<Invocation>>,
    waits: RefCell<Vec<Wait>>,
    spawn_fails: RefCell<bool>,
}

impl FakeJobs {
    pub fn events(&self) -> Vec<String> {
        self.events.borrow().clone()
    }

    pub fn spawned(&self) -> Option<Invocation> {
        self.spawned.borrow().clone()
    }

    /// 次の `wait` の結果（先頭から順）。
    pub fn waits(&self, results: &[Wait]) {
        *self.waits.borrow_mut() = results.iter().rev().copied().collect();
    }

    pub fn spawning_fails(&self) {
        *self.spawn_fails.borrow_mut() = true;
    }

    fn log(&self, event: &str) {
        self.events.borrow_mut().push(event.to_string());
    }
}

impl Jobs for FakeJobs {
    fn ignore_job_signals(&self) {
        self.log("ignore signals");
    }

    fn restore_job_signals(&self) {
        self.log("restore signals");
    }

    fn spawn(&self, invocation: &Invocation) -> Result<u32> {
        self.log("spawn");
        if *self.spawn_fails.borrow() {
            return Err(Error::process("failed to start claude"));
        }
        *self.spawned.borrow_mut() = Some(invocation.clone());
        Ok(42)
    }

    fn save_terminal(&self) {
        self.log("save terminal");
    }

    fn restore_terminal(&self, killed: bool) {
        self.log(if killed { "restore terminal after signal" } else { "restore terminal" });
    }

    fn wait(&self, pid: u32) -> Result<Wait> {
        self.log(&format!("wait {pid}"));
        Ok(self.waits.borrow_mut().pop().unwrap_or(Wait::Exited))
    }

    fn resume(&self, pid: u32) {
        self.log(&format!("resume {pid}"));
    }

    fn reclaim_foreground(&self) {
        self.log("reclaim foreground");
    }

    fn exec_shell(&self, shell: &str) -> Error {
        self.log(&format!("exec {shell}"));
        Error::process("exec")
    }
}
