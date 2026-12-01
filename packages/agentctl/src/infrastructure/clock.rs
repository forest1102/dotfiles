use crate::core::ports::clock::Clock;

pub struct RealClock;

impl Clock for RealClock {
    fn sleep(&self, duration: std::time::Duration) {
        std::thread::sleep(duration);
    }
}
