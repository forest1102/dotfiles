use std::collections::BTreeMap;
use std::path::PathBuf;

use anodized::spec;

use zellij_plugin_kit::core::layout::{Layout, TabRef};

use super::badges::BadgeBoard;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub name: String,
    pub current: bool,
    pub exited: bool,
}

/// グループ名の最大の長さ。Zellij のソケットのパスに入るため、長すぎると作れない。
pub const MAX_GROUP_NAME: usize = 48;

#[spec(
    ensures: |ref result| [
        result.is_err()
            || (!name.is_empty()
                && name == name.trim()
                && !name.starts_with('-')
                && !name.contains(['/', '\\'])
                && name.chars().count() <= MAX_GROUP_NAME),
        !(name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
            && !name.is_empty()
            && !name.starts_with('-')
            && name.chars().count() <= MAX_GROUP_NAME)
            || result.is_ok(),
        result.as_ref().err().is_none_or(|reason| reason.starts_with("invalid group name: ")),
    ],
)]
pub fn validate_group_name(name: &str) -> Result<(), String> {
    let invalid = |reason: &str| Err(format!("invalid group name: {reason}"));
    if name.trim().is_empty() {
        return invalid("empty");
    }
    if name != name.trim() {
        return invalid("leading or trailing spaces");
    }
    if name.starts_with('-') {
        return invalid("starts with `-`");
    }
    if name.contains(|c: char| c.is_control() || c == '/' || c == '\\') {
        return invalid("contains `/`, `\\` or a control character");
    }
    if name.chars().count() > MAX_GROUP_NAME {
        return invalid("too long");
    }
    Ok(())
}

#[derive(Debug, Default)]
pub struct Model {
    pub layout: Layout,
    pub groups: Vec<Group>,
    pub other_tabs: BTreeMap<String, Vec<TabRef>>,
    pub repos: BTreeMap<u64, PathBuf>,
    pub badges: BadgeBoard,
}

#[spec(
    ensures: |ref groups| [
        groups.len() <= output.lines().count(),
        groups.iter().all(|group| !group.name.is_empty() && !group.name.contains(char::is_whitespace)),
        groups.iter().all(|group| me != Some(group.name.as_str()) || group.current),
    ],
)]
pub fn parse_sessions(output: &str, me: Option<&str>) -> Vec<Group> {
    output
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            let name = line.split(" [").next()?.split_whitespace().next()?;
            Some(Group { name: name.to_string(), current: line.contains("(current)") || me == Some(name), exited: line.contains("EXITED") })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_names_are_accepted_and_a_name_that_breaks_a_rule_is_refused() {
        for name in ["dev", "my project", "a_b.c", "日本語", &"a".repeat(MAX_GROUP_NAME)] {
            assert_eq!(validate_group_name(name), Ok(()), "{name:?}");
        }
        for name in ["", "  ", " dev", "dev ", "-dev", "a/b", "a\\b", "a\nb", &"a".repeat(MAX_GROUP_NAME + 1)] {
            assert!(validate_group_name(name).is_err(), "{name:?}");
        }
        assert_eq!(validate_group_name("-x"), Err("invalid group name: starts with `-`".to_string()));
    }

    #[test]
    fn sessions_are_read_with_their_current_and_exited_marks() {
        let out = "alpha [Created 1m 28s ago] (current)\nbeta [Created 2h ago] (EXITED - attach to resurrect)\ngamma [Created 3s ago]\n\n";
        let groups = parse_sessions(out, None);
        let marks: Vec<(&str, bool, bool)> = groups.iter().map(|g| (g.name.as_str(), g.current, g.exited)).collect();
        assert_eq!(marks, [("alpha", true, false), ("beta", false, true), ("gamma", false, false)]);
        assert!(parse_sessions("g [Created 1m ago]", Some("g"))[0].current);
        assert!(parse_sessions("", None).is_empty());
    }
}
