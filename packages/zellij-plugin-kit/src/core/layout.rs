use std::collections::BTreeMap;

use anodized::spec;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabRef {
    pub position: usize,
    pub tab_id: u64,
    pub name: String,
    pub active: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PaneRef {
    pub id: u32,
    pub is_plugin: bool,
    pub is_focused: bool,
    pub is_suppressed: bool,
    pub is_floating: bool,
    pub exited: bool,
    /// レイアウト上の位置（左上が最小）。タブの「最初のペイン」を決めるのに使う。
    pub x: usize,
    pub y: usize,
    pub title: String,
    pub terminal_command: Option<String>,
    pub plugin_url: Option<String>,
}

pub struct TabsUpdate {
    pub changed: bool,
    pub successor: Option<TabRef>,
}

#[spec(
    ensures: |ref next| [
        next.is_none_or(|id| id != closing && alive(id)),
        mru.iter().find(|id| **id != closing && alive(**id)).is_none_or(|recent| *next == Some(*recent)),
    ],
)]
/// 閉じる（消える）タブの次に見るタブ。最近使った順で残っているもの、なければ左隣、なければ最初。
pub fn successor_id(closing: u64, mru: &[u64], old_tabs: &[TabRef], alive: impl Fn(u64) -> bool) -> Option<u64> {
    if let Some(id) = mru.iter().copied().find(|id| *id != closing && alive(*id)) {
        return Some(id);
    }
    let position = old_tabs.iter().find(|t| t.tab_id == closing)?.position;
    let others = || old_tabs.iter().filter(|t| t.tab_id != closing && alive(t.tab_id));
    position
        .checked_sub(1)
        .and_then(|left| others().find(|t| t.position == left))
        .or_else(|| others().min_by_key(|t| t.position))
        .map(|t| t.tab_id)
}

#[derive(Debug, Default)]
pub struct Layout {
    pub session: Option<String>,
    pub own_id: Option<u32>,
    pub tabs: Vec<TabRef>,
    pub panes: BTreeMap<usize, Vec<PaneRef>>,
    pub panes_seen: bool,
    pub mru: Vec<u64>,
    /// 現在時刻（UNIX 秒）。host がイベントごとに更新する。
    pub now: u64,
}

impl Layout {
    pub fn set_panes(&mut self, panes: BTreeMap<usize, Vec<PaneRef>>) -> bool {
        let changed = !self.panes_seen || self.panes != panes;
        self.panes = panes;
        self.panes_seen = true;
        changed
    }

    #[spec(
        ensures: [
            self.mru.iter().all(|id| self.tab(*id).is_some()),
            self.mru.iter().collect::<std::collections::BTreeSet<_>>().len() == self.mru.len(),
            self.tabs.iter().find(|t| t.active).is_none_or(|t| self.mru.first() == Some(&t.tab_id)),
        ],
    )]
    pub fn set_tabs(&mut self, tabs: Vec<TabRef>) -> TabsUpdate {
        let old = std::mem::replace(&mut self.tabs, tabs);
        let changed = old != self.tabs;
        let active = |tabs: &[TabRef]| tabs.iter().find(|t| t.active).map(|t| t.tab_id);
        let exists = |tabs: &[TabRef], id: u64| tabs.iter().any(|t| t.tab_id == id);
        let successor = active(&old).filter(|id| !exists(&self.tabs, *id)).and_then(|vanished| {
            let next = successor_id(vanished, &self.mru, &old, |id| exists(&self.tabs, id))?;
            self.tabs.iter().find(|t| t.tab_id == next).cloned()
        });
        let ids: Vec<u64> = self.tabs.iter().map(|t| t.tab_id).collect();
        self.mru.retain(|id| ids.contains(id));
        if let Some(now_active) = active(&self.tabs) {
            self.mru.retain(|id| *id != now_active);
            self.mru.insert(0, now_active);
        }
        TabsUpdate { changed, successor }
    }

    pub fn tab(&self, id: u64) -> Option<&TabRef> {
        self.tabs.iter().find(|t| t.tab_id == id)
    }

    pub fn terminal_pane(&self, id: u32) -> Option<(usize, &PaneRef)> {
        self.panes.iter().find_map(|(position, panes)| panes.iter().find(|p| !p.is_plugin && p.id == id).map(|p| (*position, p)))
    }

    pub fn own_pane(&self) -> Option<&PaneRef> {
        let own = self.own_id?;
        self.panes.values().flatten().find(|p| p.is_plugin && p.id == own)
    }

    pub fn own_position(&self) -> Option<usize> {
        let own = self.own_id?;
        self.panes.iter().find(|(_, panes)| panes.iter().any(|p| p.is_plugin && p.id == own)).map(|(position, _)| *position)
    }

    /// 自分のタブがアクティブか。位置が分からないうちはアクティブとみなす。
    pub fn is_active_tab(&self) -> bool {
        match self.own_position() {
            Some(position) => self.tabs.iter().find(|t| t.position == position).is_none_or(|t| t.active),
            None => true,
        }
    }

    pub fn focused_terminal(&self) -> Option<u32> {
        let position = self.own_position()?;
        self.panes.get(&position)?.iter().find(|p| p.is_focused && !p.is_plugin).map(|p| p.id)
    }

    pub fn siblings(&self, url_ends_with: &str) -> Vec<u32> {
        let own = self.own_id;
        self.panes
            .values()
            .flatten()
            .filter(|p| p.is_plugin && !p.is_suppressed && !p.is_floating && Some(p.id) != own)
            .filter(|p| p.plugin_url.as_deref().is_some_and(|u| u.ends_with(url_ends_with)))
            .map(|p| p.id)
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{panes, plugin, tab, tabs, terminal};

    #[test]
    fn closing_a_tab_goes_to_the_most_recent_other_tab_then_the_left_neighbour_then_the_first() {
        let mut layout = Layout::default();
        for active in [1, 3, 2] {
            layout.set_tabs(tabs(active));
        }
        assert_eq!(layout.mru, [2, 3, 1]);
        assert_eq!(successor_id(2, &layout.mru, &layout.tabs, |id| id != 2), Some(3));
        assert_eq!(successor_id(3, &[3], &tabs(3), |id| id != 3), Some(2));
        assert_eq!(successor_id(1, &[1], &tabs(1), |id| id != 1), Some(2));
        assert_eq!(successor_id(1, &[1], &[tab(0, 1, "t1", true)], |id| id != 1), None);
        assert_eq!(successor_id(2, &[2, 3, 1], &tabs(2), |id| id == 1), Some(1));
    }

    #[test]
    fn the_recency_order_follows_the_active_tab_and_drops_vanished_tabs() {
        let mut layout = Layout::default();
        for active in [1, 2, 3, 2] {
            layout.set_tabs(tabs(active));
        }
        assert_eq!(layout.mru, [2, 3, 1]);
        layout.set_tabs(vec![tab(0, 1, "t1", false), tab(1, 2, "t2", true)]);
        assert_eq!(layout.mru, [2, 1]);
        assert_eq!(layout.set_tabs(vec![tab(0, 1, "t1", true)]).successor.map(|t| t.tab_id), Some(1));
    }

    #[test]
    fn a_plugin_pane_and_a_terminal_pane_with_the_same_id_are_told_apart() {
        let mut layout = Layout { own_id: Some(5), ..Layout::default() };
        let mut other_tab_plugin = plugin(5, "file:/x/a.wasm");
        other_tab_plugin.is_focused = false;
        layout.set_panes(panes(vec![(0, vec![terminal(5, 0, 0, true), other_tab_plugin]), (1, vec![terminal(6, 0, 0, false)])]));
        assert_eq!(
            layout.own_pane().map(|p| p.is_plugin),
            Some(true),
            "the sidebar itself is the plugin pane, not the terminal with the same id"
        );
        assert_eq!(layout.own_position(), Some(0));
        assert_eq!(layout.terminal_pane(5).map(|(position, p)| (position, p.is_plugin)), Some((0, false)));
        assert_eq!(layout.terminal_pane(6).map(|(position, _)| position), Some(1));
        assert!(layout.terminal_pane(7).is_none());
        assert_eq!(layout.focused_terminal(), Some(5), "the focused terminal of the sidebar's own tab");
    }

    #[test]
    fn the_position_of_the_sidebar_is_the_tab_of_its_plugin_pane_not_of_a_terminal_with_the_same_id() {
        let mut layout = Layout { own_id: Some(5), ..Layout::default() };
        layout.set_panes(panes(vec![(0, vec![terminal(5, 0, 0, true)]), (1, vec![plugin(5, "file:/x/a.wasm")])]));
        assert_eq!(layout.own_position(), Some(1));
    }

    #[test]
    fn setting_the_same_panes_again_is_not_a_change() {
        let mut layout = Layout::default();
        assert!(layout.set_panes(panes(vec![])), "the first ones always count");
        assert!(!layout.set_panes(panes(vec![])));
        assert!(layout.set_panes(panes(vec![(0, vec![terminal(1, 0, 0, false)])])));
        assert!(!layout.set_panes(panes(vec![(0, vec![terminal(1, 0, 0, false)])])));
        assert!(layout.set_panes(panes(vec![(0, vec![terminal(1, 0, 0, true)])])));
    }

    #[test]
    fn sibling_sidebars_are_the_other_tiled_visible_panes_of_the_same_plugin() {
        let mut layout = Layout { own_id: Some(1), ..Layout::default() };
        let url = "file:/x/zellij-workspaces.wasm";
        let suppressed = PaneRef { is_suppressed: true, ..plugin(4, url) };
        let floating = PaneRef { is_floating: true, ..plugin(5, url) };
        layout.set_panes(panes(vec![
            (0, vec![plugin(1, url), plugin(2, url), plugin(3, "file:/x/other.wasm"), terminal(7, 0, 0, false)]),
            (1, vec![plugin(8, url), suppressed, floating]),
        ]));
        assert_eq!(layout.siblings("zellij-workspaces.wasm"), [2, 8]);
    }
}
