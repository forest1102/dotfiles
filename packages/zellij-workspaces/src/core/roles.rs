pub mod bar;
pub mod daemon;
pub mod popup;
pub mod view;

pub const REFRESH_SECS: f64 = 5.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    View,
    Daemon,
    Bar,
    Popup,
}

impl Mode {
    pub fn from_config(value: Option<&str>) -> Mode {
        match value {
            Some("daemon") => Mode::Daemon,
            Some("bar") => Mode::Bar,
            Some("popup") => Mode::Popup,
            _ => Mode::View,
        }
    }
}
