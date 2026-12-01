use std::collections::BTreeMap;

use agentctl_types::{AgentState, Observation};
use anodized::spec;
use zellij_plugin_kit::core::badges::Badges;

use super::model::Model;

pub const SOURCE: &str = "agents";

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

#[spec(
    ensures: |ref out| [
        out.source == SOURCE,
        out.tabs.keys().all(|id| model.agents.iter().any(|agent| model.in_current_group(agent) && agent.tab_id == *id)),
        out.tabs.iter().all(|(id, glyph)| {
            let mine = || model.agents.iter().filter(|agent| model.in_current_group(agent) && agent.tab_id == *id);
            let top = mine().map(|agent| urgency(agent.state)).max();
            mine().any(|agent| agent.state.glyph() == glyph && Some(urgency(agent.state)) == top)
        }),
        !model.agents.iter().any(|agent| model.in_current_group(agent)) || !out.tabs.is_empty(),
    ],
)]
pub fn badges(model: &Model) -> Badges {
    let current: Vec<&Observation> = model.agents.iter().filter(|agent| model.in_current_group(agent)).collect();
    let mut worst: BTreeMap<u64, AgentState> = BTreeMap::new();
    for agent in &current {
        let entry = worst.entry(agent.tab_id).or_insert(agent.state);
        if urgency(agent.state) > urgency(*entry) {
            *entry = agent.state;
        }
    }
    Badges {
        source: SOURCE.to_string(),
        tabs: worst.into_iter().map(|(tab_id, state)| (tab_id, state.glyph().to_string())).collect(),
        bar: badge_text(count(&current, AgentState::Working), count(&current, AgentState::Blocked)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::agent;

    #[test]
    fn counts_skip_zero_items() {
        assert_eq!(
            (badge_text(0, 0), badge_text(2, 0), badge_text(0, 1), badge_text(2, 1)),
            (String::new(), "2●".into(), "1!".into(), "2● 1!".into())
        );
    }

    #[test]
    fn a_tab_shows_its_most_urgent_agent_and_the_bar_counts_the_current_group() {
        let mut model = Model::default();
        model.layout.session = Some("g1".into());
        model.agents = vec![
            agent("g1", 2, 7, AgentState::Working),
            agent("g1", 2, 8, AgentState::Blocked),
            agent("g1", 3, 9, AgentState::Idle),
            agent("g1", 4, 10, AgentState::Unknown),
            agent("far", 2, 1, AgentState::Blocked),
        ];

        let badges = badges(&model);

        assert_eq!(badges.source, SOURCE);
        assert_eq!(badges.tabs, BTreeMap::from([(2, "!".to_string()), (3, "○".to_string()), (4, "?".to_string())]));
        assert_eq!(badges.bar, "1● 1!");
    }

    #[test]
    fn with_no_session_name_yet_every_agent_counts_and_with_nothing_to_show_the_message_clears() {
        let model =
            Model { agents: vec![agent("a", 1, 1, AgentState::Working), agent("b", 2, 2, AgentState::Working)], ..Model::default() };
        assert_eq!(badges(&model).bar, "2●");
        assert!(badges(&Model::default()).is_clear());
    }
}
