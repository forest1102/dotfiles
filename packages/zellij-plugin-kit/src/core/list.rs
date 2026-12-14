use anodized::spec;

pub struct ListState<K> {
    pub selected: Option<K>,
    last_click: Option<(K, u64)>,
}

impl<K> Default for ListState<K> {
    fn default() -> Self {
        ListState { selected: None, last_click: None }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Click<K> {
    Single(K),
    Double(K),
}

pub const DOUBLE_CLICK_MS: u64 = 400;

/// 画面の 1 行が、見出しと本体のどの行か。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Shown {
    Header(usize),
    Body(usize),
}

/// 画面に出る行。見出しは常に先頭に固定し、本体は選択行が見える範囲だけを出す。`height` が 0 なら全部。
/// クリックの当たり判定と描画が、この同じ並びを使う。
#[spec(
    ensures: |ref lines| [
        height == 0 || lines.len() <= height,
        // 見出しが入る高さなら、見出しはいつも先頭に並ぶ
        (height != 0 && height < header) || lines.iter().take(header).enumerate().all(|(i, shown)| *shown == Shown::Header(i)),
        // 本体が 1 行でも入る高さなら、選択行は見える
        selected.is_none_or(|at| at >= body || (height != 0 && height <= header) || lines.contains(&Shown::Body(at))),
    ],
)]
pub fn visible(header: usize, body: usize, selected: Option<usize>, height: usize) -> Vec<Shown> {
    let room = if height == 0 { body } else { height.saturating_sub(header) };
    let start = if room >= body { 0 } else { selected.unwrap_or(0).saturating_sub(room / 2).min(body - room) };
    let mut lines: Vec<Shown> = (0..header).map(Shown::Header).collect();
    lines.extend((start..(start + room).min(body)).map(Shown::Body));
    if height > 0 {
        lines.truncate(height);
    }
    lines
}

impl<K: Clone + PartialEq> ListState<K> {
    pub fn select(&mut self, key: Option<K>) -> bool {
        let changed = self.selected != key;
        self.selected = key;
        changed
    }

    #[spec(
        ensures: keys.is_empty() || self.selected.as_ref().is_some_and(|selected| keys.contains(selected)),
    )]
    pub fn step(&mut self, keys: &[K], down: bool) -> bool {
        if keys.is_empty() {
            return false;
        }
        let current = self.selected.as_ref().and_then(|s| keys.iter().position(|k| k == s));
        let next = match (down, current) {
            (true, None) => 0,
            (true, Some(i)) => (i + 1).min(keys.len() - 1),
            (false, None) => keys.len() - 1,
            (false, Some(i)) => i.saturating_sub(1),
        };
        self.select(Some(keys[next].clone()))
    }

    #[spec(
        ensures: |ref out| match out {
            Some(Click::Single(key) | Click::Double(key)) => selectable.contains(key) && self.selected.as_ref() == Some(key),
            None => true,
        },
    )]
    pub fn click(&mut self, target: Option<K>, at_ms: u64, selectable: &[K]) -> Option<Click<K>> {
        let key = target.filter(|k| selectable.contains(k))?;
        self.selected = Some(key.clone());
        let double = matches!(&self.last_click, Some((k, at)) if *k == key && at_ms.saturating_sub(*at) <= DOUBLE_CLICK_MS);
        if double {
            self.last_click = None;
            Some(Click::Double(key))
        } else {
            self.last_click = Some((key.clone(), at_ms));
            Some(Click::Single(key))
        }
    }

    /// 前のクリックを忘れる。次のクリックは、同じ行をすぐ押してもダブルクリックにならない（間に別の操作が入ったとき）。
    pub fn forget_click(&mut self) {
        self.last_click = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_forgotten_click_does_not_make_the_next_one_a_double_click() {
        let keys = ["a"];
        let mut list = ListState::<&str>::default();
        assert_eq!(list.click(Some("a"), 1000, &keys), Some(Click::Single("a")));
        list.forget_click();
        assert_eq!(list.click(Some("a"), 1100, &keys), Some(Click::Single("a")));
        assert_eq!(list.click(Some("a"), 1200, &keys), Some(Click::Double("a")), "a click that was not forgotten still counts");
    }

    #[test]
    fn stepping_moves_within_the_list_and_clamps() {
        let keys = ["a", "b", "c"];
        let mut list = ListState::<&str>::default();
        assert!(list.step(&keys, true), "the first step down selects the first row");
        assert_eq!(list.selected, Some("a"));
        list.step(&keys, true);
        list.step(&keys, true);
        assert!(!list.step(&keys, true));
        assert_eq!(list.selected, Some("c"));
        assert!(list.step(&keys, false));
        assert_eq!(list.selected, Some("b"));
        let mut from_nothing = ListState::<&str>::default();
        from_nothing.step(&keys, false);
        assert_eq!(from_nothing.selected, Some("c"), "the first step up selects the last row");
        assert!(!from_nothing.step(&[], true));
    }

    #[test]
    fn a_second_click_on_the_same_row_in_time_is_a_double_click() {
        let mut list = ListState::<&str>::default();
        let keys = ["a", "b"];
        assert_eq!(list.click(Some("a"), 1000, &keys), Some(Click::Single("a")));
        assert_eq!(list.click(Some("a"), 1000 + DOUBLE_CLICK_MS, &keys), Some(Click::Double("a")));
        assert_eq!(list.click(Some("a"), 1100 + DOUBLE_CLICK_MS, &keys), Some(Click::Single("a")), "a third click starts over");
        assert_eq!(list.click(Some("a"), 1100 + DOUBLE_CLICK_MS * 2 + 1, &keys), Some(Click::Single("a")), "too late");
        assert_eq!(list.click(Some("b"), 5000, &keys), Some(Click::Single("b")));
        assert_eq!(list.click(Some("a"), 5100, &keys), Some(Click::Single("a")), "another row in between");
        assert_eq!(list.click(None, 0, &keys), None, "not a row");
        assert_eq!(list.click(Some("hidden"), 0, &keys), None, "not selectable");
    }

    #[test]
    fn the_header_stays_on_top_and_the_body_scrolls_to_keep_the_selected_row_in_view() {
        let shown = |selected, height| visible(2, 30, Some(selected), height);
        for selected in [0, 1, 14, 28, 29] {
            let lines = shown(selected, 6);
            assert_eq!(lines.len(), 6);
            assert_eq!(lines[..2], [Shown::Header(0), Shown::Header(1)], "the header does not scroll away");
            assert!(lines.contains(&Shown::Body(selected)), "row {selected} is shown");
        }
        assert_eq!(visible(2, 30, Some(29), 0).len(), 32, "a height of 0 shows everything");
        assert_eq!(visible(2, 0, None, 5), [Shown::Header(0), Shown::Header(1)]);
        assert_eq!(visible(2, 5, None, 1), [Shown::Header(0)], "too short for the header");
    }
}
