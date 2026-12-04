use std::collections::HashMap;
use std::path::{Path, PathBuf};

use anodized::spec;

use crate::core::keys::RowKey;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GroupLine {
    pub name: String,
    pub current: bool,
    pub expanded: bool,
    pub exited: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TabLine {
    pub position: usize,
    pub tab_id: u64,
    pub name: String,
    pub active: bool,
    pub session: Option<String>,
    pub repo: Option<PathBuf>,
    /// リンクした worktree のルート。メインのチェックアウトとリポジトリの外では `None`。
    pub worktree: Option<PathBuf>,
    pub badge: String,
}

impl TabLine {
    pub fn key(&self) -> RowKey {
        RowKey::Tab { session: self.session.clone(), id: self.tab_id }
    }
}

#[derive(Debug, Clone)]
pub enum RowKind<'a> {
    GroupsHeader,
    Group(GroupLine),
    ExitedNote(usize),
    Repo(String),
    /// リンクした worktree の行。ラベルはルートの basename。
    Worktree(String),
    Tab(&'a TabLine),
    OtherHeader,
    /// グループとグループの間の空行。選べず、押しても何も起きない。
    Gap,
}

#[derive(Debug, Clone)]
pub struct Row<'a> {
    pub kind: RowKind<'a>,
    pub depth: usize,
    pub key: Option<RowKey>,
    pub selectable: bool,
}

fn row(kind: RowKind<'_>, depth: usize, key: Option<RowKey>, selectable: bool) -> Row<'_> {
    Row { kind, depth, key, selectable }
}

/// 同じ basename のリポジトリがあるときは親ディレクトリ名を添える。
fn repo_label(root: &Path, duplicated: bool) -> String {
    let name = root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned());
    match root.parent().and_then(Path::file_name) {
        Some(parent) if duplicated => format!("{name} ({})", parent.to_string_lossy()),
        _ => name,
    }
}

/// 1 つのリポジトリの下に並べるもの。メインのチェックアウトのタブと、リンクした worktree ごとのタブ（最初に現れた順）。
#[derive(Default)]
struct RepoTabs<'a> {
    main: Vec<&'a TabLine>,
    worktrees: Vec<(&'a Path, Vec<&'a TabLine>)>,
}

/// worktree のラベル。ルートの basename。
fn worktree_label(root: &Path) -> String {
    root.file_name().map_or_else(|| root.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// タブをリポジトリごとにまとめる。リポジトリの直下にメインのタブ、その後ろに worktree の行とその子のタブを置く。
/// リポジトリのないタブは、リポジトリがあるときだけ `other` の下に置く。
/// 他のセッションのタブ（`own` でない）も同じ形にするが、リポジトリと worktree の行は選べず、鍵も持たない
/// （同じリポジトリが今のセッションにもあると鍵が重なり、メニューの操作も今のセッションにしか効かないため）。
fn tab_rows<'a>(tabs: &'a [TabLine], base: usize, own: bool, out: &mut Vec<Row<'a>>) {
    let mut order: Vec<&Path> = Vec::new();
    let mut by_repo: HashMap<&Path, RepoTabs<'a>> = HashMap::new();
    // worktree が置かれたリポジトリ。同じ worktree の行は 1 つだけにする（選べる行の鍵を重ねない）
    let mut placed: HashMap<&Path, &Path> = HashMap::new();
    for tab in tabs {
        let Some(repo) = tab.repo.as_deref() else { continue };
        let repo = tab.worktree.as_deref().and_then(|root| placed.get(root).copied()).unwrap_or(repo);
        let group = by_repo.entry(repo).or_insert_with(|| {
            order.push(repo);
            RepoTabs::default()
        });
        match tab.worktree.as_deref() {
            None => group.main.push(tab),
            Some(root) => match group.worktrees.iter_mut().find(|(other, _)| *other == root) {
                Some((_, children)) => children.push(tab),
                None => {
                    placed.insert(root, repo);
                    group.worktrees.push((root, vec![tab]));
                }
            },
        }
    }
    let mut names: HashMap<&std::ffi::OsStr, usize> = HashMap::new();
    for repo in &order {
        *names.entry(repo.file_name().unwrap_or_default()).or_default() += 1;
    }
    for repo in &order {
        let duplicated = names[repo.file_name().unwrap_or_default()] > 1;
        out.push(row(RowKind::Repo(repo_label(repo, duplicated)), base, own.then(|| RowKey::Repo(repo.to_path_buf())), own));
        let group = &by_repo[repo];
        for tab in &group.main {
            out.push(row(RowKind::Tab(tab), base + 1, Some(tab.key()), true));
        }
        for (root, children) in &group.worktrees {
            out.push(row(RowKind::Worktree(worktree_label(root)), base + 1, own.then(|| RowKey::Worktree(root.to_path_buf())), own));
            for tab in children {
                out.push(row(RowKind::Tab(tab), base + 2, Some(tab.key()), true));
            }
        }
    }
    let loose: Vec<&TabLine> = tabs.iter().filter(|t| t.repo.is_none()).collect();
    let depth = if order.is_empty() {
        base
    } else {
        if !loose.is_empty() {
            out.push(row(RowKind::OtherHeader, base, None, false));
        }
        base + 1
    };
    out.extend(loose.into_iter().map(|tab| row(RowKind::Tab(tab), depth, Some(tab.key()), true)));
}

#[spec(
    ensures: |ref rows| [
        rows.iter().filter(|row| row.selectable).all(|row| row.key.is_some()),
        {
            let keys: Vec<&RowKey> = rows.iter().filter(|row| row.selectable).filter_map(|row| row.key.as_ref()).collect();
            keys.iter().enumerate().all(|(i, key)| !keys[..i].contains(key))
        },
        // 今のセッションのタブは、そのグループを開いているときだけ、1 つ残らず出る
        rows.iter().filter(|row| matches!(&row.kind, RowKind::Tab(tab) if tab.session.is_none())).count()
            == if groups.is_empty() || groups.iter().any(|group| group.current && group.expanded) { current.len() } else { 0 },
    ],
)]
pub fn build<'a>(groups: &[GroupLine], exited_hidden: usize, current: &'a [TabLine], others: &'a [(String, Vec<TabLine>)]) -> Vec<Row<'a>> {
    let mut rows = Vec::new();
    if groups.is_empty() {
        tab_rows(current, 0, true, &mut rows);
        return rows;
    }
    rows.push(row(RowKind::GroupsHeader, 0, Some(RowKey::GroupsHeader), true));
    for (i, group) in groups.iter().enumerate() {
        if i > 0 {
            rows.push(row(RowKind::Gap, 0, None, false));
        }
        rows.push(row(RowKind::Group(group.clone()), 0, Some(RowKey::Group(group.name.clone())), true));
        if group.current {
            if group.expanded {
                tab_rows(current, 1, true, &mut rows);
            }
        } else if let Some((_, tabs)) = others.iter().find(|(name, _)| *name == group.name) {
            tab_rows(tabs, 1, false, &mut rows);
        }
    }
    if exited_hidden > 0 {
        rows.push(row(RowKind::ExitedNote(exited_hidden), 0, None, false));
    }
    rows
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tab(position: usize, id: u64, repo: Option<&str>) -> TabLine {
        TabLine {
            position,
            tab_id: id,
            name: format!("t{id}"),
            active: position == 0,
            session: None,
            repo: repo.map(PathBuf::from),
            worktree: None,
            badge: String::new(),
        }
    }

    /// リンクした worktree `worktree` にあるタブ。
    fn wt_tab(position: usize, id: u64, repo: &str, worktree: &str) -> TabLine {
        TabLine { worktree: Some(PathBuf::from(worktree)), ..tab(position, id, Some(repo)) }
    }

    fn kinds(tabs: &[TabLine]) -> Vec<String> {
        build(&[], 0, tabs, &[])
            .iter()
            .map(|r| match &r.kind {
                RowKind::Repo(n) => format!("repo {n}"),
                RowKind::Worktree(n) => format!("wt {n} @{}", r.depth),
                RowKind::Tab(t) => format!("tab {} @{}", t.name, r.depth),
                RowKind::OtherHeader => "other".to_string(),
                _ => "?".to_string(),
            })
            .collect()
    }

    #[test]
    fn tabs_are_grouped_by_repo_and_loose_ones_go_under_other() {
        let tabs = [tab(0, 1, Some("/r/a")), tab(1, 2, None), tab(2, 3, Some("/r/a")), tab(3, 4, Some("/r/b"))];
        assert_eq!(kinds(&tabs), ["repo a", "tab t1 @1", "tab t3 @1", "repo b", "tab t4 @1", "other", "tab t2 @1"]);
    }

    #[test]
    fn worktrees_nest_under_their_repo_after_the_main_tabs() {
        let tabs = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/a", "/t/x"), tab(2, 3, Some("/r/a")), wt_tab(3, 4, "/r/a", "/t/x")];
        assert_eq!(kinds(&tabs), ["repo a", "tab t1 @1", "tab t3 @1", "wt x @1", "tab t2 @2", "tab t4 @2"]);
    }

    #[test]
    fn worktrees_keep_the_order_they_first_appear_in_and_a_repo_with_only_worktree_tabs_still_has_its_row() {
        let tabs = [wt_tab(0, 1, "/r/a", "/t/y"), wt_tab(1, 2, "/r/a", "/t/x"), wt_tab(2, 3, "/r/a", "/t/y")];
        assert_eq!(kinds(&tabs), ["repo a", "wt y @1", "tab t1 @2", "tab t3 @2", "wt x @1", "tab t2 @2"]);
    }

    #[test]
    fn repo_and_worktree_rows_are_selectable_and_keyed() {
        let tabs = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/a", "/t/x"), tab(2, 3, None)];
        let rows = build(&[], 0, &tabs, &[]);
        let keys: Vec<Option<RowKey>> = rows.iter().filter(|r| r.selectable).map(|r| r.key.clone()).collect();
        assert_eq!(
            keys,
            [
                Some(RowKey::Repo("/r/a".into())),
                Some(RowKey::Tab { session: None, id: 1 }),
                Some(RowKey::Worktree("/t/x".into())),
                Some(RowKey::Tab { session: None, id: 2 }),
                Some(RowKey::Tab { session: None, id: 3 }),
            ]
        );
        // `other` の見出しは選べないまま
        assert!(rows.iter().filter(|r| matches!(r.kind, RowKind::OtherHeader)).all(|r| !r.selectable && r.key.is_none()));
    }

    #[test]
    fn one_worktree_is_listed_once_even_if_its_tabs_disagree_about_the_repo() {
        // 同じ worktree の行は 1 つだけ（選べる行の鍵が重ならない）。最初に現れたリポジトリの下に置く
        let tabs = [wt_tab(0, 1, "/r/a", "/t/x"), wt_tab(1, 2, "/r/b", "/t/x")];
        assert_eq!(kinds(&tabs), ["repo a", "wt x @1", "tab t1 @2", "tab t2 @2"]);
    }

    #[test]
    fn without_any_repo_the_tabs_are_listed_flat_and_with_none_there_are_no_rows() {
        assert_eq!(kinds(&[tab(0, 1, None), tab(1, 2, None)]), ["tab t1 @0", "tab t2 @0"]);
        assert!(kinds(&[]).is_empty());
    }

    #[test]
    fn repos_with_the_same_name_are_told_apart() {
        let tabs = [tab(0, 1, Some("/x/app")), tab(1, 2, Some("/y/app")), tab(2, 3, Some("/x/other"))];
        let repos: Vec<String> = kinds(&tabs).into_iter().filter(|k| k.starts_with("repo")).collect();
        assert_eq!(repos, ["repo app (x)", "repo app (y)", "repo other"]);
    }

    #[test]
    fn groups_expand_to_their_own_tabs_and_note_hidden_exited_ones() {
        let groups = [
            GroupLine { name: "g1".into(), current: true, expanded: true, exited: false },
            GroupLine { name: "g2".into(), current: false, expanded: true, exited: false },
            GroupLine { name: "g3".into(), current: false, expanded: false, exited: false },
        ];
        let current = [tab(0, 1, None)];
        let others = [("g2".to_string(), vec![TabLine { session: Some("g2".into()), ..tab(0, 9, None) }])];
        let rows = build(&groups, 2, &current, &others);
        let keys: Vec<Option<RowKey>> = rows.iter().filter(|r| r.selectable).map(|r| r.key.clone()).collect();
        assert_eq!(
            keys,
            [
                Some(RowKey::GroupsHeader),
                Some(RowKey::Group("g1".into())),
                Some(RowKey::Tab { session: None, id: 1 }),
                Some(RowKey::Group("g2".into())),
                Some(RowKey::Tab { session: Some("g2".into()), id: 9 }),
                Some(RowKey::Group("g3".into())),
            ]
        );
        assert!(matches!(rows.last().map(|r| &r.kind), Some(RowKind::ExitedNote(2))));
    }

    #[test]
    fn another_sessions_tabs_take_the_same_shape_but_its_repository_and_worktree_rows_are_not_selectable() {
        let group = |name: &str, current| GroupLine { name: name.into(), current, expanded: true, exited: false };
        let other = |tab: TabLine| TabLine { session: Some("g2".into()), ..tab };
        let current = [tab(0, 1, Some("/r/a")), wt_tab(1, 2, "/r/a", "/t/x")];
        // 今のセッションと同じリポジトリ・worktree（鍵が重なってはいけない）
        let others =
            [("g2".to_string(), vec![other(tab(0, 1, Some("/r/a"))), other(wt_tab(1, 2, "/r/a", "/t/x")), other(tab(2, 3, None))])];
        let rows = build(&[group("g1", true), group("g2", false)], 0, &current, &others);
        let shape = |from: usize| -> Vec<String> {
            rows[from..]
                .iter()
                .map(|r| match &r.kind {
                    RowKind::Repo(n) => format!("repo {n} @{}", r.depth),
                    RowKind::Worktree(n) => format!("wt {n} @{}", r.depth),
                    RowKind::Tab(t) => format!("tab {} @{}", t.name, r.depth),
                    RowKind::OtherHeader => format!("other @{}", r.depth),
                    RowKind::Group(g) => format!("group {}", g.name),
                    RowKind::Gap => "gap".to_string(),
                    _ => "?".to_string(),
                })
                .collect()
        };
        let at = rows.iter().position(|r| matches!(&r.kind, RowKind::Group(g) if g.name == "g2")).unwrap();
        assert_eq!(shape(1)[1..5], ["repo a @1", "tab t1 @2", "wt x @2", "tab t2 @3"], "the current session");
        assert_eq!(
            shape(at),
            ["group g2", "repo a @1", "tab t1 @2", "wt x @2", "tab t2 @3", "other @1", "tab t3 @2"],
            "the same shape in another one"
        );
        let keyless: Vec<bool> = rows[at..]
            .iter()
            .filter(|r| matches!(r.kind, RowKind::Repo(_) | RowKind::Worktree(_)))
            .map(|r| r.selectable || r.key.is_some())
            .collect();
        assert_eq!(keyless, [false, false]);
        assert!(rows[at..].iter().filter(|r| matches!(r.kind, RowKind::Tab(_))).all(|r| r.selectable), "its tabs can still be chosen");
    }

    #[test]
    fn a_gap_row_separates_the_groups_and_is_neither_selectable_nor_keyed() {
        let group = |name: &str, current| GroupLine { name: name.into(), current, expanded: false, exited: false };
        let rows = build(&[group("g1", true), group("g2", false), group("g3", false)], 1, &[], &[]);
        let shape: Vec<&str> = rows
            .iter()
            .map(|r| match &r.kind {
                RowKind::GroupsHeader => "header",
                RowKind::Group(_) => "group",
                RowKind::Gap => "gap",
                RowKind::ExitedNote(_) => "note",
                _ => "?",
            })
            .collect();
        // 見出しとグループの間、最後のグループと注の間には入れない。グループの間だけ
        assert_eq!(shape, ["header", "group", "gap", "group", "gap", "group", "note"]);
        for gap in rows.iter().filter(|r| matches!(r.kind, RowKind::Gap)) {
            assert!(!gap.selectable && gap.key.is_none());
        }
        // 1 つのグループなら空行はない
        let one = build(&[group("g1", true)], 0, &[], &[]);
        assert!(one.iter().all(|r| !matches!(r.kind, RowKind::Gap)));
    }

    #[test]
    fn the_current_group_can_be_folded_and_then_hides_its_tabs() {
        let groups = [GroupLine { name: "g1".into(), current: true, expanded: false, exited: false }];
        let current = [tab(0, 1, Some("/r/a")), tab(1, 2, None)];
        let rows = build(&groups, 0, &current, &[]);
        assert_eq!(rows.len(), 2, "only the header and the group");
        assert!(matches!(&rows[1].kind, RowKind::Group(g) if g.name == "g1") && rows[1].selectable);
    }
}
