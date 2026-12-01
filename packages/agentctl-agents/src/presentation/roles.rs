pub mod popup;
pub mod view;

use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::Inert;

impl Draw for Inert {
    fn draw(&self, _: usize, _: usize) -> Vec<String> {
        Vec::new()
    }
}
