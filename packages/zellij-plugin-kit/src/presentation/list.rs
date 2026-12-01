use super::text::{paint, Seg};
use crate::core::list::{visible, Shown};

pub struct Line {
    pub segs: Vec<Seg>,
    pub selected: bool,
}

/// `visible` が決めた行を、`header` と `body` から取って塗る。
pub fn draw_list(header: &[Line], body: &[Line], selected: Option<usize>, height: usize, cols: usize) -> Vec<String> {
    visible(header.len(), body.len(), selected, height)
        .into_iter()
        .map(|shown| {
            let line = match shown {
                Shown::Header(i) => &header[i],
                Shown::Body(i) => &body[i],
            };
            paint(&line.segs, cols, line.selected)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::text::{strip_ansi, Style};

    #[test]
    fn the_header_is_drawn_first_and_the_selected_body_row_is_marked() {
        let line = |text: &str, selected| Line { segs: vec![Seg::new(text, Style::Plain)], selected };
        let header = [line("h", false)];
        let body: Vec<Line> = (0..10).map(|i| line(&format!("row{i}"), i == 7)).collect();
        let drawn = draw_list(&header, &body, Some(7), 4, 20);
        assert_eq!(drawn.iter().map(|l| strip_ansi(l).trim_end().to_string()).collect::<Vec<_>>()[0], "h");
        assert!(drawn.iter().any(|l| l.starts_with("\x1b[7m") && strip_ansi(l).trim_end() == "row7"));
    }
}
