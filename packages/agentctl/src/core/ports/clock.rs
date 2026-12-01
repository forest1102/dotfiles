pub trait Clock {
    fn sleep(&self, duration: std::time::Duration);
}
