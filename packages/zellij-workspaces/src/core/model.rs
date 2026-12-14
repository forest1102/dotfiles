use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use anodized::spec;
use serde::{Deserialize, Serialize};

use zellij_plugin_kit::core::layout::{Layout, TabRef};

use super::badges::BadgeBoard;

/// 生きているセッション 1 つ（走査の一覧の 1 件）。view は、今のセッションの名前と、消えたセッションを知るのに使う。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    pub current: bool,
}

/// セッションのタブ。Zellij の `SessionUpdate` と走査の 1 件。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SessionTab {
    pub position: usize,
    pub tab_id: u64,
    pub name: String,
    #[serde(default)]
    pub active: bool,
}

impl From<SessionTab> for TabRef {
    fn from(t: SessionTab) -> TabRef {
        TabRef { position: t.position, tab_id: t.tab_id, name: t.name, active: t.active }
    }
}

/// リポジトリ 1 つの開き具合。畳んでいなければ開いて見える。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fold {
    Open,
    Closed,
}

/// 木の開き具合。view はタブごとにあるため、同じセッションの view どうしで配り合い、`/cache` に保存する。
/// 名前はリポジトリのルートのパス（`tree::fold_name`）。リポジトリは、`closed`（自分で畳んだ）になければ開いて見える。
/// `seq` は変えた回数で、大きいほうが新しい。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Folds {
    pub seq: u64,
    /// この内容を作った（`seq` を付けた）view の plugin id。同じ `seq` の競合は、`(seq, from)` の大きいほうが勝つ。
    pub from: u32,
    /// 送った view の plugin id（配り直しや新入りへの送信では、`from` と違う）。返信はここへ宛てる。
    pub sender: u32,
    /// 自分で畳んだリポジトリ。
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

/// チェックアウト（linked worktree か、メインのチェックアウト）で取り出しているブランチと、origin との差。
/// 比べる先は、upstream があればそれ、なければ origin の同じ名前のブランチ。どちらもなければ差は 0。
/// 差は、最後に fetch した時点の origin のブランチとのもの（daemon が `fetch_secs` ごとに fetch する）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Branch {
    pub name: String,
    /// origin にまだない、手元のコミットの数（push する数）。
    pub ahead: usize,
    /// 手元にまだない、origin のコミットの数（pull する数）。
    pub behind: usize,
}

/// daemon が view に配る内容（`workspaces-repos`）。
/// 古い形の `places.json`（ペインごとの知らされた cwd の `overrides` がある、`branches` がない）も読める。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Repos {
    /// タブ id ごとの git の場所。
    pub places: BTreeMap<u64, Place>,
    /// チェックアウトのルート（`Place` の worktree、なければ repo）ごとのブランチ。detached HEAD のチェックアウトは入らない。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub branches: BTreeMap<PathBuf, Branch>,
}

impl Place {
    /// タブがいるチェックアウトのルート（linked worktree ならそのルート、でなければメインのリポジトリ）。
    pub fn checkout(&self) -> &std::path::Path {
        self.worktree.as_deref().unwrap_or(&self.repo)
    }
}

/// セッションの名前ごとの、daemon が配った内容（タブごとの git の場所）。各セッションの daemon が `/cache/places.json` に保存し、
/// daemon と view は、起動したときの初期値に使う。
/// Zellij はセッションに入るたびに plugin を起動し直すので、git に問い直すあいだも同じ形で描けるようにする。
pub type SavedRepos = BTreeMap<String, Repos>;

#[derive(Debug, Default)]
pub struct Model {
    pub layout: Layout,
    pub repos: BTreeMap<u64, Place>,
    /// 今のセッションのチェックアウトのルートごとのブランチ（daemon が配る `Repos::branches`）。
    pub branches: BTreeMap<PathBuf, Branch>,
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

/// 生きているセッションから、セッションの並び（どれが今のセッションか）と他のセッションのタブを作る。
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

/// セッションの一覧と、他のセッションのタブ（`Incoming::Sessions` と同じ形）。view は、今のセッションの名前と、
/// 消えたセッション（保存済みの git の場所を忘れる）を知るのに使う。
pub type Listing = (Vec<Group>, BTreeMap<String, Vec<SessionTab>>);

#[cfg(test)]
mod tests {
    use super::*;

    fn live(name: &str, current: bool, tabs: &[(u64, &str)]) -> LiveSession {
        let tabs = tabs
            .iter()
            .enumerate()
            .map(|(position, (tab_id, name))| SessionTab {
                position,
                tab_id: *tab_id,
                name: name.to_string(),
                active: position == 0,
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

}
