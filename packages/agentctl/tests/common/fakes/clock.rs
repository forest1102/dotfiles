use std::cell::Cell;
use std::time::Duration;

use agentctl::core::ports::clock::Clock;

#[derive(Default)]
pub struct FakeClock {
    waited: Cell<Duration>,
}

impl FakeClock {
    pub fn waited(&self) -> Duration {
        self.waited.get()
    }
}

impl Clock for FakeClock {
    fn sleep(&self, duration: Duration) {
        self.waited.set(self.waited.get() + duration);
    }
}
