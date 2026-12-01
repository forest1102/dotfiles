use std::cell::RefCell;

use agentctl::core::error::Error;
use agentctl::core::ports::claude::{Claude, Invocation};

/// 本物は自分のプロセスを Claude に置き換えるので、何で起動しようとしたかだけ残す。
#[derive(Default)]
pub struct FakeClaude {
    started: RefCell<Option<Invocation>>,
}

impl FakeClaude {
    pub fn started(&self) -> Option<Invocation> {
        self.started.borrow().clone()
    }
}

impl Claude for FakeClaude {
    fn exec(&self, invocation: &Invocation) -> Error {
        *self.started.borrow_mut() = Some(invocation.clone());
        Error::process("exec")
    }
}
