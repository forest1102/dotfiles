use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

/// 送る側と受ける側が同じ型を使うので、形が食い違わない。
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Badges {
    pub source: String,
    pub tabs: BTreeMap<u64, String>,
    pub bar: String,
}

impl Badges {
    /// `tabs` と `bar` がどちらも空なら、受け手はこの `source` の分を消す。
    pub fn is_clear(&self) -> bool {
        self.tabs.is_empty() && self.bar.is_empty()
    }
}

pub const PIPE: &str = "workspaces-badges";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_message_with_only_the_source_clears_it_and_a_message_with_marks_does_not() {
        let only_source: Badges = serde_json::from_str(r#"{"source":"agents"}"#).unwrap();
        assert!(only_source.is_clear());
        assert!(!Badges { source: "a".into(), bar: "1●".into(), ..Badges::default() }.is_clear());
        assert!(!Badges { source: "a".into(), tabs: [(1, "!".to_string())].into(), ..Badges::default() }.is_clear());
    }
}
