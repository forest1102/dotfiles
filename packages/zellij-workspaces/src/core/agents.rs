//! 一覧の Claude（`Observation`）と、そこから作る表示とタブの印。一覧は `core::survey` が Zellij に問って作る。

use std::collections::BTreeMap;
use std::path::PathBuf;

use anodized::spec;
use serde::Deserialize;
use zellij_plugin_kit::core::badges::Badges;

pub use super::detect::Evidence;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum AgentState {
    Working,
    Blocked,
    Idle,
    /// 画面から状態を決められなかった（規則に当たらない、読めない画面など）。
    #[default]
    Unknown,
}

impl AgentState {
    pub fn glyph(self) -> &'static str {
        match self {
            Self::Working => "●",
            Self::Blocked => "!",
            Self::Idle => "○",
            Self::Unknown => "?",
        }
    }
}

/// Zellij の中で動いている Claude のペイン 1 つ分。ペインとタブの ID は、その Zellij のセッションの中でだけ有効。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Observation {
    pub zellij_session: String,
    pub tab_id: u64,
    pub tab_name: String,
    pub pane_id: u32,
    pub cwd: PathBuf,
    pub state: AgentState,
    pub title: String,
    /// この画面の判定の確かさ（`Evidence::Skip` は、状態を変えない画面）。
    pub evidence: Evidence,
    /// 作業中から、証拠のない待機に変わりかけて、1 回だけ作業中のまま据え置いた（`settle`）。
    pub held: bool,
}

/// 今回の判定を、前の一覧（同じセッションの同じペイン）で落ち着かせる。herdr の判定の後段に合わせる:
/// - 状態を変えない画面（transcript の表示など）は、前の状態のまま。前がなければ `Unknown`。
/// - 作業中から、画面に証拠のない待機へは、続けて 2 回そう見えたときだけ移る（1 回目は作業中のまま据え置く）。
///   herdr は 0.1 秒おきに 3 回確かめる（上限 0.7 秒）。こちらは 2 秒ごとに問うので、1 回の据え置きにする。
///
/// `previous` は、直前の問い合わせの一覧であること（古い一覧で据え置かない）。
pub fn settle(previous: &[Observation], next: Vec<Observation>) -> Vec<Observation> {
    next.into_iter()
        .map(|mut seen| {
            let before = previous.iter().find(|p| p.zellij_session == seen.zellij_session && p.pane_id == seen.pane_id);
            seen.held = false;
            match (seen.evidence, before) {
                (Evidence::Skip, Some(before)) => seen.state = before.state,
                (Evidence::Plain, Some(before))
                    if seen.state == AgentState::Idle && before.state == AgentState::Working && !before.held =>
                {
                    seen.state = AgentState::Working;
                    seen.held = true;
                }
                _ => {}
            }
            seen
        })
        .collect()
}

/// 印の `source`。外から `workspaces-badges` で送られる印と区別する。
pub const SOURCE: &str = "agents";

/// 今のセッションの Claude か。セッションの名前がまだ分からないうちは、どれも今のセッションとして数える。
pub fn in_group(agent: &Observation, session: Option<&str>) -> bool {
    session.is_none_or(|me| agent.zellij_session == me)
}

#[spec(ensures: |ref text| text.is_empty() == (working == 0 && blocked == 0))]
fn badge_text(working: usize, blocked: usize) -> String {
    let working = (working > 0).then(|| format!("{working}●"));
    let blocked = (blocked > 0).then(|| format!("{blocked}!"));
    [working, blocked].into_iter().flatten().collect::<Vec<_>>().join(" ")
}

fn urgency(state: AgentState) -> u8 {
    match state {
        AgentState::Blocked => 3,
        AgentState::Working => 2,
        AgentState::Idle => 1,
        AgentState::Unknown => 0,
    }
}

fn count(agents: &[&Observation], state: AgentState) -> usize {
    agents.iter().filter(|agent| agent.state == state).count()
}

/// いちばん急ぐ状態（`Blocked`、`Working`、`Idle`、`Unknown` の順）。1 つもなければ `None`。
pub fn most_urgent(states: impl IntoIterator<Item = AgentState>) -> Option<AgentState> {
    states.into_iter().max_by_key(|state| urgency(*state))
}

/// 今のセッションのタブごとの、いちばん急ぐ Claude の状態。Claude のいないタブは入らない。
pub fn tab_states(agents: &[Observation], session: Option<&str>) -> BTreeMap<u64, AgentState> {
    let mut states: BTreeMap<u64, Vec<AgentState>> = BTreeMap::new();
    for agent in agents.iter().filter(|agent| in_group(agent, session)) {
        states.entry(agent.tab_id).or_default().push(agent.state);
    }
    states.into_iter().filter_map(|(tab_id, states)| most_urgent(states).map(|state| (tab_id, state))).collect()
}

/// 今のセッションの Claude から作る、タブごとの印（いちばん急ぐ Claude の記号）とバーの右端の文字。
#[spec(
    ensures: |ref out| [
        out.source == SOURCE,
        out.tabs.keys().all(|id| agents.iter().any(|agent| in_group(agent, session) && agent.tab_id == *id)),
        out.tabs.iter().all(|(id, glyph)| {
            let mine = || agents.iter().filter(|agent| in_group(agent, session) && agent.tab_id == *id);
            let top = mine().map(|agent| urgency(agent.state)).max();
            mine().any(|agent| agent.state.glyph() == glyph && Some(urgency(agent.state)) == top)
        }),
        !agents.iter().any(|agent| in_group(agent, session)) || !out.tabs.is_empty(),
    ],
)]
pub fn badges(agents: &[Observation], session: Option<&str>) -> Badges {
    let current: Vec<&Observation> = agents.iter().filter(|agent| in_group(agent, session)).collect();
    Badges {
        source: SOURCE.to_string(),
        tabs: tab_states(agents, session).into_iter().map(|(tab_id, state)| (tab_id, state.glyph().to_string())).collect(),
        bar: badge_text(count(&current, AgentState::Working), count(&current, AgentState::Blocked)),
    }
}

/// コマンドのペインでタイトルがコマンドの文字列のまま（`claude`、`agentctl run-claude …`）のときと、作業の名前がない既定のタイトルは `None`。
#[spec(
    ensures: |ref title| title.as_deref().is_none_or(|title| {
        let first = title.chars().next();
        first.is_some_and(|c| !c.is_whitespace() && !is_status_mark(c)) && title == title.trim_end()
    }),
)]
pub fn work_title(raw: &str) -> Option<String> {
    let title = raw.trim_start_matches(|c: char| c.is_whitespace() || is_status_mark(c)).trim_end();
    let command = title.split_whitespace().next().and_then(|word| word.rsplit('/').next());
    let is_command = matches!(command, Some("claude" | "agentctl"));
    (!title.is_empty() && !is_command && title != "Claude Code").then(|| title.to_string())
}

/// タイトルの先頭に付く、Claude Code の状態の記号（待機中の `✳`、作業中のスピナー）。
fn is_status_mark(c: char) -> bool {
    matches!(c, '✳' | '✻' | '✽' | '✶' | '✢' | '·') || ('\u{2800}'..='\u{28FF}').contains(&c)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn agent(session: &str, tab_id: u64, pane_id: u32, state: AgentState) -> Observation {
        Observation {
            zellij_session: session.into(),
            tab_id,
            tab_name: format!("tab{tab_id}"),
            pane_id,
            cwd: format!("/work/proj{pane_id}").into(),
            state,
            title: String::new(),
            ..Observation::default()
        }
    }

    fn seen(pane_id: u32, state: AgentState, evidence: Evidence) -> Observation {
        Observation { evidence, ..agent("g", 1, pane_id, state) }
    }

    #[test]
    fn a_screen_that_does_not_update_the_state_keeps_the_last_one_of_the_same_pane() {
        let previous = [seen(1, AgentState::Blocked, Evidence::Visible), seen(2, AgentState::Working, Evidence::Visible)];
        let next = vec![seen(1, AgentState::Unknown, Evidence::Skip), seen(3, AgentState::Unknown, Evidence::Skip)];
        let settled = settle(&previous, next);
        assert_eq!(settled[0].state, AgentState::Blocked, "the transcript viewer keeps the pane blocked");
        assert_eq!(settled[1].state, AgentState::Unknown, "a pane seen for the first time has nothing to keep");
    }

    #[test]
    fn working_turns_into_idle_without_evidence_only_when_the_next_look_agrees() {
        let working = [seen(1, AgentState::Working, Evidence::Visible)];
        let first = settle(&working, vec![seen(1, AgentState::Idle, Evidence::Plain)]);
        assert_eq!((first[0].state, first[0].held), (AgentState::Working, true), "held for one more look");
        let second = settle(&first, vec![seen(1, AgentState::Idle, Evidence::Plain)]);
        assert_eq!((second[0].state, second[0].held), (AgentState::Idle, false), "then it is idle");
        let back = settle(&first, vec![seen(1, AgentState::Working, Evidence::Visible)]);
        assert_eq!((back[0].state, back[0].held), (AgentState::Working, false));
    }

    #[test]
    fn idle_or_blocked_that_shows_on_the_screen_is_taken_at_once() {
        let working = [seen(1, AgentState::Working, Evidence::Visible)];
        assert_eq!(settle(&working, vec![seen(1, AgentState::Idle, Evidence::Visible)])[0].state, AgentState::Idle);
        assert_eq!(settle(&working, vec![seen(1, AgentState::Blocked, Evidence::Plain)])[0].state, AgentState::Blocked);
        // 前の一覧がなければ（タブが前に出た直後など）、待たない
        assert_eq!(settle(&[], vec![seen(1, AgentState::Idle, Evidence::Plain)])[0].state, AgentState::Idle);
    }

    #[test]
    fn counts_skip_zero_items() {
        assert_eq!(
            (badge_text(0, 0), badge_text(2, 0), badge_text(0, 1), badge_text(2, 1)),
            (String::new(), "2●".into(), "1!".into(), "2● 1!".into())
        );
    }

    #[test]
    fn a_tab_shows_its_most_urgent_agent_and_the_bar_counts_the_current_group() {
        let agents = [
            agent("g1", 2, 7, AgentState::Working),
            agent("g1", 2, 8, AgentState::Blocked),
            agent("g1", 3, 9, AgentState::Idle),
            agent("g1", 4, 10, AgentState::Unknown),
            agent("far", 2, 1, AgentState::Blocked),
        ];

        let badges = badges(&agents, Some("g1"));

        assert_eq!(badges.source, SOURCE);
        assert_eq!(badges.tabs, BTreeMap::from([(2, "!".to_string()), (3, "○".to_string()), (4, "?".to_string())]));
        assert_eq!(badges.bar, "1● 1!");
    }

    #[test]
    fn with_no_session_name_yet_every_agent_counts_and_with_nothing_to_show_the_message_clears() {
        let agents = [agent("a", 1, 1, AgentState::Working), agent("b", 2, 2, AgentState::Working)];
        assert_eq!(badges(&agents, None).bar, "2●");
        assert!(badges(&[], None).is_clear());
    }

    #[test]
    fn the_work_title_loses_the_status_mark_and_the_spinner() {
        for (raw, shown) in [
            ("✳ Fix the login bug", "Fix the login bug"),
            ("⠋ Fix the login bug", "Fix the login bug"),
            ("⠙  ✳  日本語の作業 ", "日本語の作業"),
            ("Fix the login bug", "Fix the login bug"),
        ] {
            assert_eq!(work_title(raw).as_deref(), Some(shown), "{raw}");
        }
    }

    #[test]
    fn a_title_that_is_only_the_command_or_nothing_is_not_shown() {
        for raw in [
            "",
            "  ",
            "✳",
            "⠋ ",
            "claude",
            "claude --continue",
            "agentctl run-claude --cwd /w -- --resume",
            "/nix/store/x/bin/claude",
            "✳ Claude Code",
        ] {
            assert_eq!(work_title(raw), None, "{raw:?}");
        }
    }
}
