use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anodized::spec;
use serde::{Deserialize, Serialize};

use zellij_plugin_kit::core::layout::{Layout, TabRef};

use super::badges::BadgeBoard;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub current: bool,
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

/// 他のセッションのタブ。`zellij action list-tabs --json` の 1 件で、view どうしで配る形でもある。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTab {
    pub position: usize,
    pub tab_id: u64,
    pub name: String,
    #[serde(default)]
    pub active: bool,
    /// そのセッションの daemon が保存した、このタブの git の場所（`Places`）。分からなければ `None`。
    /// 今のセッションのタブと同じく、リポジトリ → worktree → タブの形で描くのに使う。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub place: Option<Place>,
}

impl From<SessionTab> for TabRef {
    fn from(t: SessionTab) -> TabRef {
        TabRef { position: t.position, tab_id: t.tab_id, name: t.name, active: t.active }
    }
}

/// グループ 1 つの開き具合。畳んでいなければ開いて見える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Open,
    Closed,
}

/// 木の開き具合。view はタブごとにあるため、同じセッションの view どうしで配り合い、
/// セッションをまたぐ分は `/cache` に保存する。どれもセッションに依らない形（名前の集合）にしてある。
/// グループは、`closed`（自分で畳んだ）になければ、どのセッションにいても開いて見える。
/// `seq` は変えた回数で、大きいほうが新しい。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folds {
    pub seq: u64,
    /// この内容を作った（`seq` を付けた）view の plugin id。同じ `seq` の競合は、`(seq, from)` の大きいほうが勝つ。
    pub from: u32,
    /// 送った view の plugin id（配り直しや新入りへの送信では、`from` と違う）。返信はここへ宛てる。
    pub sender: u32,
    /// 自分で畳んだグループ。
    pub closed: BTreeSet<String>,
}

/// `/cache/folds.json` に保存する開き具合。読めなければ空として扱う。
/// 古い形（`open`・`visited` がある）のファイルは、`closed` だけを読む。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedFolds {
    #[serde(default)]
    pub closed: BTreeSet<String>,
}

impl SavedFolds {
    /// `name` の開き具合を `fold` にする。変えたかを返す。
    /// 自分の操作を、読み直したファイルに 1 件だけ足すのに使う（全体を書き戻さない）。
    #[spec(ensures: self.closed.contains(name) == (fold == Fold::Closed))]
    pub fn set_fold(&mut self, name: &str, fold: Fold) -> bool {
        match fold {
            Fold::Open => self.closed.remove(name),
            Fold::Closed => self.closed.insert(name.to_string()),
        }
    }

    /// 消えたセッションの名前を忘れる。変えたかを返す。
    #[spec(ensures: names.iter().all(|name| !self.closed.contains(name)))]
    pub fn forget(&mut self, names: &[String]) -> bool {
        let before = self.closed.len();
        for name in names {
            self.closed.remove(name);
        }
        before != self.closed.len()
    }
}

/// `/cache/sidebar.json` に保存する、サイドバーの開閉。どのセッションのどのタブの view も、起動時にこれを読んで同じ状態にする。
/// 読めなければ（なくても、`collapsed` がなくても）開いたまま。同じセッションの view に配る内容（pipe `workspaces-sidebar`）も同じ形。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedSidebar {
    pub collapsed: bool,
}

/// タブの最初のペインがいる git の場所。daemon が求めて、view に配る。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    /// メインのリポジトリのルート（linked worktree の中でも、メインのほう）。
    pub repo: PathBuf,
    /// linked worktree の中にいるときだけ、その worktree のルート。メインのチェックアウトでは `None`。
    pub worktree: Option<PathBuf>,
}

/// daemon が view に配る内容（`workspaces-repos`）。
/// 古い形の `places.json`（ペインごとの知らされた cwd の `overrides` がある）は、`places` だけを読む。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repos {
    /// タブ id ごとの git の場所。
    pub places: BTreeMap<u64, Place>,
}

/// セッションの名前ごとの、タブ id ごとの git の場所。
pub type Places = BTreeMap<String, BTreeMap<u64, Place>>;

/// セッションの名前ごとの、daemon が配った内容（タブごとの git の場所）。各セッションの daemon が `/cache/places.json` に保存し、
/// view は他のセッションのタブを今のセッションと同じ形で描くのに、daemon と view は起動したときの初期値に使う。
/// Zellij はセッションに入るたびに plugin を起動し直すので、git に問い直すあいだも同じ形で描けるようにする。
pub type SavedRepos = BTreeMap<String, Repos>;

/// 他のセッションのタブに、保存してある git の場所を付ける（ないタブは `None` にする）。
#[spec(
    ensures: tabs.iter().all(|(session, list)| {
        let by_tab = saved.get(session).map(|repos| &repos.places);
        list.iter().all(|tab| tab.place.as_ref() == by_tab.and_then(|by_tab| by_tab.get(&tab.tab_id)))
    }),
)]
pub fn attach_places(tabs: &mut BTreeMap<String, Vec<SessionTab>>, saved: &SavedRepos) {
    for (session, list) in tabs.iter_mut() {
        let by_tab = saved.get(session).map(|repos| &repos.places);
        for tab in list {
            tab.place = by_tab.and_then(|by_tab| by_tab.get(&tab.tab_id)).cloned();
        }
    }
}

#[derive(Debug, Default)]
pub struct Model {
    pub layout: Layout,
    pub groups: Vec<Group>,
    pub other_tabs: BTreeMap<String, Vec<TabRef>>,
    /// 他のセッションのタブの git の場所（セッションの名前、タブ id ごと）。
    pub other_places: Places,
    pub repos: BTreeMap<u64, Place>,
    pub badges: BadgeBoard,
    /// Zellij に問って分かった、Zellij の中の Claude。
    pub agents: Vec<crate::core::agents::Observation>,
}

/// Zellij の `SessionUpdate` にある生きているセッション 1 つ分。Zellij の型を持ち込まずに変換を確かめられるようにした形。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LiveSession {
    pub name: String,
    pub current: bool,
    pub tabs: Vec<SessionTab>,
}

/// 生きているセッションから、グループの並びと他のセッションのタブを作る。
/// 並びは名前順。（`SessionInfo.creation_time` は作った時刻ではなく経過時間で、他のセッションの分は走査したときの値のまま古くなるので、並びには使わない。）
/// タブは、今のセッション以外のセッションの分だけ。
#[spec(
    ensures: |ref result| [
        result.0.len() == live.len(),
        result.0.iter().filter(|group| group.current).count() == live.iter().filter(|session| session.current).count(),
        result.0.windows(2).all(|pair| pair[0].name <= pair[1].name),
        result.1.keys().all(|name| result.0.iter().any(|group| &group.name == name && !group.current)),
    ],
)]
pub fn sessions_from(live: &[LiveSession]) -> (Vec<Group>, BTreeMap<String, Vec<SessionTab>>) {
    let mut live: Vec<&LiveSession> = live.iter().collect();
    live.sort_by(|a, b| a.name.cmp(&b.name));
    let groups = live.iter().map(|s| Group { name: s.name.clone(), current: s.current }).collect();
    let tabs = live.iter().filter(|session| !session.current).map(|session| (session.name.clone(), session.tabs.clone())).collect();
    (groups, tabs)
}

/// グループの一覧と、他のセッションのタブ（`Incoming::Sessions` と同じ形）。
pub type Listing = (Vec<Group>, BTreeMap<String, Vec<SessionTab>>);

/// 届いた一覧（`incoming`）で、前に取り込んだ一覧（`prev`）で生きていた今のでない group が、なくなっていたら、
/// 前の group（タブも）を残す。Zellij はセッションのメタデータを少しずつ書くので、1 回の走査は、生きているセッションを
/// ないと取り違えることがある。`confirmed` にある名前は、続けて確かめられた消失なので、残さない。
/// 新しく現れたセッションや、生きているセッションの中の変化は、そのまま取り込む。残した名前も返す。
#[spec(
    ensures: |ref result| result.1.iter().all(|name| result.0.0.iter().any(|group| &group.name == name && !group.current)),
)]
pub fn keep_live(prev: &Listing, incoming: Listing, confirmed: &BTreeSet<String>) -> (Listing, BTreeSet<String>) {
    let (mut groups, mut tabs) = incoming;
    let mut kept = BTreeSet::new();
    for old in prev.0.iter().filter(|group| !group.current) {
        let live_now = groups.iter().any(|group| group.name == old.name);
        if live_now || confirmed.contains(&old.name) {
            continue;
        }
        groups.retain(|group| group.name != old.name);
        let at = groups.iter().position(|group| group.name > old.name).unwrap_or(groups.len());
        groups.insert(at, old.clone());
        if let Some(old_tabs) = prev.1.get(&old.name) {
            tabs.insert(old.name.clone(), old_tabs.clone());
        }
        kept.insert(old.name.clone());
    }
    ((groups, tabs), kept)
}

/// 届いた一覧に今のセッションがないとき（走査は、書いてから 1 秒ほどのメタデータを読むので、作ったばかりのセッションは抜ける）、
/// 今のセッションの名前が分かっていれば、今の group として入れる。タブの行が消えないようにするための補い。
/// すでに今の group があれば何もしない。同じ名前の（今のでない）group があれば、それを外して、
/// 今の group として、名前順の位置に入れ直す（タブの一覧からも外す）。
#[spec(
    ensures: [
        name.is_none() || groups.iter().any(|group| group.current),
        groups.iter().filter(|group| group.current).count() <= 1,
        tabs.keys().all(|session| groups.iter().any(|group| &group.name == session && !group.current)),
    ],
)]
pub fn ensure_current(groups: &mut Vec<Group>, tabs: &mut BTreeMap<String, Vec<SessionTab>>, name: Option<&str>) {
    let Some(name) = name else { return };
    if groups.iter().any(|group| group.current) {
        return;
    }
    tabs.remove(name);
    groups.retain(|group| group.name != name);
    let at = groups.iter().position(|group| group.name.as_str() > name).unwrap_or(groups.len());
    groups.insert(at, Group { name: name.to_string(), current: true });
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

    fn live(name: &str, current: bool, tabs: &[(u64, &str)]) -> LiveSession {
        let tabs = tabs
            .iter()
            .enumerate()
            .map(|(position, (tab_id, name))| SessionTab {
                position,
                tab_id: *tab_id,
                name: name.to_string(),
                active: position == 0,
                place: None,
            })
            .collect();
        LiveSession { name: name.into(), current, tabs }
    }

    fn marks(groups: &[Group]) -> Vec<(&str, bool)> {
        groups.iter().map(|g| (g.name.as_str(), g.current)).collect()
    }

    #[test]
    fn groups_are_the_live_sessions_by_name() {
        let live = vec![live("zeta", false, &[]), live("beta", true, &[]), live("alpha", false, &[]), live("old", false, &[])];
        let (groups, _) = sessions_from(&live);
        assert_eq!(marks(&groups), [("alpha", false), ("beta", true), ("old", false), ("zeta", false)]);
    }

    #[test]
    fn only_the_other_sessions_have_their_tabs_listed() {
        let live = vec![live("me", true, &[(1, "t1")]), live("other", false, &[(7, "x"), (8, "y")]), live("empty", false, &[])];
        let (groups, tabs) = sessions_from(&live);
        assert_eq!(groups.iter().find(|g| g.current).map(|g| g.name.as_str()), Some("me"));
        assert_eq!(tabs.keys().map(String::as_str).collect::<Vec<_>>(), ["empty", "other"]);
        assert_eq!(tabs["other"].iter().map(|t| (t.position, t.tab_id, t.name.as_str(), t.active)).collect::<Vec<_>>(), [(0, 7, "x", true), (1, 8, "y", false)]);
        assert!(sessions_from(&[]).0.is_empty());
    }

    #[test]
    fn setting_a_fold_closes_or_opens_the_name_and_says_whether_anything_changed() {
        let mut saved = SavedFolds { closed: ["b".to_string()].into() };
        assert!(!saved.set_fold("b", Fold::Closed) && !saved.set_fold("none", Fold::Open));
        assert!(saved.set_fold("a", Fold::Closed));
        assert_eq!(saved.closed.iter().map(String::as_str).collect::<Vec<_>>(), ["a", "b"]);
        assert!(saved.set_fold("b", Fold::Open) && !saved.closed.contains("b"));
    }

    #[test]
    fn forgetting_names_removes_them_and_says_whether_anything_changed() {
        let mut saved = SavedFolds { closed: ["a".to_string(), "b".to_string()].into() };
        assert!(!saved.forget(&["zzz".to_string()]));
        assert!(saved.forget(&["a".to_string(), "zzz".to_string()]));
        assert_eq!(saved, SavedFolds { closed: ["b".to_string()].into() });
    }

    #[test]
    fn an_old_folds_file_is_read_for_what_was_closed_only() {
        let old = r#"{"open":["a"],"closed":["b"],"visited":["a","c"]}"#;
        assert_eq!(serde_json::from_str::<SavedFolds>(old).unwrap(), SavedFolds { closed: ["b".to_string()].into() });
        assert_eq!(serde_json::from_str::<SavedFolds>(r#"{"open":["a"]}"#).unwrap(), SavedFolds::default());
        assert_eq!(serde_json::to_string(&SavedFolds { closed: ["b".to_string()].into() }).unwrap(), r#"{"closed":["b"]}"#);
        // 配る内容も、古い送り手の `open` と `visited` は読み捨てる
        let pushed: Folds = serde_json::from_str(r#"{"seq":2,"from":3,"sender":3,"open":["a"],"closed":["b"],"visited":["c"]}"#).unwrap();
        assert_eq!(pushed, Folds { seq: 2, from: 3, sender: 3, closed: ["b".to_string()].into() });
    }

    #[test]
    fn the_saved_sidebar_is_one_flag_and_a_body_without_it_is_not_read() {
        assert_eq!(serde_json::to_string(&SavedSidebar { collapsed: true }).unwrap(), r#"{"collapsed":true}"#);
        assert_eq!(serde_json::from_str::<SavedSidebar>(r#"{"collapsed":true}"#).unwrap(), SavedSidebar { collapsed: true });
        for broken in ["{}", "nonsense", r#"{"collapsed":3}"#] {
            assert!(serde_json::from_str::<SavedSidebar>(broken).is_err(), "{broken}");
        }
        assert!(!SavedSidebar::default().collapsed, "open unless told otherwise");
    }

    #[test]
    fn an_old_places_file_is_read_for_the_places_only() {
        let old = r#"{"main":{"places":{"3":{"repo":"/r/a","worktree":null}},"overrides":{"10":"/t/feat"}}}"#;
        let saved: SavedRepos = serde_json::from_str(old).unwrap();
        assert_eq!(saved["main"].places[&3], Place { repo: "/r/a".into(), worktree: None });
        assert_eq!(serde_json::to_string(&saved["main"]).unwrap(), r#"{"places":{"3":{"repo":"/r/a","worktree":null}}}"#, "the told cwds are not kept");
    }

    fn group(name: &str, current: bool) -> Group {
        Group { name: name.into(), current }
    }

    #[test]
    fn a_list_without_the_current_session_gets_it_back_in_its_place_and_a_list_with_it_is_left_alone() {
        let tabs_of = |names: &[&str]| -> BTreeMap<String, Vec<SessionTab>> { names.iter().map(|n| (n.to_string(), vec![])).collect() };
        let (mut groups, mut tabs) = (vec![group("a", false), group("z", false)], tabs_of(&["a", "z"]));
        ensure_current(&mut groups, &mut tabs, Some("m"));
        assert_eq!(marks(&groups), [("a", false), ("m", true), ("z", false)]);

        // 同じ名前が今のでない group として載っていれば、それを今のにして、タブの一覧から外す
        let (mut groups, mut tabs) = (vec![group("a", false), group("m", false)], tabs_of(&["a", "m"]));
        ensure_current(&mut groups, &mut tabs, Some("m"));
        assert_eq!(marks(&groups), [("a", false), ("m", true)]);
        assert_eq!(tabs.keys().collect::<Vec<_>>(), ["a"]);

        let (mut groups, mut tabs) = (vec![group("a", true)], tabs_of(&[]));
        ensure_current(&mut groups, &mut tabs, Some("m"));
        assert_eq!(marks(&groups), [("a", true)], "a list that has a current session is not touched");
        ensure_current(&mut groups, &mut tabs, None);
        let mut empty = vec![];
        ensure_current(&mut empty, &mut tabs, None);
        assert!(empty.is_empty(), "without a name there is nothing to add");
        ensure_current(&mut empty, &mut tabs, Some("m"));
        assert_eq!(marks(&empty), [("m", true)]);
    }

    #[test]
    fn a_live_group_that_a_listing_lacks_is_kept_unless_the_removal_is_confirmed() {
        let tabs_of = |names: &[&str]| -> BTreeMap<String, Vec<SessionTab>> { names.iter().map(|n| (n.to_string(), vec![])).collect() };
        let prev: Listing = (vec![group("a", false), group("m", true), group("z", false)], tabs_of(&["a", "z"]));
        let incoming: Listing = (vec![group("m", true)], tabs_of(&[]));
        let ((groups, tabs), kept) = keep_live(&prev, incoming.clone(), &BTreeSet::new());
        assert_eq!(marks(&groups), [("a", false), ("m", true), ("z", false)]);
        assert_eq!(tabs.keys().collect::<Vec<_>>(), ["a", "z"]);
        assert_eq!(kept.iter().collect::<Vec<_>>(), ["a", "z"]);
        let confirmed: BTreeSet<String> = ["z".to_string()].into();
        let ((groups, _), kept) = keep_live(&prev, incoming, &confirmed);
        assert_eq!(marks(&groups), [("a", false), ("m", true)]);
        assert_eq!(kept.iter().collect::<Vec<_>>(), ["a"]);
    }

    #[test]
    fn the_saved_places_of_a_session_are_attached_to_its_tabs_and_a_tab_without_one_has_none() {
        let place = |repo: &str| Place { repo: repo.into(), worktree: None };
        let tab = |tab_id, stale: Option<Place>| SessionTab { position: 0, tab_id, name: format!("t{tab_id}"), active: true, place: stale };
        let mut tabs = BTreeMap::from([
            ("a".to_string(), vec![tab(1, None), tab(2, Some(place("/old")))]),
            ("unsaved".to_string(), vec![tab(1, Some(place("/old")))]),
        ]);
        let repos = |places: BTreeMap<u64, Place>| Repos { places };
        let places: SavedRepos =
            BTreeMap::from([("a".to_string(), repos(BTreeMap::from([(1, place("/r/a"))]))), ("gone".to_string(), Repos::default())]);
        attach_places(&mut tabs, &places);
        assert_eq!(tabs["a"][0].place, Some(place("/r/a")));
        assert_eq!(tabs["a"][1].place, None, "a tab the daemon did not save has no place, not an old one");
        assert_eq!(tabs["unsaved"][0].place, None);
    }
}
