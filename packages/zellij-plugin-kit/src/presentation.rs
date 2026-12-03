pub mod list;
pub mod palette;
pub mod popup;
pub mod text;

/// 役を、`rows` 行 × `cols` 桁に描いた行にする。
pub trait Draw {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String>;
}
