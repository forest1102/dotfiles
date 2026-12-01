//! workspaces の view（タブの木）の状態機械を、ランダムな操作の列で確かめる。
//!
//! 操作: タブの切り替え、他のセッションの行のクリック（展開・折りたたみ）、他のセッションのタブの到着、タイマー、
//! メニューからのタブの名前の変更と閉じる操作。view はタブの名前や並びを自分では変えないので、
//! 名前の変更・閉じる操作・フォーカスの移動は、Zellij が返すはずの `TabUpdate`（`Event::Tabs`）を返して反映する。
//! 参照モデル: タブ（id と名前、並び順＝位置）、アクティブなタブ、最近使った順（切り替えの履歴）、他のセッションの展開と読み込み済みのタブを、
//! 実装を呼ばずに別に持つ。view のペインはタブ 1 にあり、タブ 1 は閉じない（サイドバー自身が消えるため）。
//! 不変条件: 画面は今のセッションのタブを位置の順に 1 回ずつ出し、◆ はアクティブなタブだけ／展開した他のセッションのタブだけがその下に出る／
//! アクティブなタブを閉じるときは最近使ったタブ（なければ左隣、なければ先頭）へ先に移る／閉じるのがアクティブでなければ移らない／
//! 自分のタブがアクティブになったとき、タイマーのとき（アクティブなときだけ）にセッションと、展開した他のセッションのタブを取り直す。

use crate::common::running;
use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use zellij_plugin_kit::core::event::Event;
use zellij_plugin_kit::core::layout::TabRef;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;
use zellij_plugin_kit::testing::{choose, left_click, opened_menu, right_click, screen};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::Fx;

#[derive(Debug, Clone)]
enum Step {
    Switch(u64),
    ClickOther,
    OtherTabsArrive,
    Timer,
    Rename(u64),
    Close(u64),
}

#[derive(Debug, Clone)]
struct Model {
    /// 位置の順（添字が位置）。
    tabs: Vec<(u64, String)>,
    active: u64,
    mru: Vec<u64>,
    expanded: bool,
    other_loaded: bool,
    clicks: u64,
}

#[derive(Debug, Default, PartialEq)]
struct Expect {
    sessions: bool,
    other_tabs: bool,
    rename: Option<(u64, String)>,
    close: Option<u64>,
    focus_position: Option<usize>,
}

/// 自分（タブ 1）がアクティブになったか。
fn became_visible(before: u64, after: u64) -> bool {
    after == 1 && before != 1
}

impl Model {
    fn fetch(&self, expect: &mut Expect) {
        expect.sessions = true;
        expect.other_tabs = self.expanded;
    }

    fn visit(&mut self, id: u64) {
        self.mru.retain(|other| *other != id);
        self.mru.insert(0, id);
        self.active = id;
    }

    fn position(&self, id: u64) -> usize {
        self.tabs.iter().position(|(other, _)| *other == id).unwrap()
    }

    /// 閉じるタブの次に見るタブ。最近使った順、なければ左隣、なければ先頭。
    fn successor(&self, closing: u64) -> u64 {
        if let Some(id) = self.mru.iter().find(|id| **id != closing && self.tabs.iter().any(|(t, _)| t == *id)) {
            return *id;
        }
        let at = self.position(closing);
        let others: Vec<u64> = self.tabs.iter().map(|(id, _)| *id).filter(|id| *id != closing).collect();
        if at > 0 {
            self.tabs[at - 1].0
        } else {
            others[0]
        }
    }

    fn step(&mut self, step: &Step) -> Expect {
        let mut expect = Expect::default();
        match step {
            Step::Switch(id) => {
                let before = self.active;
                self.visit(*id);
                if became_visible(before, *id) {
                    self.fetch(&mut expect);
                }
            }
            Step::ClickOther => {
                self.clicks += 1;
                self.expanded = !self.expanded;
                expect.other_tabs = self.expanded;
            }
            Step::OtherTabsArrive => self.other_loaded = true,
            Step::Timer => {
                if self.active == 1 {
                    self.fetch(&mut expect);
                }
            }
            Step::Rename(id) => {
                let name = format!("renamed{id}");
                let at = self.position(*id);
                self.tabs[at].1 = name.clone();
                expect.rename = Some((*id, name));
            }
            Step::Close(id) => {
                expect.close = Some(*id);
                if self.active == *id {
                    let next = self.successor(*id);
                    expect.focus_position = Some(self.position(next));
                    self.tabs.retain(|(t, _)| t != id);
                    self.mru.retain(|t| t != id);
                    let before = self.active;
                    self.visit(next);
                    if became_visible(before, next) {
                        self.fetch(&mut expect);
                    }
                } else {
                    self.tabs.retain(|(t, _)| t != id);
                    self.mru.retain(|t| t != id);
                }
            }
        }
        expect
    }
}

impl ReferenceStateMachine for Model {
    type State = Model;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Model> {
        // どのタブから始めてもよい。最近使った順が空に近いと、閉じたあとの行き先は左隣になる
        (1..=3u64)
            .prop_map(|active| Model {
                tabs: (1..=3).map(|id| (id, format!("t{id}"))).collect(),
                active,
                mru: vec![active],
                expanded: false,
                other_loaded: false,
                clicks: 0,
            })
            .boxed()
    }

    fn transitions(state: &Model) -> BoxedStrategy<Step> {
        let ids: Vec<u64> = state.tabs.iter().map(|(id, _)| *id).collect();
        let closable: Vec<u64> = ids.iter().copied().filter(|id| *id != 1).collect();
        let mut choices: Vec<(u32, BoxedStrategy<Step>)> = vec![
            (4, prop::sample::select(ids.clone()).prop_map(Step::Switch).boxed()),
            (2, Just(Step::ClickOther).boxed()),
            (1, Just(Step::OtherTabsArrive).boxed()),
            (2, Just(Step::Timer).boxed()),
            (2, prop::sample::select(ids).prop_map(Step::Rename).boxed()),
        ];
        if !closable.is_empty() {
            choices.push((2, prop::sample::select(closable).prop_map(Step::Close).boxed()));
        }
        proptest::strategy::Union::new_weighted(choices).boxed()
    }

    fn apply(mut state: Model, step: &Step) -> Model {
        state.step(step);
        state
    }

    fn preconditions(state: &Model, step: &Step) -> bool {
        let exists = |id: &u64| state.tabs.iter().any(|(t, _)| t == id);
        match step {
            Step::Switch(id) | Step::Rename(id) => exists(id),
            Step::Close(id) => *id != 1 && exists(id) && state.tabs.len() > 1,
            _ => true,
        }
    }
}

/// 色を含む描画（反転は ANSI だけの違いなので、色を含めて比べる）。
fn drawn(view: &mut View) -> Vec<String> {
    view.handle(Event::Resize { rows: 20, cols: 32 });
    view.draw(20, 32)
}

struct Sut {
    view: View,
    model: Model,
    /// 直前の操作のあとの画面。変わったのに「見た目が変わった」と言わなければ、画面が古いままになる。
    last_screen: Vec<String>,
}

fn zellij_tabs(model: &Model) -> Vec<TabRef> {
    model
        .tabs
        .iter()
        .enumerate()
        .map(|(position, (id, name))| TabRef { position, tab_id: *id, name: name.clone(), active: *id == model.active })
        .collect()
}

fn has(effects: &[Fx], wanted: &Cmd) -> bool {
    effects.contains(&Fx::Run(wanted.clone()))
}

fn other_tabs_cmd() -> Cmd {
    Cmd::SessionTabs { session: "other".into() }
}

/// 名前の行でメニューを開き、項目を選ぶ。
fn pick(view: &mut View, tab: &str, label: &str, input: Option<&str>) -> Vec<Fx> {
    let line = screen(view, 20, 32).line_of(&format!(" {tab}"));
    let spec = opened_menu(&view.handle(right_click(line))).expect("the menu of the tab");
    let result = choose(&spec, label, input).unwrap_or_else(|| panic!("no item {label}"));
    view.handle(Event::MenuResult(result))
}

impl StateMachineTest for Sut {
    type SystemUnderTest = Sut;
    type Reference = Model;

    fn init_test(ref_state: &Model) -> Sut {
        let mut view = running(View::default(), ref_state.active);
        let last_screen = drawn(&mut view);
        view.take_dirty();
        Sut { view, model: ref_state.clone(), last_screen }
    }

    fn apply(mut sut: Sut, _: &Model, step: Step) -> Sut {
        let before = sut.model.clone();
        let click_at = (before.clicks + 1) * 1000;
        let expect = sut.model.step(&step);
        let view = &mut sut.view;
        let effects: Vec<Fx> = match &step {
            Step::Switch(_) => view.handle(Event::Tabs(zellij_tabs(&sut.model))),
            Step::ClickOther => {
                let line = screen(view, 20, 32).line_of("other");
                view.handle(left_click(line, click_at))
            }
            Step::OtherTabsArrive => {
                let json = r#"[{"position":0,"tab_id":9,"name":"remote","active":true}]"#;
                view.handle(Event::CmdDone { cmd: other_tabs_cmd(), result: Ok(json.into()) })
            }
            Step::Timer => view.handle(Event::Timer),
            Step::Rename(id) => {
                let old = before.tabs.iter().find(|(t, _)| t == id).unwrap().1.clone();
                let mut effects = pick(view, &old, "Rename tab", Some(&format!("renamed{id}")));
                effects.extend(view.handle(Event::Tabs(zellij_tabs(&sut.model))));
                effects
            }
            Step::Close(id) => {
                let name = before.tabs.iter().find(|(t, _)| t == id).unwrap().1.clone();
                let mut effects = pick(view, &name, "Close tab", None);
                // Zellij は閉じて、フォーカスの移動があればそのタブをアクティブにして知らせる
                effects.extend(view.handle(Event::Tabs(zellij_tabs(&sut.model))));
                effects
            }
        };
        assert_eq!(has(&effects, &Cmd::ListSessions), expect.sessions, "asking for the sessions after {step:?}");
        assert_eq!(has(&effects, &other_tabs_cmd()), expect.other_tabs, "asking for the tabs of the other session after {step:?}");
        let renamed = effects.iter().find_map(|fx| match fx {
            Fx::RenameTab { tab_id, name } => Some((*tab_id, name.clone())),
            _ => None,
        });
        assert_eq!(renamed, expect.rename);
        let closed = effects.iter().find_map(|fx| match fx {
            Fx::CloseTab { tab_id } => Some(*tab_id),
            _ => None,
        });
        assert_eq!(closed, expect.close);
        let focus = effects.iter().find_map(|fx| match fx {
            Fx::FocusTab { position } => Some(*position),
            _ => None,
        });
        // 閉じる操作の前の並びでの位置。閉じるのがアクティブでないときは移らない
        assert_eq!(focus, expect.focus_position, "moving before closing after {step:?}");

        let dirty = view.take_dirty();
        let shown = screen(view, 20, 32);
        // 反転（選択）は ANSI だけの違いなので、色を含む描画で比べる
        let drawn = drawn(view);
        assert!(dirty || drawn == sut.last_screen, "the screen changed after {step:?} but the view did not ask to be redrawn");
        sut.last_screen = drawn;
        let here = shown.line_of("▼ main");
        let other_row = shown.lines.iter().position(|l| l.contains("other")).expect("the other session is listed");
        let names = |from: usize, to: usize| -> Vec<(bool, String)> {
            shown.lines[from..to]
                .iter()
                .filter_map(|l| {
                    let l = l.trim();
                    l.strip_prefix("◆ ").map(|n| (true, n.to_string())).or_else(|| l.strip_prefix("◇ ").map(|n| (false, n.to_string())))
                })
                .collect()
        };
        let (mine, theirs) = if other_row > here {
            (names(here, other_row), names(other_row, shown.lines.len()))
        } else {
            (names(here, shown.lines.len()), names(other_row, here))
        };
        let wanted: Vec<(bool, String)> = sut.model.tabs.iter().map(|(id, n)| (*id == sut.model.active, n.clone())).collect();
        assert_eq!(mine, wanted, "the tabs of this session in their order, only the active one marked");
        let wanted_other: Vec<(bool, String)> =
            if sut.model.expanded && sut.model.other_loaded { vec![(true, "remote".into())] } else { vec![] };
        assert_eq!(theirs, wanted_other);
        assert_eq!(shown.lines[other_row].contains('▼'), sut.model.expanded);
        sut
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_tab_tree_follows_the_tabs_and_asks_zellij_only_when_it_should(sequential 1..40 => Sut);
}
