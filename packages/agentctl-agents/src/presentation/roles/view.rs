use agentctl_types::{AgentState, Observation};
use zellij_plugin_kit::presentation::list::{draw_list, Line};
use zellij_plugin_kit::presentation::palette::{FOAM, GOLD, LOVE, PANEL, SUBTLE};
use zellij_plugin_kit::presentation::text::{blank, Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use crate::core::model::{work_title, Order};
use crate::core::roles::view::{Picker, Screen, View};
use crate::core::shep::{uptime, ShepProcess};

fn state_style(state: AgentState) -> Style {
    match state {
        AgentState::Working => Style::Fg(FOAM),
        AgentState::Blocked => Style::BoldFg(LOVE),
        AgentState::Idle => Style::Fg(GOLD),
        AgentState::Unknown => Style::Fg(SUBTLE),
    }
}

fn text_line(text: &str, style: Style) -> Line {
    Line::new(vec![Seg::new(text, style)], false)
}

fn order_line(order: Order) -> Line {
    let name = match order {
        Order::Grouped => "grouped",
        Order::Priority => "priority",
    };
    text_line(&format!("order: {name} ⇅"), Style::Dim)
}

/// `current` は今のセッションの Claude か。
fn agent_line(agent: &Observation, current: bool, selected: bool) -> Line {
    let branch = agent.branch.as_deref().filter(|branch| !branch.is_empty());
    let place = agent.cwd.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
    let mut segs = vec![Seg::new(agent.state.glyph(), state_style(agent.state))];
    // 幅が足りないときは右から切れるので、タイトルが最後まで残る
    match work_title(&agent.title) {
        Some(title) => {
            segs.push(Seg::new(format!(" {title}"), Style::Plain));
            segs.extend(branch.map(|branch| Seg::new(format!(" {branch}"), Style::Dim)));
        }
        None => segs.push(Seg::new(format!(" {}", branch.unwrap_or("-")), Style::Plain)),
    }
    if !place.is_empty() {
        segs.push(Seg::new(format!(" {place}"), Style::Dim));
    }
    if !current {
        segs.push(Seg::new(format!(" {}", agent.zellij_session), Style::Dim));
    }
    Line::new(segs, selected)
}

/// shep の節の見出し。押すと shep の TUI が開く。
fn shep_title_line() -> Line {
    text_line("shep ↗", Style::Dim)
}

/// shep が動かしているもの 1 つ。状態の印、名前、短い id と動いている時間（薄く）。
fn shep_line(process: &ShepProcess, selected: bool) -> Line {
    let (glyph, style) = if process.crashed() { ("!", Style::BoldFg(LOVE)) } else { ("●", Style::Fg(FOAM)) };
    let mut segs = vec![Seg::new(glyph, style), Seg::new(format!(" {}", process.label()), Style::Plain)];
    segs.extend(process.feature_short_id.as_ref().map(|id| Seg::new(format!(" {id}"), Style::Dim)));
    segs.extend(process.uptime_ms.map(|ms| Seg::new(format!(" {}", uptime(ms)), Style::Dim)));
    Line::new(segs, selected)
}

fn picker_lines(picker: &Picker) -> Vec<Line> {
    let mut lines = vec![text_line("New workspace", Style::Bold)];
    if picker.loading {
        lines.push(text_line("(loading...)", Style::Dim));
    }
    for (i, project) in picker.projects.iter().enumerate() {
        let segs = vec![Seg::new(project.name.as_str(), Style::Plain), Seg::new(format!(" {}", project.path.display()), Style::Dim)];
        lines.push(Line::new(segs, i == picker.selected));
    }
    lines
}

impl Draw for View {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        match self.screen() {
            Screen::Collapsed => vec![blank(cols, Some(PANEL)); rows],
            Screen::Picker { hint, picker } => {
                let header: Vec<Line> = hint.map(|hint| text_line(hint, Style::Dim)).into_iter().collect();
                let body = picker_lines(picker);
                // 選択中のプロジェクトは、題名と読み込み中の行のあとに並ぶ
                let selected = (!picker.projects.is_empty()).then(|| picker.selected + body.len() - picker.projects.len());
                draw_list(&header, &body, selected, rows, cols, Some(PANEL))
            }
            Screen::List { hint, order, agents, shep, selected } => {
                let mut header: Vec<Line> = hint.map(|hint| text_line(hint, Style::Dim)).into_iter().collect();
                header.push(order_line(order));
                let mut body: Vec<Line> =
                    agents.iter().enumerate().map(|(i, (agent, current))| agent_line(agent, *current, selected == Some(i))).collect();
                if body.is_empty() {
                    body.push(text_line("(no agents)", Style::Dim));
                }
                // 並びは core の `View::body` と同じ（見出しのあとに shep の行）
                if !shep.is_empty() {
                    body.push(shep_title_line());
                    let first = body.len();
                    body.extend(shep.iter().enumerate().map(|(i, process)| shep_line(process, selected == Some(first + i))));
                }
                draw_list(&header, &body, selected, rows, cols, Some(PANEL))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::agent;

    fn text(line: &Line) -> String {
        line.segs.iter().map(|seg| seg.text.clone()).collect()
    }

    #[test]
    fn a_line_shows_the_state_the_branch_the_end_of_the_path_and_the_session_unless_it_is_the_current_one() {
        let mut a = agent("far", 1, 7, AgentState::Blocked);
        a.branch = None;
        a.cwd = "/work/some/proj".into();
        assert_eq!(text(&agent_line(&a, true, false)), "! - proj");
        assert_eq!(text(&agent_line(&a, false, false)), "! - proj far");
        a.branch = Some(String::new());
        assert_eq!(text(&agent_line(&a, true, false)), "! - proj", "an empty branch is shown as `-` too");
        a.cwd = "/".into();
        assert_eq!(text(&agent_line(&a, true, false)), "! -", "a path with no name adds nothing");
    }

    #[test]
    fn the_title_comes_first_and_the_branch_and_the_place_follow_it_dimly() {
        let mut a = agent("g", 1, 7, AgentState::Working);
        a.title = "⠋ Fix the login bug".into();
        let line = agent_line(&a, true, false);
        assert_eq!(text(&line), "● Fix the login bug wt/7 proj7");
        assert!(line.segs[2..].iter().all(|seg| seg.style == Style::Dim));
        a.title = "claude".into();
        assert_eq!(text(&agent_line(&a, true, false)), "● wt/7 proj7", "a command string is not a title");
        a.title = "✳ Fix".into();
        a.branch = None;
        assert_eq!(text(&agent_line(&a, true, false)), "● Fix proj7");
    }

    #[test]
    fn a_shep_line_shows_the_state_the_name_the_short_id_and_the_uptime() {
        let mut process: ShepProcess = serde_json::from_str(
            r#"{"kind":"feature-agent","pid":3,"state":"running","featureName":"Sidebar","featureShortId":"c07c088e","uptimeMs":75391}"#,
        )
        .unwrap();
        let line = shep_line(&process, false);
        assert_eq!(text(&line), "● Sidebar c07c088e 1m");
        assert!(line.segs[0].style == Style::Fg(FOAM));
        assert!(line.segs[2..].iter().all(|seg| seg.style == Style::Dim));
        process.state = "crashed".into();
        process.uptime_ms = None;
        process.feature_short_id = None;
        let line = shep_line(&process, true);
        assert_eq!(text(&line), "! Sidebar");
        assert!(line.segs[0].style == Style::BoldFg(LOVE));
        assert!(line.selected);
    }

    #[test]
    fn the_order_line_names_the_order() {
        assert_eq!(text(&order_line(Order::Priority)), "order: priority ⇅");
        assert_eq!(text(&order_line(Order::Grouped)), "order: grouped ⇅");
    }
}
