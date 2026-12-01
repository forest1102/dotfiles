use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::popup::Popup;

impl Draw for Popup {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        self.state().draw(rows, cols)
    }
}
