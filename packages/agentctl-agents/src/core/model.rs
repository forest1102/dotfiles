use agentctl_types::{AgentState, Observation};
use anodized::spec;
use serde::{Deserialize, Serialize};
use zellij_plugin_kit::core::layout::Layout;

#[derive(Debug, Default)]
pub struct Model {
    pub layout: Layout,
    pub agents: Vec<Observation>,
}

impl Model {
    pub fn in_current_group(&self, agent: &Observation) -> bool {
        self.layout.session.as_deref().is_none_or(|me| agent.zellij_session == me)
    }
}

/// 一覧の並べ方。全タブの view で共有するので、`/cache/order` に保存する（host）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Order {
    #[default]
    Grouped,
    Priority,
}

impl Order {
    pub fn toggled(self) -> Order {
        match self {
            Order::Grouped => Order::Priority,
            Order::Priority => Order::Grouped,
        }
    }
}

fn attention(state: AgentState) -> u8 {
    match state {
        AgentState::Blocked => 0,
        AgentState::Idle => 1,
        AgentState::Working => 2,
        AgentState::Unknown => 3,
    }
}

fn listed_at(agents: &[Observation], row: &Observation) -> usize {
    agents.iter().position(|agent| std::ptr::eq(agent, row)).unwrap_or(usize::MAX)
}

#[spec(
    ensures: |ref rows| [
        rows.len() == agents.len(),
        order != Order::Grouped || rows.iter().zip(agents).all(|(row, agent)| std::ptr::eq(*row, agent)),
        order != Order::Priority
            || rows.windows(2).all(|pair| {
                (attention(pair[0].state), listed_at(agents, pair[0])) < (attention(pair[1].state), listed_at(agents, pair[1]))
            }),
    ],
)]
pub fn sorted(agents: &[Observation], order: Order) -> Vec<&Observation> {
    let mut sorted: Vec<&Observation> = agents.iter().collect();
    if order == Order::Priority {
        sorted.sort_by_key(|agent| attention(agent.state));
    }
    sorted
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
    use crate::testing::agent;

    #[test]
    fn priority_goes_blocked_idle_working_unknown_and_keeps_the_listed_order_within_a_rank() {
        let agents: Vec<Observation> =
            [AgentState::Unknown, AgentState::Working, AgentState::Idle, AgentState::Blocked, AgentState::Working, AgentState::Blocked]
                .into_iter()
                .zip(1..)
                .map(|(state, pane)| agent("g", 1, pane, state))
                .collect();
        let panes = |order| sorted(&agents, order).iter().map(|a| a.pane_id).collect::<Vec<_>>();
        assert_eq!(panes(Order::Priority), [4, 6, 3, 2, 5, 1]);
        assert_eq!(panes(Order::Grouped), [1, 2, 3, 4, 5, 6]);
        assert!(sorted(&[], Order::Priority).is_empty());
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
