use std::cell::RefCell;

use agentctl::core::ports::stdin::Stdin;

/// hook が受け取る標準入力。
#[derive(Default)]
pub struct FakeStdin {
    text: RefCell<String>,
}

impl FakeStdin {
    pub fn set(&self, text: &str) {
        *self.text.borrow_mut() = text.into();
    }
}

impl Stdin for FakeStdin {
    fn read_all(&self) -> String {
        self.text.borrow().clone()
    }
}
