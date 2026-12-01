use agentctl_types::{AgentState, Observation};
use anodized::spec;
use serde::Serialize;

/// セッション名の最大の長さ。ソケットのパスに入るため、長すぎると Zellij が作れない。
pub const MAX_NAME_LEN: usize = 48;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionInfo {
    pub name: String,
    pub current: bool,
    pub exited: bool,
}

/// `zellij list-sessions --no-formatting` の出力。1 行が 1 セッション:
/// `<name> [Created 2s ago]`、あとに `(EXITED - attach to resurrect)` や `(current)` が付く。
pub fn parse_sessions(text: &str) -> Vec<SessionInfo> {
    text.lines()
        .filter(|line| !line.trim().is_empty())
        .map(|line| {
            let name = line.split(" [").next().unwrap_or(line).trim();
            SessionInfo { name: name.to_string(), current: line.contains("(current)"), exited: line.contains("EXITED") }
        })
        .collect()
}

/// 新しいグループの名前。`zellij attach` の引数に素のまま渡るため、`-` 始まりは受けない。
#[spec(
    ensures: |ref out| out.is_err() || [
        // `zellij attach` の引数に素のまま渡しても、別の引数や不正なソケットのパスにならない
        !name.starts_with('-'),
        !name.contains(|c: char| c.is_control() || c == '/' || c == '\\'),
    ].iter().all(|holds| *holds),
)]
pub fn validate_name(name: &str, existing: &[SessionInfo]) -> Result<(), String> {
    if name.trim().is_empty() {
        return Err("the group name is empty".into());
    }
    if name != name.trim() {
        return Err("the group name has leading or trailing spaces".into());
    }
    if name.starts_with('-') {
        return Err("the group name must not start with `-`".into());
    }
    if name.contains(|c: char| c.is_control() || c == '/' || c == '\\') {
        return Err("the group name must not contain control characters, `/` or `\\`".into());
    }
    if name.chars().count() > MAX_NAME_LEN {
        return Err(format!("the group name is longer than {MAX_NAME_LEN} characters"));
    }
    if existing.iter().any(|session| session.name == name) {
        return Err(format!("a group named {name} already exists"));
    }
    Ok(())
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AgentCounts {
    pub working: usize,
    pub blocked: usize,
    pub total: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct GroupInfo {
    pub name: String,
    pub current: bool,
    pub exited: bool,
    pub agents: AgentCounts,
}

#[spec(
    ensures: |ref out| [
        out.len() == sessions.len(),
        out.iter().map(|group| group.agents.total).sum::<usize>() <= observations.len(),
        out.iter().all(|group| group.agents.working + group.agents.blocked <= group.agents.total),
    ],
)]
pub fn summarize(sessions: &[SessionInfo], observations: &[Observation]) -> Vec<GroupInfo> {
    sessions
        .iter()
        .map(|session| {
            let mut agents = AgentCounts::default();
            for observation in observations.iter().filter(|observation| observation.zellij_session == session.name) {
                agents.total += 1;
                agents.working += usize::from(observation.state == AgentState::Working);
                agents.blocked += usize::from(observation.state == AgentState::Blocked);
            }
            GroupInfo { name: session.name.clone(), current: session.current, exited: session.exited, agents }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn session(name: &str) -> SessionInfo {
        SessionInfo { name: name.into(), current: false, exited: false }
    }

    #[test]
    fn a_group_name_is_accepted_only_when_it_is_safe_to_pass_to_zellij() {
        let existing = [session("taken")];
        let longest = "a".repeat(48);
        let too_long = "a".repeat(49);

        for ok in ["payments", "my group", "日本語", "v1.2_x-y", longest.as_str()] {
            assert!(validate_name(ok, &existing).is_ok(), "{ok:?}");
        }
        for bad in ["", "  ", " x", "x ", "-x", "a/b", "a\\b", "a\nb", "a\u{7f}b", too_long.as_str(), "taken"] {
            assert!(validate_name(bad, &existing).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn each_agent_is_counted_in_one_group_and_agents_of_unknown_groups_are_not_counted() {
        use agentctl_types::{AgentState, Observation};
        let observation = |session: &str, state| Observation { zellij_session: session.into(), state, ..Observation::default() };
        let observations = [
            observation("a", AgentState::Working),
            observation("a", AgentState::Blocked),
            observation("b", AgentState::Idle),
            observation("gone", AgentState::Idle),
        ];

        let groups = summarize(&[session("a"), session("b"), session("empty")], &observations);

        let counts: Vec<(usize, usize, usize)> = groups.iter().map(|g| (g.agents.working, g.agents.blocked, g.agents.total)).collect();
        assert_eq!(counts, [(1, 1, 2), (0, 0, 1), (0, 0, 0)]);
    }

    #[test]
    fn the_zellij_session_list_is_read_into_names_and_flags() {
        let text = "alpha [Created 2m ago] (current)\nbeta [Created 1h ago] (EXITED - attach to resurrect)\n\ngamma [Created 3s ago]\n";

        assert_eq!(
            parse_sessions(text),
            [
                SessionInfo { name: "alpha".into(), current: true, exited: false },
                SessionInfo { name: "beta".into(), current: false, exited: true },
                SessionInfo { name: "gamma".into(), current: false, exited: false },
            ]
        );
    }
}
