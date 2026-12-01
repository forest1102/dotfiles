use agentctl_types::{AgentState, Observation};

pub fn agent(session: &str, tab_id: u64, pane_id: u32, state: AgentState) -> Observation {
    Observation {
        zellij_session: session.into(),
        tab_id,
        tab_name: format!("tab{tab_id}"),
        pane_id,
        cwd: format!("/work/proj{pane_id}").into(),
        branch: Some(format!("wt/{pane_id}")),
        state,
        title: String::new(),
    }
}
