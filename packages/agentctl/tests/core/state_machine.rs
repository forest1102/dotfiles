//! 状態遷移のテスト: ランダムなユースケースの列を、偽のポートに当てる。
//!
//! 操作（`Op`）:
//! - ユースケース: launch（new / 今の worktree から child）、remove（`--force`・`--delete-branch` の組み合わせ）、メインの remove、
//!   status-check、group new（`--switch` あり・なし、不正な名前、重複）、group remove（`--force` あり・なし）、group list、
//!   project add / remove（Nix のものも）、project list、list
//! - 環境の変化（ユースケースではない）: worktree に未コミットの変更を作る、worktree にコミットする、グループで Claude を起動する
//!
//! 参照モデル（`Model`）: worktree の集合（枝ごとに、変更の有無と、メインに無いコミットの有無）、枝の集合、グループの集合
//! （今のグループ、Claude のペイン数）、Claude のペイン（どのグループの、どこで）、利用者のプロジェクトの集合。
//! 操作ごとに「成功か、どの種類のエラーか」と、launch なら作られる枝の名前を、モデルが予言し、実際の結果と突き合わせる。
//!
//! 毎回の操作のあとに確かめる不変条件（`check_invariants`）:
//! - git の worktree はメインとモデルの worktree だけで、メインは消えない。枝の集合はモデルと一致する
//! - 作った worktree はディレクトリがあり、`status-check` の対象になる（断られない）
//! - Zellij のグループの集合と今のグループはモデルと一致し、Claude のいるグループは `--force` なしでは消えない
//! - `list` が返す Claude のペインは、モデルのペインと一致する（消した worktree・グループの中のペインは無い）
//! - `project list` は、Nix のプロジェクトと利用者のプロジェクトの和集合
//!
//! 件数は `PROPTEST_CASES` で変えられる（既定は 256）。

use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

use crate::common::*;
use agentctl::core::error::Kind;
use proptest::prelude::*;
use proptest::sample::select;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use serde_json::Value;

const BASES: [&str; 3] = ["a", "b", "feat/x"];
const GROUPS: [&str; 5] = ["g1", "g2", "g3", "-bad", "home"];
const USER_PROJECTS: [&str; 3] = ["/world/p0", "/world/p1", "/world/p2"];
const NIX_PROJECT: &str = "/world/nix";

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Place {
    Main,
    Worktree(String),
}

#[derive(Clone, Debug)]
enum Op {
    Launch { base: &'static str, child_of: Option<String> },
    Remove { branch: String, force: bool, delete_branch: bool },
    RemoveMain,
    StatusCheck(String),
    GroupNew { name: &'static str, switch: bool },
    GroupRemove { name: &'static str, force: bool },
    GroupList,
    ProjectAdd(&'static str),
    ProjectRemove(&'static str),
    ProjectList,
    List,
    Dirty(String),
    Commit(String),
    StartClaude { group: String, at: Place },
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Expect {
    None,
    Ok,
    Err(Kind),
    Launched(String),
}

#[derive(Clone, Debug)]
struct Worktree {
    dirty: bool,
    ahead: bool,
}

#[derive(Clone, Debug)]
struct Group {
    current: bool,
}

#[derive(Clone, Debug)]
struct Model {
    worktrees: BTreeMap<String, Worktree>,
    branches: BTreeSet<String>,
    groups: BTreeMap<String, Group>,
    panes: Vec<(String, Place)>,
    user_projects: BTreeSet<&'static str>,
    expect: Expect,
}

fn dir_name(branch: &str) -> String {
    branch.replace('/', "-")
}

fn path_of(place: &Place) -> PathBuf {
    match place {
        Place::Main => PathBuf::from("/world/repo"),
        Place::Worktree(branch) => PathBuf::from("/world/repo/.claude/worktrees").join(dir_name(branch)),
    }
}

impl Model {
    fn next_branch(&self, base: &str) -> String {
        let taken_dirs: BTreeSet<String> = self.worktrees.keys().map(|branch| dir_name(branch)).collect();
        (1..)
            .map(|n| if n == 1 { base.to_string() } else { format!("{base}-{n}") })
            .find(|candidate| !self.branches.contains(candidate) && !taken_dirs.contains(&dir_name(candidate)))
            .unwrap()
    }

    fn running_claude_in(&self, group: &str) -> bool {
        self.panes.iter().any(|(owner, _)| owner == group)
    }
}

struct Reference;

impl ReferenceStateMachine for Reference {
    type State = Model;
    type Transition = Op;

    fn init_state() -> BoxedStrategy<Model> {
        Just(Model {
            worktrees: BTreeMap::new(),
            branches: ["main".to_string()].into(),
            groups: [("home".to_string(), Group { current: true })].into(),
            panes: Vec::new(),
            user_projects: BTreeSet::new(),
            expect: Expect::None,
        })
        .boxed()
    }

    fn transitions(state: &Model) -> BoxedStrategy<Op> {
        let mut options: Vec<(u32, BoxedStrategy<Op>)> = vec![
            (4, (select(BASES.to_vec())).prop_map(|base| Op::Launch { base, child_of: None }).boxed()),
            (1, Just(Op::RemoveMain).boxed()),
            (2, (select(GROUPS.to_vec()), any::<bool>()).prop_map(|(name, switch)| Op::GroupNew { name, switch }).boxed()),
            (2, (select(GROUPS.to_vec()), any::<bool>()).prop_map(|(name, force)| Op::GroupRemove { name, force }).boxed()),
            (1, Just(Op::GroupList).boxed()),
            (2, select(USER_PROJECTS.iter().copied().chain([NIX_PROJECT]).collect::<Vec<_>>()).prop_map(Op::ProjectAdd).boxed()),
            (2, select(USER_PROJECTS.iter().copied().chain([NIX_PROJECT]).collect::<Vec<_>>()).prop_map(Op::ProjectRemove).boxed()),
            (1, Just(Op::ProjectList).boxed()),
            (1, Just(Op::List).boxed()),
        ];
        let branches: Vec<String> = state.worktrees.keys().cloned().collect();
        if !branches.is_empty() {
            let pick = || select(branches.clone());
            options
                .push((4, (select(BASES.to_vec()), pick()).prop_map(|(base, parent)| Op::Launch { base, child_of: Some(parent) }).boxed()));
            options.push((
                5,
                (pick(), any::<bool>(), any::<bool>())
                    .prop_map(|(branch, force, delete_branch)| Op::Remove { branch, force, delete_branch })
                    .boxed(),
            ));
            options.push((2, pick().prop_map(Op::StatusCheck).boxed()));
            options.push((3, pick().prop_map(Op::Dirty).boxed()));
            options.push((3, pick().prop_map(Op::Commit).boxed()));
        }
        let groups: Vec<String> = state.groups.keys().cloned().collect();
        if !groups.is_empty() {
            let places: Vec<Place> = std::iter::once(Place::Main).chain(branches.iter().cloned().map(Place::Worktree)).collect();
            options.push((4, (select(groups), select(places)).prop_map(|(group, at)| Op::StartClaude { group, at }).boxed()));
        }
        proptest::strategy::Union::new_weighted(options).boxed()
    }

    /// 縮小で前の操作が消えても、今の状態で意味のない操作は外す。
    fn preconditions(state: &Model, op: &Op) -> bool {
        match op {
            Op::Launch { child_of: Some(parent), .. } => state.worktrees.contains_key(parent),
            Op::Remove { branch, .. } | Op::StatusCheck(branch) | Op::Dirty(branch) | Op::Commit(branch) => {
                state.worktrees.contains_key(branch)
            }
            Op::StartClaude { group, at } => {
                state.groups.contains_key(group)
                    && match at {
                        Place::Main => true,
                        Place::Worktree(branch) => state.worktrees.contains_key(branch),
                    }
            }
            _ => true,
        }
    }

    fn apply(mut state: Model, op: &Op) -> Model {
        state.expect = Expect::Ok;
        match op {
            Op::Launch { base, child_of } => {
                let branch = state.next_branch(base);
                let ahead = child_of.as_ref().is_some_and(|parent| state.worktrees[parent].ahead);
                state.branches.insert(branch.clone());
                state.worktrees.insert(branch.clone(), Worktree { dirty: false, ahead });
                state.expect = Expect::Launched(branch);
            }
            Op::Remove { branch, force, delete_branch } => {
                let worktree = &state.worktrees[branch];
                if !force && worktree.dirty {
                    state.expect = Expect::Err(Kind::Dirty);
                } else if !force && *delete_branch && worktree.ahead {
                    state.expect = Expect::Err(Kind::Unmerged);
                } else {
                    state.worktrees.remove(branch);
                    if *delete_branch {
                        state.branches.remove(branch);
                    }
                    state.panes.retain(|(_, place)| place != &Place::Worktree(branch.clone()));
                }
            }
            Op::RemoveMain => state.expect = Expect::Err(Kind::Invalid),
            Op::StatusCheck(_) | Op::GroupList | Op::ProjectList | Op::List => {}
            Op::GroupNew { name, switch } => {
                if name.starts_with('-') || state.groups.contains_key(*name) {
                    state.expect = Expect::Err(Kind::Invalid);
                } else {
                    if *switch {
                        state.groups.values_mut().for_each(|group| group.current = false);
                    }
                    state.groups.insert(name.to_string(), Group { current: *switch });
                }
            }
            Op::GroupRemove { name, force } => match state.groups.get(*name) {
                None => state.expect = Expect::Err(Kind::NotFound),
                Some(group) if !force && (group.current || state.running_claude_in(name)) => state.expect = Expect::Err(Kind::Refused),
                Some(_) => {
                    state.groups.remove(*name);
                    state.panes.retain(|(group, _)| group != name);
                }
            },
            Op::ProjectAdd(path) if *path == NIX_PROJECT => state.expect = Expect::Err(Kind::Refused),
            Op::ProjectAdd(path) => {
                state.user_projects.insert(path);
            }
            Op::ProjectRemove(path) if *path == NIX_PROJECT => state.expect = Expect::Err(Kind::Refused),
            Op::ProjectRemove(path) => {
                if !state.user_projects.remove(path) {
                    state.expect = Expect::Err(Kind::NotFound);
                }
            }
            Op::Dirty(branch) => {
                state.worktrees.get_mut(branch).unwrap().dirty = true;
                state.expect = Expect::None;
            }
            Op::Commit(branch) => {
                let worktree = state.worktrees.get_mut(branch).unwrap();
                (worktree.dirty, worktree.ahead) = (false, true);
                state.expect = Expect::None;
            }
            Op::StartClaude { group, at } => {
                state.panes.push((group.clone(), at.clone()));
                state.expect = Expect::None;
            }
        }
        state
    }
}

struct Sut {
    world: World,
    repo: TestRepo,
    /// 変更のたびに内容を変えるための数（同じ内容では、変更にならない）。
    edits: u32,
    tabs: u64,
}

impl Sut {
    fn run(&self, args: &[&str]) -> Run {
        self.world.run(args)
    }

    fn matches(&self, run: &Run, expect: &Expect, what: &Op) {
        match expect {
            Expect::None => {}
            Expect::Ok => assert!(run.is_ok(), "{what:?} should succeed, but: {:?}", run.error().message),
            Expect::Err(kind) => assert_eq!(run.is_ok().then_some(()), None, "{what:?} should fail with {kind:?}"),
            Expect::Launched(branch) => assert_eq!(run.json()["branch"], Value::from(branch.as_str()), "{what:?}"),
        }
        if let Expect::Err(kind) = expect {
            assert_eq!(&run.kind(), kind, "{what:?}: {}", run.error().message);
        }
    }
}

impl StateMachineTest for Sut {
    type SystemUnderTest = Sut;
    type Reference = Reference;

    fn init_test(_: &Model) -> Sut {
        let world = World::new();
        let repo = world.repo("repo");
        world.zellij.session("home").current();
        for path in USER_PROJECTS {
            world.mkdir(std::path::Path::new(path));
        }
        world.mkdir(std::path::Path::new(NIX_PROJECT));
        world.config(&format!("[[projects]]\npath = \"{NIX_PROJECT}\"\nclaude_config_dir = \"/acc\"\n"));
        Sut { world, repo, edits: 0, tabs: 0 }
    }

    fn apply(mut sut: Sut, model: &Model, op: Op) -> Sut {
        let path = |place: &Place| path_of(place).to_string_lossy().into_owned();
        let wt = |branch: &String| path(&Place::Worktree(branch.clone()));
        let run = match &op {
            Op::Launch { base, child_of: None } => {
                Some(sut.run(&["launch", "--cwd", "/world/repo", "--target", "new", "--branch", base, "--json"]))
            }
            Op::Launch { base, child_of: Some(parent) } => {
                Some(sut.run(&["launch", "--cwd", &wt(parent), "--target", "child", "--branch", base, "--json"]))
            }
            Op::Remove { branch, force, delete_branch } => {
                let mut args = vec!["remove", "--path"];
                let target = wt(branch);
                args.push(&target);
                args.extend(force.then_some("--force"));
                args.extend(delete_branch.then_some("--delete-branch"));
                Some(sut.run(&args))
            }
            Op::RemoveMain => Some(sut.run(&["remove", "--path", "/world/repo", "--force"])),
            Op::StatusCheck(branch) => {
                let run = sut.run(&["status-check", "--path", &wt(branch)]);
                let worktree = &model.worktrees[branch];
                let out = run.json();
                assert_eq!(
                    (out["dirty"].as_bool(), out["branch_merged"].as_bool()),
                    (Some(worktree.dirty), Some(!worktree.ahead)),
                    "{op:?}"
                );
                Some(run)
            }
            Op::GroupNew { name, switch } => {
                let mut args = vec!["group", "new", "--cwd", "/world/repo"];
                args.extend(switch.then_some("--switch"));
                args.extend(["--", name]);
                Some(sut.run(&args))
            }
            Op::GroupRemove { name, force } => {
                let mut args = vec!["group", "remove"];
                args.extend(force.then_some("--force"));
                args.extend(["--", name]);
                Some(sut.run(&args))
            }
            Op::GroupList => {
                let run = sut.run(&["group", "list"]);
                for group in run.json().as_array().unwrap() {
                    let name = group["name"].as_str().unwrap();
                    let expected = model.panes.iter().filter(|(owner, _)| owner == name).count();
                    assert_eq!(group["agents"]["total"], expected, "{name} in {op:?}");
                }
                Some(run)
            }
            Op::ProjectAdd(path) => Some(sut.run(&["project", "add", path])),
            Op::ProjectRemove(path) => Some(sut.run(&["project", "remove", path])),
            Op::ProjectList => Some(sut.run(&["project", "list"])),
            Op::List => Some(sut.run(&["list", "--json"])),
            Op::Dirty(branch) => {
                sut.edits += 1;
                sut.world.write(&path_of(&Place::Worktree(branch.clone())).join("scratch.txt"), &sut.edits.to_string());
                None
            }
            Op::Commit(branch) => {
                sut.edits += 1;
                let dir = path_of(&Place::Worktree(branch.clone()));
                sut.world.write(&dir.join("work.txt"), &sut.edits.to_string());
                sut.repo.commit_in(&dir);
                None
            }
            Op::StartClaude { group, at } => {
                sut.tabs += 1;
                sut.world.zellij.session(group).claude(sut.tabs, &path_of(at), IDLE_SCREEN);
                None
            }
        };
        if let Some(run) = run {
            sut.matches(&run, &model.expect, &op);
        }
        sut
    }

    fn check_invariants(sut: &Sut, model: &Model) {
        let world = &sut.world;

        let listed: BTreeSet<PathBuf> = sut.repo.worktrees().into_iter().collect();
        let expected: BTreeSet<PathBuf> =
            std::iter::once(Place::Main).chain(model.worktrees.keys().cloned().map(Place::Worktree)).map(|place| path_of(&place)).collect();
        assert_eq!(listed, expected);
        assert_eq!(sut.repo.branches().into_iter().collect::<BTreeSet<_>>(), model.branches);

        for branch in model.worktrees.keys() {
            let dir = path_of(&Place::Worktree(branch.clone()));
            assert!(world.is_dir(&dir), "{branch}");
            let check = world.run(&["status-check", "--path", dir.to_str().unwrap()]);
            assert!(check.is_ok(), "{branch}: {}", check.error().message);
        }

        let mut names = world.zellij.group_names();
        names.sort();
        assert_eq!(names, model.groups.keys().cloned().collect::<Vec<_>>());
        let current = model.groups.iter().find(|(_, group)| group.current).map(|(name, _)| name.clone());
        assert_eq!(world.zellij.current_group(), current);

        let listing = world.run(&["list", "--json"]).json();
        let mut seen: Vec<(String, String)> = listing
            .as_array()
            .unwrap()
            .iter()
            .map(|pane| (pane["zellij_session"].as_str().unwrap().to_string(), pane["cwd"].as_str().unwrap().to_string()))
            .collect();
        let mut want: Vec<(String, String)> =
            model.panes.iter().map(|(group, place)| (group.clone(), path_of(place).to_string_lossy().into_owned())).collect();
        assert!(seen.iter().all(|(group, _)| names.contains(group)), "a pane outside the existing groups: {seen:?}");
        seen.sort();
        want.sort();
        assert_eq!(seen, want);

        let projects = world.run(&["project", "list"]).json();
        let listed: BTreeSet<String> =
            projects.as_array().unwrap().iter().map(|project| project["path"].as_str().unwrap().to_string()).collect();
        let want: BTreeSet<String> = model.user_projects.iter().map(|path| path.to_string()).chain([NIX_PROJECT.to_string()]).collect();
        assert_eq!(listed, want);
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]
    #[test]
    fn the_use_cases_keep_the_worktrees_groups_and_projects_in_line_with_the_model(sequential 1..30 => Sut);
}
