use super::palette::{Rgb, SELECTED};
use super::text::{blank, paint, Seg};
use crate::core::list::{visible, Shown};

pub struct Line {
    pub segs: Vec<Seg>,
    /// キーボードカーソルのある行。`SELECTED` の帯で、幅いっぱいに塗る。
    pub selected: bool,
    /// 今のタブなど、強調する行の帯の色。`selected` のときはカーソルの帯が優先する。
    pub band: Option<Rgb>,
}

impl Line {
    pub fn new(segs: Vec<Seg>, selected: bool) -> Self {
        Line { segs, selected, band: None }
    }

    pub fn banded(mut self, band: Option<Rgb>) -> Self {
        self.band = band;
        self
    }

    /// この行の背景。帯がなければ、ペイン全体の背景 `panel`。
    pub fn background(&self, panel: Option<Rgb>) -> Option<Rgb> {
        if self.selected {
            Some(SELECTED)
        } else {
            self.band.or(panel)
        }
    }
}

/// `visible` が決めた行を、`header` と `body` から取って塗る。
/// `height` が分かっている（0 でない）ときは、行のない所を `panel` の背景の空白（`panel` がなければ空の行）で埋めて、ちょうど `height` 行にする。0 のときは行のぶんだけ。
pub fn draw_list(header: &[Line], body: &[Line], selected: Option<usize>, height: usize, cols: usize, panel: Option<Rgb>) -> Vec<String> {
    let mut out: Vec<String> = visible(header.len(), body.len(), selected, height)
        .into_iter()
        .map(|shown| {
            let line = match shown {
                Shown::Header(i) => &header[i],
                Shown::Body(i) => &body[i],
            };
            paint(&line.segs, cols, line.background(panel))
        })
        .collect();
    if height > 0 {
        out.resize(height, blank(cols, panel));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::palette::{bg, CURRENT, PANEL};
    use crate::presentation::text::{strip_ansi, Style};
    use unicode_width::UnicodeWidthStr;

    fn line(text: &str, selected: bool) -> Line {
        Line::new(vec![Seg::new(text, Style::Plain)], selected)
    }

    #[test]
    fn the_header_is_drawn_first_and_the_selected_body_row_is_a_band() {
        let header = [line("h", false)];
        let body: Vec<Line> = (0..10).map(|i| line(&format!("row{i}"), i == 7)).collect();
        let drawn = draw_list(&header, &body, Some(7), 4, 20, None);
        assert_eq!(drawn.iter().map(|l| strip_ansi(l).trim_end().to_string()).collect::<Vec<_>>()[0], "h");
        assert!(drawn.iter().any(|l| l.starts_with(&bg(SELECTED)) && strip_ansi(l).trim_end() == "row7"));
        assert_eq!(drawn.iter().filter(|l| l.starts_with(&bg(SELECTED))).count(), 1);
    }

    #[test]
    fn with_a_panel_every_row_is_painted_to_the_height_and_a_band_keeps_its_own_colour() {
        let body = [line("日本語", false), line("b", true), line("c", false).banded(Some(CURRENT))];
        let drawn = draw_list(&[], &body, Some(1), 6, 12, Some(PANEL));
        assert_eq!(drawn.len(), 6);
        assert!(drawn.iter().all(|l| strip_ansi(l).width() == 12), "{drawn:?}");
        let starts: Vec<&str> = drawn
            .iter()
            .map(|l| {
                [(SELECTED, "selected"), (CURRENT, "band"), (PANEL, "panel")]
                    .into_iter()
                    .find(|(color, _)| l.starts_with(&bg(*color)))
                    .map_or("none", |(_, name)| name)
            })
            .collect();
        assert_eq!(starts, ["panel", "selected", "band", "panel", "panel", "panel"]);
        // 高さが分からない（0）ときは、行のぶんだけ
        assert_eq!(draw_list(&[], &body, None, 0, 12, Some(PANEL)).len(), 3);
    }
}
