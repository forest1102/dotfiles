use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::daemon::Daemon;

impl Draw for Daemon {
    fn draw(&self, _: usize, _: usize) -> Vec<String> {
        Vec::new()
    }
}
