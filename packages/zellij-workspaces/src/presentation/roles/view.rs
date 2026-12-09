use anodized::spec;
use zellij_plugin_kit::presentation::list::{draw_list, Line};
use zellij_plugin_kit::presentation::palette::{CURRENT, FOAM, GOLD, IRIS, LOVE, MUTED, PANEL, SUBTLE};
use zellij_plugin_kit::presentation::text::{blank, paint, Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use crate::core::agents::{work_title, AgentState, Observation};
use crate::core::roles::view::{body_height, group_label, split_height, AgentScreen, Screen, View, NEW_LABEL, PAD_COLS};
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

/// 行を描画の部品にする。`selected` は選択の帯を出す行の位置（フォーカスを借りているあいだだけ）。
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
                    vec![pad(), Seg::new(group_label(group.expanded, &group.name), style)]
                }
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

fn state_style(state: AgentState) -> Style {
    match state {
        AgentState::Working => Style::Fg(FOAM),
        AgentState::Blocked => Style::BoldFg(LOVE),
        AgentState::Idle => Style::Fg(GOLD),
        AgentState::Unknown => Style::Fg(SUBTLE),
    }
}

/// 一覧の Claude の 1 行。`current` は今のセッションの Claude か。
fn agent_line(agent: &Observation, current: bool, selected: bool) -> Line {
    let place = agent.cwd.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut segs = vec![pad(), Seg::new(agent.state.glyph(), state_style(agent.state))];
    // 幅が足りないときは右から切れるので、タイトルが最後まで残る
    match work_title(&agent.title) {
        Some(title) => segs.push(Seg::new(format!(" {title}"), Style::Plain)),
        None => segs.push(Seg::new(" -", Style::Plain)),
    }
    if !place.is_empty() {
        segs.push(Seg::new(format!(" {place}"), Style::Dim));
    }
    if !current {
        segs.push(Seg::new(format!(" {}", agent.zellij_session), Style::Dim));
    }
    Line::new(segs, selected)
}

/// 木の領域。ちょうど `height` 行（0 なら行のぶんだけ）で、`+ New` は一番下。
fn draw_tree(hint: Option<&str>, tree: &[Row], selected: Option<usize>, anchor: Option<usize>, footer: bool, height: usize, cols: usize) -> Vec<String> {
    let panel = Some(PANEL);
    let header: Vec<Line> = hint.map(dim_line).into_iter().collect();
    let mut body = lines(tree, selected);
    if body.is_empty() {
        body.push(dim_line("(no tabs)"));
    }
    let (room, show) = body_height(height, footer);
    let mut out = if show { draw_list(&header, &body, anchor, room, cols, panel) } else { Vec::new() };
    if footer {
        // `+ New` は領域の一番下に固定する。高さが分からないときだけ、本文の後ろに続ける
        if height > 0 {
            out.resize(height - 1, blank(cols, panel));
        }
        out.push(paint(&[pad(), Seg::new(NEW_LABEL, Style::Fg(SUBTLE))], cols, panel));
    }
    out
}

/// 一覧の領域。ちょうど `height` 行（0 なら行のぶんだけ）。ヒントは先頭に固定する。
fn draw_agents(agents: &AgentScreen, height: usize, cols: usize) -> Vec<String> {
    let header: Vec<Line> = agents.hint.map(dim_line).into_iter().collect();
    let mut body: Vec<Line> =
        agents.agents.iter().enumerate().map(|(i, (agent, current))| agent_line(agent, *current, agents.selected == Some(i))).collect();
    if body.is_empty() {
        body.push(dim_line("(no agents)"));
    }
    draw_list(&header, &body, agents.anchor, height, cols, Some(PANEL))
}

impl Draw for View {
    /// ペイン全体を `PANEL` で塗る。どの画面でも、ちょうど `rows` 行（`rows` が 0 なら行のぶんだけ）で、どの行も `cols` 桁。
    /// 上に木、間に区切りの線、下に Claude の一覧。
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let panel = Some(PANEL);
        self.with_screen(|screen| match screen {
            Screen::Collapsed | Screen::Pending => vec![blank(cols, panel); rows],
            Screen::Tree { hint, rows: tree, selected, anchor, footer } => {
                let split = split_height(rows);
                let mut out = draw_tree(hint, tree, selected, anchor, footer, split.map_or(0, |split| split.tree), cols);
                if split.is_none_or(|split| split.separator) {
                    out.push(paint(&[Seg::new("─".repeat(cols), Style::Fg(MUTED))], cols, panel));
                }
                if split.is_none_or(|split| split.list > 0) {
                    out.extend(draw_agents(&self.agent_screen(), split.map_or(0, |split| split.list), cols));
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

    fn agent(session: &str, pane_id: u32, state: AgentState) -> Observation {
        Observation {
            zellij_session: session.into(),
            tab_id: 1,
            tab_name: "t".into(),
            pane_id,
            cwd: format!("/work/proj{pane_id}").into(),
            state,
            title: String::new(),
        }
    }

    fn text(line: &Line) -> String {
        // 左端の余白は読まない
        line.segs[1..].iter().map(|seg| seg.text.clone()).collect()
    }

    #[test]
    fn a_line_shows_the_state_the_end_of_the_path_and_the_session_unless_it_is_the_current_one() {
        let mut a = agent("far", 7, AgentState::Blocked);
        a.cwd = "/work/some/proj".into();
        assert_eq!(text(&agent_line(&a, true, false)), "! - proj", "no title and no branch: `-` and the end of the path");
        assert_eq!(text(&agent_line(&a, false, false)), "! - proj far");
        a.cwd = "/".into();
        assert_eq!(text(&agent_line(&a, true, false)), "! -", "a path with no name adds nothing");
    }

    #[test]
    fn the_title_comes_first_and_the_place_follows_it_dimly() {
        let mut a = agent("g", 7, AgentState::Working);
        a.title = "⠋ Fix the login bug".into();
        let line = agent_line(&a, true, false);
        assert_eq!(text(&line), "● Fix the login bug proj7");
        assert!(line.segs[3..].iter().all(|seg| seg.style == Style::Dim));
        a.title = "claude".into();
        assert_eq!(text(&agent_line(&a, true, false)), "● - proj7", "a command string is not a title");
        a.title = "✳ Fix".into();
        assert_eq!(text(&agent_line(&a, true, false)), "● Fix proj7");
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
        let group = GroupLine { name: "g".into(), current: false, expanded: true };
        let rows = build(&[group], &[], &[]);
        let group_line = &lines(&rows, None)[1];
        assert!(group_line.segs[1].text.starts_with(&format!("{ARROW_OPEN}g")));
    }

    #[test]
    fn the_row_at_the_selected_position_is_marked_and_no_other() {
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&[], &tabs, &[]);
        let marked = |selected| lines(&rows, selected).iter().map(|l| l.selected).collect::<Vec<_>>();
        assert_eq!(marked(Some(2)), [false, false, true]);
        assert_eq!(marked(None), [false, false, false]);
    }

    #[test]
    fn the_active_tab_has_a_band_and_an_accent_bar_and_the_others_have_neither() {
        use zellij_plugin_kit::presentation::text::strip_ansi;
        let group = GroupLine { name: "g".into(), current: true, expanded: true };
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&[group], &tabs, &[]);
        let drawn = lines(&rows, None);
        // 見出し、グループ、リポジトリ、アクティブなタブ、もう 1 つのタブ
        assert_eq!(drawn.iter().map(|l| l.band).collect::<Vec<_>>(), [None, None, None, Some(CURRENT), None]);
        let text = |line: &Line| strip_ansi(&paint(&line.segs, 20, None));
        assert!(text(&drawn[3]).starts_with(&format!("{ACCENT_BAR}    {TAB_ICON}t1")), "{:?}", text(&drawn[3]));
        assert!(text(&drawn[4]).starts_with(&format!("     {TAB_ICON}t2")), "{:?}", text(&drawn[4]));
        assert!(matches!(drawn[1].segs[1].style, Style::BoldFg(FOAM)), "the current group has the accent colour");
    }
}
