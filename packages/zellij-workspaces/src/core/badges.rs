use std::collections::BTreeMap;

use zellij_plugin_kit::core::badges::Badges;

#[derive(Debug, Default)]
pub struct BadgeBoard {
    by_source: BTreeMap<String, Badges>,
}

impl BadgeBoard {
    pub fn apply(&mut self, badges: Badges) -> bool {
        let source = badges.source.clone();
        if badges.is_clear() {
            return self.by_source.remove(&source).is_some();
        }
        self.by_source.insert(source, badges.clone()).as_ref() != Some(&badges)
    }

    pub fn tab(&self, tab_id: u64) -> String {
        self.by_source.values().filter_map(|b| b.tabs.get(&tab_id)).map(String::as_str).collect::<Vec<_>>().join("")
    }

    /// `source` 以外から届いたタブの印。
    pub fn tab_except(&self, tab_id: u64, source: &str) -> String {
        self.by_source.iter().filter(|(from, _)| from.as_str() != source).filter_map(|(_, b)| b.tabs.get(&tab_id)).map(String::as_str).collect::<Vec<_>>().join("")
    }

    pub fn bar(&self) -> String {
        self.by_source.values().map(|b| b.bar.as_str()).filter(|b| !b.is_empty()).collect::<Vec<_>>().join(" ")
    }
}
