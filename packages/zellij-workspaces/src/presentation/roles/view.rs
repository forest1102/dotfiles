use anodized::spec;
use zellij_plugin_kit::presentation::list::{draw_list, Line};
use zellij_plugin_kit::presentation::palette::{CURRENT, FOAM, GOLD, LOVE, MUTED, PANEL, SUBTLE};
use zellij_plugin_kit::presentation::text::{blank, paint, sanitise, truncate_width, Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use unicode_width::UnicodeWidthStr;

use crate::core::agents::{work_title, AgentState, Observation};
use crate::core::model::Branch;
use crate::core::roles::view::{agent_anchor, split_height, AgentScreen, Screen, View, AGENT_ROWS, FOLD_CLOSED, FOLD_COLS, FOLD_OPEN, PAD_COLS};
use crate::core::tree::{Nest, Row, RowKind, TabRow};

/// 今のタブの左端に立てる棒。
const ACCENT_BAR: &str = "▌";
/// 子の行の枝（herdr と同じ字。左の余白と合わせて、印が親の行より 4 桁右に来る）。最後の子は `└─`。
pub const CHILD_MID: &str = "  \u{251c}\u{2500} ";
pub const CHILD_LAST: &str = "  \u{2514}\u{2500} ";
/// Claude のいないタブの印（herdr の Unknown と同じ）。
pub const NO_AGENT: &str = "\u{b7}";

/// どの行も左端に空ける余白（`PAD_COLS` 桁）。
fn pad() -> Seg {
    Seg::new(" ".repeat(PAD_COLS), Style::Plain)
}

/// 行の左の余白。`accent` のときは、その桁を棒にする（行の桁は変えない）。
fn lead(accent: bool) -> Seg {
    if accent && PAD_COLS > 0 {
        Seg::new(format!("{ACCENT_BAR}{}", " ".repeat(PAD_COLS - 1)), Style::Fg(FOAM))
    } else {
        pad()
    }
}

/// `segs` を `max` 桁に収める（はみ出す字は `…` で切る）。描くときと同じく ANSI のエスケープを除き、制御文字を空白にしてから数える（タブ名の中の文字で、後ろの印がずれない）。
fn fit(segs: Vec<Seg>, max: usize) -> Vec<Seg> {
    let mut left = max;
    let mut out = Vec::new();
    for seg in segs {
        if left == 0 {
            break;
        }
        let text = truncate_width(&sanitise(&seg.text), left);
        left = left.saturating_sub(text.width());
        out.push(Seg::new(text, seg.style));
    }
    out
}

/// タブの行のすぐ下の行が、そのタブのブランチの行か。ブランチの行は、タブの行の帯と選択の帯を引き継ぐ。
fn is_branch_of_previous(rows: &[Row], i: usize) -> bool {
    i > 0 && matches!(rows[i].kind, RowKind::Branch(_))
}

/// push する数（`↑N`）は foam、pull する数（`↓N`）は love。0 の数は出さない。
fn counts(branch: &Branch) -> Vec<Seg> {
    let mut segs = Vec::new();
    if branch.ahead > 0 {
        segs.push(Seg::new(format!(" ↑{}", branch.ahead), Style::Fg(FOAM)));
    }
    if branch.behind > 0 {
        segs.push(Seg::new(format!(" ↓{}", branch.behind), Style::Fg(LOVE)));
    }
    segs
}

/// 親の行の下に出すブランチの行の中身（herdr の 2 行目の `branch` と `git_status`）。ブランチ名は灰色で薄い。
fn branch_segs(branch: &Branch) -> Vec<Seg> {
    let mut segs = vec![Seg::new(branch.name.clone(), Style::Fg(MUTED))];
    segs.extend(counts(branch));
    segs
}

/// 行の頭の、状態の印。Claude がいなければ薄い `·`。
fn state_seg(state: Option<AgentState>) -> Seg {
    match state {
        Some(state) => Seg::new(state.glyph(), state_style(state)),
        None => Seg::new(NO_AGENT, Style::Fg(MUTED)),
    }
}

/// タブの行（herdr の 1 行目の `[state_icon, workspace]`）。子の行は枝を付け、ブランチの行を持たないので、push と pull の数を名前の後ろに出す。
/// 畳む印を持つ親の行は、印を最後の桁に置き、名前をその手前（`FOLD_COLS` 桁）で切る。
fn tab_segs(row: &TabRow, cols: usize) -> Vec<Seg> {
    let tab = row.tab;
    let style = if tab.active { Style::Bold } else { Style::Plain };
    let mut segs = vec![lead(tab.active)];
    match row.nest {
        Nest::Top => {}
        Nest::Child { last } => segs.push(Seg::new(if last { CHILD_LAST } else { CHILD_MID }, Style::Fg(MUTED))),
    }
    segs.extend([state_seg(row.state), Seg::new(" ", Style::Plain), Seg::new(row.title.clone(), style)]);
    if let Some(note) = &row.note {
        segs.push(Seg::new(SEPARATOR, Style::Fg(MUTED)));
        segs.push(Seg::new(note.clone(), Style::Fg(SUBTLE)));
    }
    if matches!(row.nest, Nest::Child { .. }) {
        segs.extend(tab.branch.as_ref().map(counts).unwrap_or_default());
    }
    if !tab.badge.is_empty() {
        segs.push(Seg::new(format!(" {}", tab.badge), Style::Fg(GOLD)));
    }
    let Some(expanded) = row.fold.filter(|_| cols > FOLD_COLS) else { return segs };
    let mut segs = fit(segs, cols - FOLD_COLS);
    let used: usize = segs.iter().map(|seg| seg.text.width()).sum();
    segs.push(Seg::new(" ".repeat(cols - 1 - used), Style::Plain));
    segs.push(Seg::new(if expanded { FOLD_OPEN } else { FOLD_CLOSED }, Style::Fg(FOAM)));
    segs
}

/// 行を描画の部品にする。`selected` は選択の帯を出す行の位置（フォーカスを借りているあいだだけ）。`cols` は畳む印を置く幅。
/// 選択の帯は、選んだタブの行のすぐ下のブランチの行にも出る（2 行で 1 つのタブ）。
#[spec(
    ensures: |ref out| [
        out.len() == rows.len(),
        out.iter().enumerate().all(|(i, line)| {
            line.selected == (selected == Some(i) || (is_branch_of_previous(rows, i) && selected == Some(i - 1)))
        }),
    ],
)]
pub fn lines(rows: &[Row], selected: Option<usize>, cols: usize) -> Vec<Line> {
    rows.iter()
        .enumerate()
        .map(|(i, row)| match &row.kind {
            // 帯と棒は、今いるタブ（アクティブなタブ）だけ
            RowKind::Tab(line) => Line::new(tab_segs(line, cols), selected == Some(i)).banded(line.tab.active.then_some(CURRENT)),
            RowKind::Branch(tab) => {
                let marked = is_branch_of_previous(rows, i) && selected == Some(i - 1);
                // 名前の頭（印と空白の 2 桁のあと）にそろえる
                let mut segs = vec![lead(tab.active), Seg::new(" ".repeat(NO_AGENT.width() + 1), Style::Plain)];
                segs.extend(tab.branch.as_ref().map(branch_segs).unwrap_or_default());
                Line::new(segs, marked).banded(tab.active.then_some(CURRENT))
            }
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

/// herdr の区切り（` · `）。トークンの間に、薄い色で置く。
const SEPARATOR: &str = " \u{b7} ";

/// 一覧の Claude 1 つの行（`AGENT_ROWS` 行。herdr の既定の `[state_icon, workspace, tab] / [agent]`）。
/// 1 行目は状態の印、場所（cwd の最後の名前）、タブの名前。2 行目は、印の右にそろえたエージェントの行で、
/// 作業のタイトルがあればそれ、なければ `claude`（herdr の agent のラベル）を薄く出す。選択の帯は 2 行ともに出る。
fn agent_lines(agent: &Observation, selected: bool) -> [Line; AGENT_ROWS] {
    let place = agent.cwd.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut first = vec![pad(), Seg::new(agent.state.glyph(), state_style(agent.state)), Seg::new(" ", Style::Plain)];
    let tokens: Vec<Seg> = [Seg::new(place, Style::Plain), Seg::new(agent.tab_name.clone(), Style::Fg(SUBTLE))]
        .into_iter()
        .filter(|seg| !seg.text.is_empty())
        .collect();
    for (i, token) in tokens.into_iter().enumerate() {
        if i > 0 {
            first.push(Seg::new(SEPARATOR, Style::Fg(MUTED)));
        }
        first.push(token);
    }
    let label = work_title(&agent.title).unwrap_or_else(|| "claude".to_string());
    let indent = PAD_COLS + agent.state.glyph().width() + 1;
    let second = vec![Seg::new(" ".repeat(indent), Style::Plain), Seg::new(label, Style::Fg(SUBTLE))];
    [Line::new(first, selected), Line::new(second, selected)]
}

/// 木の領域。ちょうど `height` 行（0 なら行のぶんだけ）。ヒントは先頭に固定する。
fn draw_tree(hint: Option<&str>, tree: &[Row], selected: Option<usize>, anchor: Option<usize>, height: usize, cols: usize) -> Vec<String> {
    let header: Vec<Line> = hint.map(dim_line).into_iter().collect();
    let mut body = lines(tree, selected, cols);
    if body.is_empty() {
        body.push(dim_line("(no tabs)"));
    }
    draw_list(&header, &body, anchor, height, cols, Some(PANEL))
}

/// 一覧の領域。ちょうど `height` 行（0 なら行のぶんだけ）。ヒントは先頭に固定する。
fn draw_agents(agents: &AgentScreen, height: usize, cols: usize) -> Vec<String> {
    let header: Vec<Line> = agents.hint.map(dim_line).into_iter().collect();
    let mut body: Vec<Line> =
        agents.agents.iter().enumerate().flat_map(|(i, agent)| agent_lines(agent, agents.selected == Some(i))).collect();
    if body.is_empty() {
        body.push(dim_line("(no agents)"));
    }
    draw_list(&header, &body, agent_anchor(agents.anchor, header.len(), height), height, cols, Some(PANEL))
}

impl Draw for View {
    /// ペイン全体を `PANEL` で塗る。どの画面でも、ちょうど `rows` 行（`rows` が 0 なら行のぶんだけ）で、どの行も `cols` 桁。
    /// 上に木、間に区切りの線、下に Claude の一覧。
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let panel = Some(PANEL);
        self.with_screen(|screen| match screen {
            Screen::Collapsed | Screen::Pending => vec![blank(cols, panel); rows],
            Screen::Tree { hint, rows: tree, selected, anchor } => {
                let split = split_height(rows);
                let mut out = draw_tree(hint, tree, selected, anchor, split.map_or(0, |split| split.tree), cols);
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
    use std::collections::BTreeSet;

    use zellij_plugin_kit::presentation::text::strip_ansi;

    use crate::core::model::Branch;
    use crate::core::roles::view::on_fold;
    use crate::core::tree::{build, fold_name, TabLine};

    fn tab(position: usize, id: u64) -> TabLine {
        TabLine {
            position,
            tab_id: id,
            name: format!("t{id}"),
            active: position == 0,
            repo: Some(PathBuf::from("/r/a")),
            worktree: None,
            badge: String::new(),
            branch: None,
            state: None,
        }
    }

    fn child(position: usize, id: u64, root: &str) -> TabLine {
        TabLine { worktree: Some(PathBuf::from(root)), name: root.rsplit('/').next().unwrap().into(), ..tab(position, id) }
    }

    fn branched(tab: TabLine, ahead: usize, behind: usize) -> TabLine {
        TabLine { branch: Some(Branch { name: "feat/x".into(), ahead, behind }), ..tab }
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
            ..Observation::default()
        }
    }

    fn text(line: &Line) -> String {
        // 左端の余白は読まない
        line.segs[1..].iter().map(|seg| seg.text.clone()).collect()
    }

    /// 描いた行の字（色を除く）。
    fn shown(line: &Line, cols: usize) -> String {
        strip_ansi(&paint(&line.segs, cols, None))
    }

    #[test]
    fn an_agent_takes_two_rows_the_state_place_and_tab_and_under_them_its_title_or_claude() {
        let mut a = agent("g", 7, AgentState::Blocked);
        a.cwd = "/work/some/proj".into();
        let [first, second] = agent_lines(&a, false);
        assert_eq!(text(&first), "! proj \u{b7} t", "herdr's first row: state, workspace, tab");
        assert_eq!(text(&second), "claude", "no title: the agent's name");
        assert_eq!(second.segs[0].text, " ".repeat(PAD_COLS + 2), "under the place, right of the state");
        assert!(second.segs[1].style == Style::Fg(SUBTLE), "the second row is faint");
        a.title = "\u{280b} Fix the login bug".into();
        assert_eq!(text(&agent_lines(&a, false)[1]), "Fix the login bug", "the work title takes the agent's row");
        a.title = "claude".into();
        assert_eq!(text(&agent_lines(&a, false)[1]), "claude", "a command string is not a title");
        a.cwd = "/".into();
        assert_eq!(text(&agent_lines(&a, false)[0]), "! t", "a path with no name adds nothing, and no separator");
        assert!(agent_lines(&a, true).iter().all(|line| line.selected), "the cursor covers both rows");
    }

    #[test]
    fn a_parent_with_worktree_children_keeps_its_fold_marker_on_the_last_column_even_with_a_long_name() {
        let cols = 16;
        let mut tabs = [tab(0, 1), child(1, 2, "/t/x")];
        let rows = build(&tabs, &BTreeSet::new());
        let drawn = shown(&lines(&rows, None, cols)[0], cols);
        assert_eq!(drawn.width(), cols);
        assert!(drawn.ends_with(&format!(" {FOLD_OPEN}")), "{drawn:?}");
        assert!(on_fold(cols - 1, cols) && on_fold(cols - FOLD_COLS, cols) && !on_fold(cols - FOLD_COLS - 1, cols), "a click on the marker folds");
        assert!(!on_fold(0, 0), "no width known: nothing folds");
        tabs[0].name = "a very long tab name indeed".into();
        let rows = build(&tabs, &BTreeSet::new());
        let drawn = shown(&lines(&rows, None, cols)[0], cols);
        assert!(drawn.ends_with(&format!("\u{2026} {FOLD_OPEN}")) && drawn.width() == cols, "the name is cut before the marker: {drawn:?}");
        tabs[0].name = "\x1b[31mred".into();
        let rows = build(&tabs, &BTreeSet::new());
        let drawn = shown(&lines(&rows, None, cols)[0], cols);
        assert!(drawn.ends_with(FOLD_OPEN) && drawn.width() == cols, "an escape in the name takes no column, as drawn: {drawn:?}");
        let closed: BTreeSet<String> = [fold_name(std::path::Path::new("/r/a"))].into();
        let rows = build(&tabs, &closed);
        assert!(shown(&lines(&rows, None, cols)[0], cols).ends_with(FOLD_CLOSED));
        let lone = [tab(0, 1)];
        assert!(!shown(&lines(&build(&lone, &BTreeSet::new()), None, cols)[0], cols).contains(FOLD_OPEN), "no children: no marker");
    }

    #[test]
    fn a_row_starts_with_its_state_and_children_hang_on_branches_with_their_counts_after_the_name() {
        let tabs = [
            TabLine { state: Some(AgentState::Working), ..tab(0, 1) },
            branched(child(1, 2, "/t/x"), 1, 2),
            TabLine { state: Some(AgentState::Blocked), ..child(2, 3, "/t/y") },
        ];
        let rows = build(&tabs, &BTreeSet::new());
        let drawn = lines(&rows, None, 0);
        assert_eq!(shown(&drawn[0], 40).trim_end(), "\u{258c}\u{25cf} a \u{b7} t1");
        assert_eq!(shown(&drawn[1], 40).trim_end(), format!(" {CHILD_MID}{NO_AGENT} feat/x \u{2191}1 \u{2193}2"), "a child names its branch");
        assert_eq!(shown(&drawn[2], 40).trim_end(), format!(" {CHILD_LAST}! y"));
        let style = |line: &Line, text: &str| line.segs.iter().find(|seg| seg.text == text).unwrap().style;
        assert!(style(&drawn[0], "\u{25cf}") == Style::Fg(FOAM) && style(&drawn[2], "!") == Style::BoldFg(LOVE));
        assert!(style(&drawn[1], NO_AGENT) == Style::Fg(MUTED) && style(&drawn[1], CHILD_MID) == Style::Fg(MUTED), "no agent and the branches are faint");
        assert!(style(&drawn[0], "t1") == Style::Fg(SUBTLE), "the tab name added to the repo name is faint");
    }

    #[test]
    fn the_row_at_the_selected_position_is_marked_and_no_other() {
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&tabs, &BTreeSet::new());
        let marked = |selected| lines(&rows, selected, 20).iter().map(|l| l.selected).collect::<Vec<_>>();
        assert_eq!(marked(Some(1)), [false, true]);
        assert_eq!(marked(None), [false, false]);
    }

    #[test]
    fn the_branch_shows_dimly_under_a_parent_with_what_to_push_and_pull_and_shares_the_tabs_band_and_cursor() {
        let tabs = [branched(tab(0, 1), 2, 3), branched(tab(1, 2), 0, 0), branched(tab(2, 3), 0, 4)];
        let rows = build(&tabs, &BTreeSet::new());
        // タブ 1、そのブランチ、タブ 2、そのブランチ、タブ 3、そのブランチ
        let drawn = lines(&rows, Some(0), 40);
        assert_eq!(shown(&drawn[1], 40).trim_end(), "\u{258c}  feat/x \u{2191}2 \u{2193}3", "under the name");
        assert_eq!(shown(&drawn[3], 40).trim_end(), "   feat/x", "no counts when even with origin");
        assert_eq!(shown(&drawn[5], 40).trim_end(), "   feat/x \u{2193}4");
        let name = drawn[1].segs.iter().find(|seg| seg.text.contains("feat/x")).unwrap();
        assert!(name.style == Style::Fg(MUTED), "grey and faint");
        let colour = |marker: &str| drawn[1].segs.iter().find(|seg| seg.text.contains(marker)).unwrap().style;
        assert!(colour("\u{2191}") == Style::Fg(FOAM) && colour("\u{2193}") == Style::Fg(LOVE), "push in the accent colour, pull in red, as herdr");
        // 今のタブの帯と棒、キーボードの選択の帯は、ブランチの行にも続く
        assert_eq!((drawn[0].band, drawn[1].band, drawn[3].band), (Some(CURRENT), Some(CURRENT), None));
        assert_eq!(drawn.iter().map(|l| l.selected).collect::<Vec<_>>(), [true, true, false, false, false, false]);
    }

    #[test]
    fn the_active_tab_has_a_band_an_accent_bar_and_a_bold_name_and_the_others_have_none() {
        let tabs = [tab(0, 1), tab(1, 2)];
        let rows = build(&tabs, &BTreeSet::new());
        let drawn = lines(&rows, None, 20);
        assert_eq!(drawn.iter().map(|l| l.band).collect::<Vec<_>>(), [Some(CURRENT), None]);
        assert!(shown(&drawn[0], 20).starts_with("\u{258c}\u{b7} a"), "{:?}", shown(&drawn[0], 20));
        assert!(shown(&drawn[1], 20).starts_with(" \u{b7} a"), "{:?}", shown(&drawn[1], 20));
        let title = |line: &Line| line.segs.iter().find(|seg| seg.text == "a").unwrap().style;
        assert!(title(&drawn[0]) == Style::Bold && title(&drawn[1]) == Style::Plain);
    }
}
