use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};

use anodized::spec;

use crate::core::agents::{most_urgent, AgentState};
use crate::core::keys::RowKey;
use crate::core::model::Branch;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabLine {
    pub position: usize,
    pub tab_id: u64,
    pub name: String,
    pub active: bool,
    pub repo: Option<PathBuf>,
    /// リンクした worktree のルート。メインのチェックアウトとリポジトリの外では `None`。
    pub worktree: Option<PathBuf>,
    /// 外から `workspaces-badges` で届いた印（一覧の Claude の印は入らない。それは `state`）。
    pub badge: String,
    /// タブがいるチェックアウトのブランチと origin との差。分からないとき（git の外、detached HEAD、まだ問うていない）は `None`。
    pub branch: Option<Branch>,
    /// タブの中で、いちばん急ぐ Claude の状態。Claude がいなければ `None`。
    pub state: Option<AgentState>,
}

impl TabLine {
    pub fn key(&self) -> RowKey {
        RowKey::Tab { session: None, id: self.tab_id }
    }
}

/// タブの行の置き場所（herdr のワークスペースの行と同じ）。メインのチェックアウトのタブが親で上の段、
/// 同じリポジトリのリンクした worktree のタブが、その下に `├─` / `└─` でぶら下がる子。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Nest {
    Top,
    /// `last` は、親の下の最後の子（`└─`）。
    Child { last: bool },
}

#[derive(Debug, Clone)]
pub struct TabRow<'a> {
    pub tab: &'a TabLine,
    pub nest: Nest,
    /// 行の名前。親はリポジトリ名、子はブランチ名（`worktree/` を除く）、リポジトリの外のタブはタブ名。
    pub title: String,
    /// 名前の後ろに添えるタブ名。タブ名がチェックアウトのディレクトリ名とも行の名前とも違うとき（名前を付け直した、`cd` した）だけ。
    pub note: Option<String>,
    /// 畳む印。worktree の子を持つ親だけが持ち、`true` は開いている。
    pub fold: Option<bool>,
    /// 行の頭に出す状態。畳んだ親は、隠れた子も含めたグループの中でいちばん急ぐもの。
    pub state: Option<AgentState>,
}

#[derive(Debug, Clone)]
pub enum RowKind<'a> {
    Tab(TabRow<'a>),
    /// 親の段のタブの行のすぐ下の、そのタブのブランチの行（herdr の 2 行目）。選べないが、鍵はタブのもの（押すとタブを押したのと同じ）。
    Branch(&'a TabLine),
}

#[derive(Debug, Clone)]
pub struct Row<'a> {
    pub kind: RowKind<'a>,
    pub key: Option<RowKey>,
    pub selectable: bool,
}

/// リポジトリの開き具合を覚えるときの名前（`Folds::closed` に入る）。リポジトリのルートのパス。
pub fn fold_name(repo: &Path) -> String {
    repo.to_string_lossy().into_owned()
}

fn basename(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// 同じ basename のリポジトリがあるときは親ディレクトリ名を添える。
fn repo_label(root: &Path, duplicated: bool) -> String {
    let name = basename(root);
    match root.parent().and_then(Path::file_name) {
        Some(parent) if duplicated => format!("{name} ({})", parent.to_string_lossy()),
        _ => name,
    }
}

/// 行の名前と、添えるタブ名。
fn label(tab: &TabLine, child: bool, duplicated: impl Fn(&Path) -> bool) -> (String, Option<String>) {
    let (title, dir) = match (tab.repo.as_deref(), tab.worktree.as_deref()) {
        (None, _) => return (tab.name.clone(), None),
        (Some(repo), None) => (repo_label(repo, duplicated(repo)), basename(repo)),
        (Some(_), Some(root)) if child => {
            let branch = tab.branch.as_ref().map(|branch| branch.name.strip_prefix("worktree/").unwrap_or(&branch.name).to_string());
            (branch.unwrap_or_else(|| basename(root)), basename(root))
        }
        (Some(_), Some(root)) => (basename(root), basename(root)),
    };
    let note = (!tab.name.is_empty() && tab.name != dir && tab.name != title).then(|| tab.name.clone());
    (title, note)
}

/// 親の段のタブの行と、ブランチが分かっていれば、そのすぐ下のブランチの行。
fn push_top<'a>(out: &mut Vec<Row<'a>>, tab: &'a TabLine, (title, note): (String, Option<String>), fold: Option<bool>, state: Option<AgentState>) {
    let line = TabRow { tab, nest: Nest::Top, title, note, fold, state };
    out.push(Row { kind: RowKind::Tab(line), key: Some(tab.key()), selectable: true });
    if tab.branch.is_some() {
        out.push(Row { kind: RowKind::Branch(tab), key: Some(tab.key()), selectable: false });
    }
}

/// 今のセッションのタブを、herdr のワークスペースの木にする。並びはタブの順で、リポジトリのまとまりは、その最初のタブの場所に出る。
/// メインのチェックアウトのタブとリンクした worktree のタブの両方があるリポジトリだけがまとまり、親（メイン）を並べたあとに子（worktree）を置く。
/// まとまらないタブ（片方しかないリポジトリ、リポジトリの外）は、どれも親の段に出る。
/// 畳んだリポジトリ（`closed` にある）は子を隠すが、アクティブなタブは隠さない（最後の子として残す）。
#[spec(
    ensures: |ref rows| [
        rows.iter().filter(|row| row.selectable).all(|row| row.key.is_some()),
        {
            let keys: Vec<&RowKey> = rows.iter().filter(|row| row.selectable).filter_map(|row| row.key.as_ref()).collect();
            keys.iter().enumerate().all(|(i, key)| !keys[..i].contains(key))
        },
        // タブの行はどれも選べ、ブランチの行は選べず、すぐ上のタブの鍵を持つ
        rows.iter().enumerate().all(|(i, row)| match &row.kind {
            RowKind::Tab(_) => row.selectable,
            RowKind::Branch(tab) => !row.selectable && i > 0 && matches!(&rows[i - 1].kind, RowKind::Tab(line) if line.tab.tab_id == tab.tab_id),
        }),
        // アクティブなタブは、畳んでいても出る
        tabs.iter().filter(|tab| tab.active).all(|tab| rows.iter().any(|row| matches!(&row.kind, RowKind::Tab(line) if line.tab.tab_id == tab.tab_id))),
        // 何も畳んでいなければ、タブは 1 つ残らず出る
        !closed.is_empty() || rows.iter().filter(|row| matches!(row.kind, RowKind::Tab(_))).count() == tabs.len(),
        // 子を持たないリポジトリは畳めない（`closed` にあっても、そのタブは出る）
        tabs.iter()
            .filter(|tab| tab.repo.as_ref().is_none_or(|repo| tabs.iter().all(|other| other.repo.as_ref() != Some(repo) || other.worktree.is_none())))
            .all(|tab| rows.iter().any(|row| matches!(&row.kind, RowKind::Tab(line) if line.tab.tab_id == tab.tab_id))),
    ],
)]
pub fn build<'a>(tabs: &'a [TabLine], closed: &BTreeSet<String>) -> Vec<Row<'a>> {
    fn in_repo<'t>(tabs: &'t [TabLine], repo: &'t Path) -> impl Iterator<Item = &'t TabLine> {
        tabs.iter().filter(move |tab| tab.repo.as_deref() == Some(repo))
    }
    // メインのタブとリンクした worktree のタブの両方があるリポジトリだけがまとまる
    let grouped = |repo: &Path| in_repo(tabs, repo).any(|tab| tab.worktree.is_none()) && in_repo(tabs, repo).any(|tab| tab.worktree.is_some());
    let mut names: HashMap<&std::ffi::OsStr, BTreeSet<&Path>> = HashMap::new();
    for repo in tabs.iter().filter_map(|tab| tab.repo.as_deref()) {
        names.entry(repo.file_name().unwrap_or_default()).or_default().insert(repo);
    }
    let duplicated = |repo: &Path| names.get(repo.file_name().unwrap_or_default()).is_some_and(|repos| repos.len() > 1);
    let mut out = Vec::new();
    let mut emitted: BTreeSet<&Path> = BTreeSet::new();
    for tab in tabs {
        let Some(repo) = tab.repo.as_deref().filter(|repo| grouped(repo)) else {
            push_top(&mut out, tab, label(tab, false, duplicated), None, tab.state);
            continue;
        };
        if !emitted.insert(repo) {
            continue;
        }
        let expanded = !closed.contains(&fold_name(repo));
        // 畳んだ親は、隠れた子の Claude も知らせる
        let group = most_urgent(in_repo(tabs, repo).filter_map(|tab| tab.state));
        for parent in in_repo(tabs, repo).filter(|tab| tab.worktree.is_none()) {
            let state = if expanded { parent.state } else { group };
            push_top(&mut out, parent, label(parent, false, duplicated), Some(expanded), state);
        }
        let children: Vec<&TabLine> = in_repo(tabs, repo).filter(|tab| tab.worktree.is_some() && (expanded || tab.active)).collect();
        for (i, child) in children.iter().enumerate() {
            let (title, note) = label(child, true, duplicated);
            let line = TabRow { tab: child, nest: Nest::Child { last: i + 1 == children.len() }, title, note, fold: None, state: child.state };
            out.push(Row { kind: RowKind::Tab(line), key: Some(child.key()), selectable: true });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::core::model::Branch;

    fn tab(position: usize, id: u64, repo: Option<&str>) -> TabLine {
        TabLine {
            position,
            tab_id: id,
            name: format!("t{id}"),
            active: position == 0,
            repo: repo.map(PathBuf::from),
            worktree: None,
            badge: String::new(),
            branch: None,
            state: None,
        }
    }

    /// リンクした worktree `worktree` にあるタブ。
    fn wt_tab(position: usize, id: u64, repo: &str, worktree: &str) -> TabLine {
        TabLine { worktree: Some(PathBuf::from(worktree)), ..tab(position, id, Some(repo)) }
    }

    fn with_branch(tab: TabLine, name: &str) -> TabLine {
        TabLine { branch: Some(Branch { name: name.into(), ahead: 0, behind: 0 }), ..tab }
    }

    /// 行の形。タブの行はタブ名と段（`top` / `child` / `last`）と畳む印、ブランチの行は `branch`。
    fn shape_with(tabs: &[TabLine], closed: &BTreeSet<String>) -> Vec<String> {
        build(tabs, closed)
            .iter()
            .map(|r| match &r.kind {
                RowKind::Tab(line) => {
                    let nest = match line.nest {
                        Nest::Top => "top",
                        Nest::Child { last: false } => "child",
                        Nest::Child { last: true } => "last",
                    };
                    let fold = match line.fold {
                        Some(true) => " open",
                        Some(false) => " closed",
                        None => "",
                    };
                    format!("{nest} {}{fold}", line.tab.name)
                }
                RowKind::Branch(tab) => format!("branch {}", tab.name),
            })
            .collect()
    }

    fn shape(tabs: &[TabLine]) -> Vec<String> {
        shape_with(tabs, &BTreeSet::new())
    }

    fn closed(repo: &str) -> BTreeSet<String> {
        [fold_name(Path::new(repo))].into()
    }

    /// タブ `id` の行の、名前と添えるタブ名。
    fn label_of(tabs: &[TabLine], id: u64) -> (String, Option<String>) {
        build(tabs, &BTreeSet::new())
            .iter()
            .find_map(|r| match &r.kind {
                RowKind::Tab(line) if line.tab.tab_id == id => Some((line.title.clone(), line.note.clone())),
                _ => None,
            })
            .unwrap()
    }

    #[test]
    fn the_main_checkout_tabs_are_parents_and_the_worktree_tabs_of_the_same_repo_hang_under_them() {
        let tabs = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/a", "/t/x"), tab(2, 3, Some("/r/a")), wt_tab(3, 4, "/r/a", "/t/y")];
        assert_eq!(shape(&tabs), ["top t1 open", "top t3 open", "child t2", "last t4"]);
    }

    #[test]
    fn a_group_shows_where_its_first_tab_is_and_other_tabs_keep_their_order() {
        let tabs = [tab(0, 1, None), wt_tab(1, 2, "/r/a", "/t/x"), tab(2, 3, Some("/r/b")), tab(3, 4, Some("/r/a"))];
        assert_eq!(shape(&tabs), ["top t1", "top t4 open", "last t2", "top t3"]);
    }

    #[test]
    fn a_repo_with_only_main_tabs_or_only_worktree_tabs_does_not_group_and_has_no_fold() {
        let tabs = [tab(0, 1, Some("/r/a")), tab(1, 2, Some("/r/a")), wt_tab(2, 3, "/r/b", "/t/x"), wt_tab(3, 4, "/r/b", "/t/y")];
        assert_eq!(shape(&tabs), ["top t1", "top t2", "top t3", "top t4"]);
    }

    #[test]
    fn a_parent_has_its_branch_on_a_second_row_and_a_child_does_not() {
        let tabs = [with_branch(tab(0, 1, Some("/r/a")), "main"), with_branch(wt_tab(1, 2, "/r/a", "/t/x"), "feat/x"), with_branch(tab(2, 3, None), "x")];
        assert_eq!(shape(&tabs), ["top t1 open", "branch t1", "last t2", "top t3", "branch t3"]);
        let rows = build(&tabs, &BTreeSet::new());
        assert_eq!((rows[1].key.clone(), rows[1].selectable), (Some(RowKey::Tab { session: None, id: 1 }), false), "a click on it is a click on the tab");
    }

    #[test]
    fn a_folded_repo_hides_its_children_but_not_the_active_one_which_becomes_the_last() {
        let mut tabs = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/a", "/t/x"), wt_tab(2, 3, "/r/a", "/t/y"), wt_tab(3, 4, "/r/a", "/t/z")];
        tabs[0].active = false;
        assert_eq!(shape_with(&tabs, &closed("/r/a")), ["top t1 closed"]);
        tabs[2].active = true;
        assert_eq!(shape_with(&tabs, &closed("/r/a")), ["top t1 closed", "last t3"]);
    }

    #[test]
    fn a_repo_without_children_cannot_be_folded() {
        let tabs = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/b", "/t/x"), tab(2, 3, None)];
        let all: BTreeSet<String> = ["/r/a", "/r/b"].iter().map(|repo| fold_name(Path::new(repo))).collect();
        assert_eq!(shape_with(&tabs, &all), ["top t1", "top t2", "top t3"]);
    }

    #[test]
    fn a_row_shows_its_tabs_most_urgent_agent_and_a_folded_parent_the_most_urgent_of_its_group() {
        let tabs = [
            TabLine { state: Some(AgentState::Idle), ..tab(0, 1, Some("/r/a")) },
            TabLine { state: Some(AgentState::Blocked), ..wt_tab(1, 2, "/r/a", "/t/x") },
            wt_tab(2, 3, "/r/a", "/t/y"),
        ];
        let states = |closed: &BTreeSet<String>| -> Vec<Option<AgentState>> {
            build(&tabs, closed)
                .iter()
                .filter_map(|r| match &r.kind {
                    RowKind::Tab(line) => Some(line.state),
                    RowKind::Branch(_) => None,
                })
                .collect()
        };
        assert_eq!(states(&BTreeSet::new()), [Some(AgentState::Idle), Some(AgentState::Blocked), None]);
        assert_eq!(states(&closed("/r/a")), [Some(AgentState::Blocked)], "the blocked child is hidden, so its parent tells");
    }

    #[test]
    fn a_parent_is_named_after_its_repo_and_a_child_after_its_branch_and_a_different_tab_name_is_added() {
        let named = |tab: TabLine, name: &str| TabLine { name: name.into(), ..tab };
        let tabs = [
            named(tab(0, 1, Some("/r/dotfiles")), "dotfiles"),
            named(tab(1, 2, Some("/r/dotfiles")), "src"),
            named(with_branch(wt_tab(2, 3, "/r/dotfiles", "/t/feat-x"), "worktree/feat/x"), "feat-x"),
            named(with_branch(wt_tab(3, 4, "/r/dotfiles", "/t/feat-y"), "feat/y"), "review"),
            named(wt_tab(4, 5, "/r/dotfiles", "/t/feat-z"), "feat-z"),
            named(tab(5, 6, None), "notes"),
            named(wt_tab(6, 7, "/r/other", "/t/lone"), "lone"),
        ];
        assert_eq!(label_of(&tabs, 1), ("dotfiles".into(), None));
        assert_eq!(label_of(&tabs, 2), ("dotfiles".into(), Some("src".into())), "a cd or a rename shows");
        assert_eq!(label_of(&tabs, 3), ("feat/x".into(), None), "the branch, without worktree/");
        assert_eq!(label_of(&tabs, 4), ("feat/y".into(), Some("review".into())));
        assert_eq!(label_of(&tabs, 5), ("feat-z".into(), None), "branch not known yet: the directory");
        assert_eq!(label_of(&tabs, 6), ("notes".into(), None));
        assert_eq!(label_of(&tabs, 7), ("lone".into(), None), "a worktree tab that does not group: its directory");
    }

    #[test]
    fn repos_with_the_same_name_are_told_apart() {
        let tabs = [tab(0, 1, Some("/x/app")), tab(1, 2, Some("/y/app")), tab(2, 3, Some("/x/other"))];
        let titles: Vec<String> = (1..=3).map(|id| label_of(&tabs, id).0).collect();
        assert_eq!(titles, ["app (x)", "app (y)", "other"]);
    }

    #[test]
    fn every_tab_row_is_selectable_and_keyed_by_its_tab() {
        let tabs = [with_branch(tab(0, 1, Some("/r/a")), "main"), wt_tab(1, 2, "/r/a", "/t/x"), tab(2, 3, None)];
        let keys: Vec<RowKey> = build(&tabs, &BTreeSet::new()).iter().filter(|r| r.selectable).filter_map(|r| r.key.clone()).collect();
        assert_eq!(keys, [1, 2, 3].map(|id| RowKey::Tab { session: None, id }));
        assert!(shape(&[]).is_empty());
    }
}
