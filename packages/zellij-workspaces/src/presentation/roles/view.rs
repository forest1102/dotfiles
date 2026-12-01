use anodized::spec;
use zellij_plugin_kit::presentation::list::{draw_list, Line};
use zellij_plugin_kit::presentation::text::{Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::view::{Screen, View};
use crate::core::tree::{Row, RowKind};

fn indent(depth: usize) -> Seg {
    Seg::new("  ".repeat(depth), Style::Plain)
}

/// 行を描画の部品にする。`selected` は選択中の行の位置。
#[spec(
    ensures: |ref out| [
        out.len() == rows.len(),
        out.iter().enumerate().all(|(i, line)| line.selected == (selected == Some(i))),
    ],
)]
pub fn lines(rows: &[Row], selected: Option<usize>) -> Vec<Line> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| {
            let segs = match &row.kind {
                RowKind::GroupsHeader => vec![Seg::new("GROUPS", Style::Dim)],
                RowKind::Group(group) => {
                    let arrow = if group.current || group.expanded { "▼" } else { "▶" };
                    let style = if group.current { Style::Bold } else { Style::Plain };
                    let mut segs = vec![Seg::new(format!("{arrow} {}", group.name), style)];
                    if group.exited {
                        segs.push(Seg::new(" (exited)", Style::Dim));
                    }
                    segs
                }
                RowKind::ExitedNote(n) => vec![Seg::new(format!("+{n} exited"), Style::Dim)],
                RowKind::Repo(name) => vec![indent(row.depth), Seg::new(name.clone(), Style::Bold)],
                RowKind::OtherHeader => vec![indent(row.depth), Seg::new("other", Style::Dim)],
                RowKind::Tab(tab) => {
                    let (glyph, style) = if tab.active { ("◆", Style::Bold) } else { ("◇", Style::Plain) };
                    let mut segs = vec![indent(row.depth), Seg::new(format!("{glyph} {}", tab.name), style)];
                    if !tab.badge.is_empty() {
                        segs.push(Seg::new(format!(" {}", tab.badge), Style::Color("33")));
                    }
                    segs
                }
            };
            Line { segs, selected: selected == Some(i) }
        })
        .collect()
}

impl Draw for View {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        self.with_screen(|screen| match screen {
            Screen::Collapsed => Vec::new(),
            Screen::Tree { hint, rows: tree, selected } => {
                let header: Vec<Line> =
                    hint.map(|hint| Line { segs: vec![Seg::new(hint, Style::Dim)], selected: false }).into_iter().collect();
                let mut body = lines(tree, selected);
                if body.is_empty() {
                    body.push(Line { segs: vec![Seg::new("(no tabs)", Style::Dim)], selected: false });
                }
                draw_list(&header, &body, selected, rows, cols)
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::core::tree::{build, TabLine};

    fn tab(position: usize, id: u64) -> TabLine {
        TabLine {
            position,
            tab_id: id,
            name: format!("t{id}"),
            active: position == 0,
            session: None,
            repo: Some(PathBuf::from("/r/a")),
            badge: String::new(),
        }
    }

    #[test]
    fn the_row_at_the_selected_position_is_marked_and_no_other() {
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&[], 0, &tabs, &[]);
        let marked = |selected| lines(&rows, selected).iter().map(|l| l.selected).collect::<Vec<_>>();
        assert_eq!(marked(Some(2)), [false, false, true]);
        assert_eq!(marked(None), [false, false, false]);
    }
}
