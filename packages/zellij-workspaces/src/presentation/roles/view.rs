use anodized::spec;
use zellij_plugin_kit::presentation::list::{draw_list, Line};
use zellij_plugin_kit::presentation::palette::{CURRENT, FOAM, GOLD, IRIS, PANEL, SUBTLE};
use zellij_plugin_kit::presentation::text::{blank, paint, Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::view::{body_height, group_label, Screen, View, NEW_LABEL, PAD_COLS};
use crate::core::tree::{Row, RowKind};

/// リポジトリ（Nerd Font の repo）。アイコンのあとの空白 1 桁まで含む。
pub const REPO_ICON: &str = "\u{f401} ";
/// タブ（Nerd Font の git-branch）。アイコンのあとの空白 1 桁まで含む。今のタブは、アイコンではなく帯で見分ける。
pub const TAB_ICON: &str = "\u{e725} ";
/// リンクした worktree（Nerd Font の git-branch。`TAB_ICON` とは別の字）。アイコンのあとの空白 1 桁まで含む。
pub const WORKTREE_ICON: &str = "\u{f418} ";
/// 今のタブの左端に立てる棒。
const ACCENT_BAR: &str = "▌";

/// どの行も左端に空ける余白（`PAD_COLS` 桁）。
fn pad() -> Seg {
    Seg::new(" ".repeat(PAD_COLS), Style::Plain)
}

/// 行の左の余白と字下げ。`accent` のときは、その左端を棒にする（行の桁は変えない）。
fn lead(depth: usize, accent: bool) -> Vec<Seg> {
    let cols = PAD_COLS + 2 * depth;
    match (accent, cols) {
        (true, 1..) => vec![Seg::new(ACCENT_BAR, Style::Fg(FOAM)), Seg::new(" ".repeat(cols - 1), Style::Plain)],
        _ => vec![Seg::new(" ".repeat(cols), Style::Plain)],
    }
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
            let mut band = None;
            let segs = match &row.kind {
                RowKind::GroupsHeader => vec![pad(), Seg::new("Groups", Style::Fg(SUBTLE))],
                RowKind::Group(group) => {
                    let style = if group.current { Style::BoldFg(FOAM) } else { Style::Plain };
                    let mut segs = vec![pad(), Seg::new(group_label(group.expanded, &group.name), style)];
                    if group.exited {
                        segs.push(Seg::new(" (exited)", Style::Dim));
                    }
                    segs
                }
                RowKind::ExitedNote(n) => vec![pad(), Seg::new(format!("+{n} exited"), Style::Dim)],
                RowKind::Gap => Vec::new(),
                RowKind::Repo(name) => {
                    let mut segs = lead(row.depth, false);
                    segs.push(Seg::new(format!("{REPO_ICON}{name}"), Style::Bold));
                    segs
                }
                // リポジトリより一段軽く見せるので、太字にしない
                RowKind::Worktree(name) => {
                    let mut segs = lead(row.depth, false);
                    segs.push(Seg::new(format!("{WORKTREE_ICON}{name}"), Style::Fg(IRIS)));
                    segs
                }
                RowKind::OtherHeader => {
                    let mut segs = lead(row.depth, false);
                    segs.push(Seg::new("other", Style::Dim));
                    segs
                }
                RowKind::Tab(tab) => {
                    // 帯と棒は、今いるタブ（今のセッションのアクティブなタブ）だけ。他のセッションのアクティブなタブは、アイコンを foam にする
                    let here = tab.active && tab.session.is_none();
                    let style = if tab.active { Style::Bold } else { Style::Plain };
                    let icon_style = if tab.active && !here { Style::Fg(FOAM) } else { style };
                    band = here.then_some(CURRENT);
                    let mut segs = lead(row.depth, here);
                    segs.push(Seg::new(TAB_ICON, icon_style));
                    segs.push(Seg::new(tab.name.clone(), style));
                    if !tab.badge.is_empty() {
                        segs.push(Seg::new(format!(" {}", tab.badge), Style::Fg(GOLD)));
                    }
                    segs
                }
            };
            Line::new(segs, selected == Some(i)).banded(band)
        })
        .collect()
}

fn dim_line(text: &str) -> Line {
    Line::new(vec![pad(), Seg::new(text, Style::Dim)], false)
}

impl Draw for View {
    /// ペイン全体を `PANEL` で塗る。どの画面でも、ちょうど `rows` 行（`rows` が 0 なら行のぶんだけ）で、どの行も `cols` 桁。
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let panel = Some(PANEL);
        self.with_screen(|screen| match screen {
            Screen::Collapsed | Screen::Pending => vec![blank(cols, panel); rows],
            Screen::Tree { hint, rows: tree, selected, footer } => {
                let header: Vec<Line> = hint.map(dim_line).into_iter().collect();
                let mut body = lines(tree, selected);
                if body.is_empty() {
                    body.push(dim_line("(no tabs)"));
                }
                let (room, show) = body_height(rows, footer);
                let mut out = if show { draw_list(&header, &body, selected, room, cols, panel) } else { Vec::new() };
                if footer {
                    // `+ New` は一番下に固定する。高さが分からないときだけ、本文の後ろに続ける
                    if rows > 0 {
                        out.resize(rows - 1, blank(cols, panel));
                    }
                    out.push(paint(&[pad(), Seg::new(NEW_LABEL, Style::Fg(SUBTLE))], cols, panel));
                }
                out
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;
    use crate::core::roles::view::{group_label_width, ARROW_COLS, ARROW_OPEN};
    use crate::core::tree::{build, GroupLine, TabLine};

    fn tab(position: usize, id: u64) -> TabLine {
        TabLine {
            position,
            tab_id: id,
            name: format!("t{id}"),
            active: position == 0,
            session: None,
            repo: Some(PathBuf::from("/r/a")),
            worktree: None,
            badge: String::new(),
        }
    }

    #[test]
    fn the_label_of_a_group_is_as_wide_as_the_clicks_on_it_are_counted_in() {
        use unicode_width::UnicodeWidthStr;
        for expanded in [true, false] {
            assert_eq!(group_label(expanded, "").width(), ARROW_COLS);
            for name in ["g", "日本語", "main"] {
                assert_eq!(group_label(expanded, name).width(), group_label_width(name));
            }
        }
        let group = GroupLine { name: "g".into(), current: false, expanded: true, exited: false };
        let rows = build(&[group], 0, &[], &[]);
        let group_line = &lines(&rows, None)[1];
        assert!(group_line.segs[1].text.starts_with(&format!("{ARROW_OPEN}g")));
    }

    #[test]
    fn the_row_at_the_selected_position_is_marked_and_no_other() {
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&[], 0, &tabs, &[]);
        let marked = |selected| lines(&rows, selected).iter().map(|l| l.selected).collect::<Vec<_>>();
        assert_eq!(marked(Some(2)), [false, false, true]);
        assert_eq!(marked(None), [false, false, false]);
    }

    #[test]
    fn the_active_tab_has_a_band_and_an_accent_bar_and_the_others_have_neither() {
        use zellij_plugin_kit::presentation::text::strip_ansi;
        let group = GroupLine { name: "g".into(), current: true, expanded: true, exited: false };
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&[group], 0, &tabs, &[]);
        let drawn = lines(&rows, None);
        // 見出し、グループ、リポジトリ、アクティブなタブ、もう 1 つのタブ
        assert_eq!(drawn.iter().map(|l| l.band).collect::<Vec<_>>(), [None, None, None, Some(CURRENT), None]);
        let text = |line: &Line| strip_ansi(&paint(&line.segs, 20, None));
        assert!(text(&drawn[3]).starts_with(&format!("{ACCENT_BAR}    {TAB_ICON}t1")), "{:?}", text(&drawn[3]));
        assert!(text(&drawn[4]).starts_with(&format!("     {TAB_ICON}t2")), "{:?}", text(&drawn[4]));
        assert!(matches!(drawn[1].segs[1].style, Style::BoldFg(FOAM)), "the current group has the accent colour");
    }
}
