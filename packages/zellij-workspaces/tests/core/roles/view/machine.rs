//! workspaces の view（タブの木）の状態機械を、ランダムな操作の列で確かめる。
//!
//! 操作: タブの切り替え、他のセッションの行のクリック（展開・折りたたみ）、今のセッションの畳み（矢印のクリック）、
//! 今のセッションの名前のクリック（タブの追加）、走査による他のセッションのタブの変化、タイマー、
//! メニューからのタブの名前の変更と閉じる操作、daemon が配るタブの場所（リポジトリと linked worktree）の変化、
//! リポジトリと worktree の行の右クリック（選んでメニューを開く）、フォーカスを借りる（keybind）・返す（Esc）。view はタブの名前や並びを自分では変えないので、
//! 名前の変更・閉じる操作・フォーカスの移動は、Zellij が返すはずの `TabUpdate`（`Event::Tabs`）を返して反映する。
//! 参照モデル: タブ（id と名前、並び順＝位置）とその場所、アクティブなタブ、最近使った順（切り替えの履歴）、今のセッションを畳んでいるか、他のセッションの展開とそのタブ、
//! フォーカスを借りているか、選んでいる行（借りたときの今のタブの行・畳んでいれば今のグループの行、右クリックで選んだリポジトリ・worktree の行）を、
//! 実装を呼ばずに別に持つ。view のペインはタブ 1 にあり、タブ 1 は閉じない（サイドバー自身が消えるため）。
//! 走査が生きている group を 1 回見失っても、描く木から生きている group が消えない（`Miss`）／確かめの走査は、予約済みの一番遅い予定が今から 1.5 秒後より前なら予約する（予定と `SetTimeout(1.5)` は必ず対）。
//! 不変条件: 画面は今のセッションのタブを 1 回ずつ出し（畳んでいる間は 0 件）、◆ はアクティブなタブだけ／展開した他のセッションのタブだけがその下に出る／
//! タブの並びは、リポジトリ（最初に現れた順）ごとにメインのチェックアウトのタブ、worktree（最初に現れた順）ごとのタブ、そのあとに場所のないタブ（それぞれ位置の順）／
//! 選択の帯は、フォーカスを借りているあいだだけ、選んだ行に出る（借りていないときは、右クリックで選んだ行があっても帯は出ない）／
//! 借りるときは今のタブの行（畳んでいれば今のグループの行）から始まり、Esc で返すと選択は消える／
//! 今のタブの帯は 1 行以下で、左端の棒と同じ行（色で見る）／最下行は `+ New`／名前のクリックは今のセッションに新しいタブを足し（畳んでいれば開く）、矢印のクリックは何も実行せず開閉だけする／
//! アクティブなタブを閉じるときは最近使ったタブ（なければ左隣、なければ先頭）へ先に移る／閉じるのがアクティブでなければ移らない／
//! コマンドは走らせない。セッションの走査（`RefreshSessions`）を頼むのは、自分のタブが前に出たときと、タイマー（アクティブなときだけ。追加のタイマーが先に鳴ったときは、アクティブでなくても）。
//! 鳴った時刻が追加の予定時刻に届いていないタイマーは周期のタイマーで、鳴らし直す。予定時刻を過ぎて鳴ったものは追加の分で、走査だけして鳴らし直さない（鎖は 1 本）。
//! 開き具合を変える操作は、そのたびに変えた分を保存する（`SetFold`）。

use crate::common::{pane_height_for_tree, running, sessions, tree_screen};
use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::TabRef;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;
use zellij_plugin_kit::testing::{choose, left_click, opened_menu, right_click};
use zellij_workspaces::core::roles::view::View;
use std::collections::BTreeMap;
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Group, Place, Repos, SessionTab};
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_workspaces::core::{Fx, Incoming, Outgoing};

#[derive(Debug, Clone)]
enum Step {
    Switch(u64),
    ClickOther,
    FoldCurrent,
    AddTab,
    OtherTabsChange(usize),
    /// 走査が、生きている `other` を、ないものとして報告する（書き込み中のメタデータを読んだとき）。
    Miss,
    /// 他の view が配った、確かめ済みの一覧（今と同じ内容）。
    Push,
    /// タイマーが鳴る。時計を `u64` ミリ秒進める（追加の予定時刻より前か後か、前の走査から 5 秒たつかたたないか、の両方を通る）。
    Timer(u64),
    Rename(u64),
    Close(u64),
    /// daemon が、タブの場所を配り直す（そのタブの場所だけが変わる）。
    Place(u64, Spot),
    /// リポジトリか worktree の行（ラベル）を右クリックする。
    MenuOnPlace(&'static str),
    /// `focus` の keybind でフォーカスを借りる（アクティブなタブの view だけが応える）。
    Focus,
    /// Esc でフォーカスを返す。
    Esc,
}

/// 選んでいる行。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Sel {
    /// 借りたときのアクティブなタブの行。
    Tab(u64),
    /// 今のグループの行（借りたとき、今のグループが畳まれていた）。
    Group,
    /// 右クリックで選んだリポジトリ・worktree の行のラベル。
    Place(&'static str),
}

/// タブの場所。`App` と `Lib` はメインのチェックアウト、`Feat` と `Fix` は `app` の linked worktree。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Spot {
    Loose,
    App,
    Lib,
    Feat,
    Fix,
}

const SPOTS: [Spot; 5] = [Spot::Loose, Spot::App, Spot::Lib, Spot::Feat, Spot::Fix];

/// メインのリポジトリと、linked worktree のルート。
type SpotPlace = (&'static str, Option<&'static str>);

impl Spot {
    /// メインのリポジトリと、linked worktree のルート。
    fn place(self) -> Option<SpotPlace> {
        match self {
            Spot::Loose => None,
            Spot::App => Some(("/r/app", None)),
            Spot::Lib => Some(("/r/lib", None)),
            Spot::Feat => Some(("/r/app", Some("/t/feat"))),
            Spot::Fix => Some(("/r/app", Some("/t/fix"))),
        }
    }
}

/// 画面での、リポジトリの行と worktree の行のラベル（`screen` はリポジトリのアイコンを消し、worktree のアイコンを `⎇` にする）。
fn label(path: &str, worktree: bool) -> String {
    let name = path.rsplit('/').next().unwrap_or_default();
    if worktree {
        format!("\u{2387} {name}")
    } else {
        name.to_string()
    }
}

const PLACE_ROWS: [&str; 4] = ["app", "lib", "\u{2387} feat", "\u{2387} fix"];

#[derive(Debug, Clone)]
struct Model {
    /// 位置の順（添字が位置）。
    tabs: Vec<(u64, String)>,
    active: u64,
    mru: Vec<u64>,
    expanded: bool,
    current_folded: bool,
    /// 他のセッションにあるタブの数（名前は `OTHER_TABS` の先頭から）。
    other_count: usize,
    /// 直前の自分の走査が `other` を見失った（残してある）。続けて見失うと、消えたと認める。
    suspect: bool,
    /// 追加の走査（確かめの走査）の予定時刻（ミリ秒）。
    extra_due: Vec<u64>,
    /// 時計（ミリ秒）と、前に走査を頼んだ時刻（ミリ秒）。
    now_ms: u64,
    last_scan_ms: Option<u64>,
    clicks: u64,
    /// タブの場所（ないタブは場所なし）。
    spots: BTreeMap<u64, Spot>,
    /// フォーカスを借りているか。借りているあいだだけ、選択の帯が出る。
    leased: bool,
    /// 選んでいる行。他の行を押すと外れ、フォーカスを返すと消える。
    sel: Option<Sel>,
}

#[derive(Debug, Default, PartialEq)]
struct Expect {
    /// 開き具合を変える操作か（変えたら保存する）。
    folds_saved: bool,
    rename: Option<(u64, String)>,
    close: Option<u64>,
    focus_position: Option<usize>,
    new_tab: bool,
    /// セッションを走査し直すか（タイマーのとき、自分のタブが前に出たとき）。
    refresh: bool,
    /// 確かめの走査のタイマーを新しく予約するか。
    confirm_timer: bool,
    /// 周期のタイマー（`TICK_SECS`）を鳴らし直すか。
    rearm: bool,
}

/// 自分（タブ 1）がアクティブになったか。
fn became_visible(before: u64, after: u64) -> bool {
    after == 1 && before != 1
}

const OTHER_TABS: [&str; 3] = ["remote", "extra", "more"];

impl Model {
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

    fn spot(&self, id: u64) -> Spot {
        self.spots.get(&id).copied().unwrap_or(Spot::Loose)
    }

    /// 木に出る今のセッションのタブの順。リポジトリ（最初に現れた順）ごとに、メインのチェックアウトのタブ、
    /// worktree（最初に現れた順）ごとのタブ。そのあとに場所のないタブ。どれも位置の順。
    fn shown_order(&self) -> Vec<u64> {
        let places: Vec<(u64, Option<SpotPlace>)> =self.tabs.iter().map(|(id, _)| (*id, self.spot(*id).place())).collect();
        let mut repos: Vec<&str> = Vec::new();
        for (_, place) in &places {
            if let Some((repo, _)) = place {
                if !repos.contains(repo) {
                    repos.push(repo);
                }
            }
        }
        let mut order = Vec::new();
        for repo in repos {
            order.extend(places.iter().filter(|(_, place)| *place == Some((repo, None))).map(|(id, _)| *id));
            let mut worktrees: Vec<&str> = Vec::new();
            for (_, place) in &places {
                if let Some((r, Some(worktree))) = place {
                    if *r == repo && !worktrees.contains(worktree) {
                        worktrees.push(worktree);
                    }
                }
            }
            for worktree in worktrees {
                order.extend(places.iter().filter(|(_, place)| *place == Some((repo, Some(worktree)))).map(|(id, _)| *id));
            }
        }
        order.extend(places.iter().filter(|(_, place)| place.is_none()).map(|(id, _)| *id));
        order
    }

    /// 木に出ているリポジトリと worktree の行のラベル。
    fn place_rows(&self) -> Vec<&'static str> {
        PLACE_ROWS
            .into_iter()
            .filter(|row| {
                self.tabs.iter().filter_map(|(id, _)| self.spot(*id).place()).any(|(repo, worktree)| match worktree {
                    Some(worktree) => label(worktree, true) == *row,
                    None => label(repo, false) == *row,
                })
            })
            .collect()
    }

    fn step(&mut self, step: &Step) -> Expect {
        let mut expect = Expect::default();
        // 行を押す操作は、選んでいた行を外す（押した行が選ばれる）
        if matches!(step, Step::ClickOther | Step::FoldCurrent | Step::AddTab | Step::Rename(_) | Step::Close(_)) {
            self.sel = None;
        }
        match step {
            Step::Switch(id) => {
                let before = self.active;
                self.visit(*id);
                expect.refresh = became_visible(before, *id);
            }
            Step::ClickOther => {
                self.clicks += 1;
                self.expanded = !self.expanded;
                expect.folds_saved = true;
            }
            Step::FoldCurrent => {
                self.clicks += 1;
                self.current_folded = !self.current_folded;
                expect.folds_saved = true;
            }
            Step::AddTab => {
                self.clicks += 1;
                expect.folds_saved = self.current_folded;
                self.current_folded = false;
                expect.new_tab = true;
            }
            Step::OtherTabsChange(count) => {
                self.other_count = *count;
                self.suspect = false;
            }
            // 1 回の走査では、生きている group を木から消さない。予約済みの一番遅い予定が今から 1.5 秒後より前なら、確かめの走査を予約する
            // （予約が間近でも、確かめの走査は今から 1.5 秒あける）
            Step::Miss => {
                self.suspect = true;
                expect.confirm_timer = self.extra_due.iter().max().is_none_or(|latest| *latest < self.now_ms + 1500);
                if expect.confirm_timer {
                    self.extra_due.push(self.now_ms + 1500);
                }
            }
            Step::Push => self.suspect = false,
            // 予定時刻を過ぎて鳴ったタイマーは追加の分（アクティブでなくても走査し、鳴らし直さない）。
            // そうでなければ周期の分（アクティブなタブで、前の走査から 5 秒以上たっていれば走査し、鳴らし直す）
            Step::Timer(advance) => {
                self.now_ms += advance;
                if self.extra_due.first().is_some_and(|due| self.now_ms >= *due) {
                    self.extra_due.remove(0);
                    expect.refresh = true;
                } else {
                    let due = self.last_scan_ms.is_none_or(|last| self.now_ms - last >= 5000);
                    expect.refresh = self.active == 1 && due;
                    expect.rearm = true;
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
                    expect.refresh = became_visible(before, next);
                } else {
                    self.tabs.retain(|(t, _)| t != id);
                    self.mru.retain(|t| t != id);
                }
            }
            Step::Place(id, spot) => {
                self.spots.insert(*id, *spot);
            }
            Step::MenuOnPlace(row) => self.sel = Some(Sel::Place(row)),
            Step::Focus => {
                self.leased = true;
                self.sel = Some(if self.current_folded { Sel::Group } else { Sel::Tab(self.active) });
            }
            Step::Esc => {
                self.leased = false;
                self.sel = None;
            }
        }
        if expect.refresh {
            self.last_scan_ms = Some(self.now_ms);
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
                current_folded: false,
                // `running` が最初に渡す、`remote` が 1 つ
                other_count: 1,
                suspect: false,
                extra_due: Vec::new(),
                now_ms: 0,
                last_scan_ms: Some(0),
                clicks: 0,
                spots: BTreeMap::new(),
                leased: false,
                sel: None,
            })
            .boxed()
    }

    fn transitions(state: &Model) -> BoxedStrategy<Step> {
        let ids: Vec<u64> = state.tabs.iter().map(|(id, _)| *id).collect();
        let closable: Vec<u64> = ids.iter().copied().filter(|id| *id != 1).collect();
        let mut choices: Vec<(u32, BoxedStrategy<Step>)> = vec![
            (4, prop::sample::select(ids.clone()).prop_map(Step::Switch).boxed()),
            (2, Just(Step::ClickOther).boxed()),
            (2, Just(Step::FoldCurrent).boxed()),
            (1, Just(Step::AddTab).boxed()),
            (2, (0..=3usize).prop_map(Step::OtherTabsChange).boxed()),
            (2, Just(Step::Miss).boxed()),
            (2, Just(Step::Focus).boxed()),
            (2, Just(Step::Esc).boxed()),
            (1, Just(Step::Push).boxed()),
            (3, prop::sample::select(vec![200u64, 1000, 1600, 3000, 6000]).prop_map(Step::Timer).boxed()),
            (2, prop::sample::select(ids.clone()).prop_map(Step::Rename).boxed()),
            (4, (prop::sample::select(ids), prop::sample::select(SPOTS.to_vec())).prop_map(|(id, spot)| Step::Place(id, spot)).boxed()),
        ];
        let rows = state.place_rows();
        if !rows.is_empty() && !state.current_folded {
            choices.push((2, prop::sample::select(rows).prop_map(Step::MenuOnPlace).boxed()));
        }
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
            // 畳んでいる間は、タブの行がないのでメニューを開けない
            // 続けて 2 回見失うと消えたと認めるので、その前に生きている走査（か、配られた一覧）を挟む
            Step::Miss => !state.suspect,
            // フォーカスを借りているあいだの行の操作と、タブの切り替えは、借りたものを返してから（選択の動きを、この機械の外のテストで見る）
            Step::Rename(id) => exists(id) && !state.current_folded && !state.leased,
            Step::Switch(id) => exists(id) && !state.leased,
            Step::ClickOther | Step::FoldCurrent | Step::AddTab => !state.leased,
            // keybind に応えるのは、アクティブなタブの view だけ（この view はタブ 1 にある）
            Step::Focus => state.active == 1 && !state.leased,
            Step::Esc => state.leased,
            Step::Close(id) => *id != 1 && exists(id) && state.tabs.len() > 1 && !state.current_folded && !state.leased,
            Step::Place(id, _) => exists(id),
            Step::MenuOnPlace(row) => state.place_rows().contains(row) && !state.current_folded,
            _ => true,
        }
    }
}

/// 色を含む描画（反転は ANSI だけの違いなので、色を含めて比べる）。
fn drawn(view: &mut View) -> Vec<String> {
    // 木の領域が 20 行になる高さのペイン（下に区切りの線と一覧が続く）
    let rows = pane_height_for_tree(20);
    view.handle(Event::Resize { rows, cols: 32 });
    view.draw(rows, 32)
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

/// 他のセッション `other` の group の行（リポジトリの下の、場所のないタブの見出し `other` ではない）。
fn other_group_line(lines: &[String]) -> usize {
    lines.iter().position(|l| l.starts_with("\u{25b6} other") || l.starts_with("\u{25bc} other")).expect("the other session is listed")
}

/// daemon が配る、今あるタブの場所。
fn repos(model: &Model) -> Repos {
    let places = model
        .tabs
        .iter()
        .filter_map(|(id, _)| {
            let (repo, worktree) = model.spot(*id).place()?;
            Some((*id, Place { repo: repo.into(), worktree: worktree.map(Into::into) }))
        })
        .collect();
    Repos { places }
}

/// 名前の領域（矢印の 2 桁より右）の列。
const NAME_COL: usize = 3;

/// 名前の行でメニューを開き、項目を選ぶ。
fn pick(view: &mut View, tab: &str, label: &str, input: Option<&str>) -> Vec<Fx> {
    let line = tree_screen(view, 20, 32).line_of(&format!(" {tab}"));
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
        view.layout_mut().now_ms = sut.model.now_ms;
        let effects: Vec<Fx> = match &step {
            Step::Switch(_) => view.handle(Event::Tabs(zellij_tabs(&sut.model))),
            Step::ClickOther => {
                let line = other_group_line(&tree_screen(view, 20, 32).lines);
                view.handle(left_click(line, click_at))
            }
            Step::FoldCurrent => {
                let line = tree_screen(view, 20, 32).line_of("main");
                view.handle(left_click(line, click_at))
            }
            Step::AddTab => {
                let line = tree_screen(view, 20, 32).line_of("main");
                view.handle(Event::Mouse(Mouse::LeftClick { line, col: NAME_COL, at_ms: click_at }))
            }
            Step::OtherTabsChange(count) => {
                let tabs: Vec<(u64, &str)> = OTHER_TABS.iter().take(*count).enumerate().map(|(i, name)| (9 + i as u64, *name)).collect();
                view.handle(sessions(&[("main", true), ("other", false)], &[("other", &tabs)]))
            }
            Step::Miss => view.handle(sessions(&[("main", true)], &[])),
            Step::Push => {
                let names: Vec<String> = OTHER_TABS.iter().take(sut.model.other_count).map(|n| n.to_string()).collect();
                let tabs = names
                    .iter()
                    .enumerate()
                    .map(|(i, name)| SessionTab { position: i, tab_id: 9 + i as u64, name: name.clone(), active: i == 0, place: None })
                    .collect();
                let groups = vec![Group { name: "main".into(), current: true }, Group { name: "other".into(), current: false }];
                view.handle(Event::Ext(Incoming::SessionPush { groups, tabs: BTreeMap::from([("other".to_string(), tabs)]) }))
            }
            // 時計は操作の前に、参照モデルの時計に合わせてある
            Step::Timer(_) => view.handle(Event::Timer),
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
            Step::Place(..) => view.handle(Event::Ext(Incoming::Repos(repos(&sut.model)))),
            Step::Focus => view.handle(Event::Sidebar(SidebarCmd::Focus)),
            Step::Esc => view.handle(Event::Key(Key::Esc)),
            Step::MenuOnPlace(row) => {
                let line = tree_screen(view, 20, 32).line_of(row);
                let effects = view.handle(right_click(line));
                let menu = opened_menu(&effects).expect("the menu of the row");
                assert!(menu.items.iter().any(|item| item.label == "New worktree"), "{row}: {menu:?}");
                effects
            }
        };
        let commands = |effects: &[Fx]| effects.iter().filter(|fx| matches!(fx, Fx::Run(cmd) if !matches!(cmd, Cmd::ListPanes { .. } | Cmd::DumpScreen { .. }))).count();
        assert_eq!(commands(&effects), 0, "the view runs no command (but the questions for the list of agents) after {step:?}: {effects:?}");
        let refreshes = effects.iter().filter(|fx| matches!(fx, Fx::Ext(Outgoing::RefreshSessions))).count();
        assert_eq!(refreshes, usize::from(expect.refresh), "scanning the sessions after {step:?}");
        let confirms = effects.iter().filter(|fx| **fx == Fx::SetTimeout(1.5)).count();
        assert_eq!(confirms, usize::from(expect.confirm_timer), "scheduling the confirming scan after {step:?}");
        let rearms = effects.iter().filter(|fx| **fx == Fx::SetTimeout(TICK_SECS)).count();
        assert_eq!(rearms, usize::from(expect.rearm), "re-arming the periodic timer after {step:?}");
        let saves = effects.iter().filter(|fx| matches!(fx, Fx::Ext(Outgoing::SetFold { .. }))).count();
        assert_eq!(saves, usize::from(expect.folds_saved), "saving the folds after {step:?}");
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
        let added = effects.contains(&Fx::NewTab { cwd: None });
        assert_eq!(added, expect.new_tab, "adding a tab after {step:?}");
        if matches!(step, Step::FoldCurrent | Step::ClickOther) {
            assert!(!effects.iter().any(|fx| matches!(fx, Fx::NewTab { .. })) && commands(&effects) == 0, "an arrow click only folds");
        }

        let dirty = view.take_dirty();
        let shown = tree_screen(view, 20, 32);
        // 反転（選択）は ANSI だけの違いなので、色を含む描画で比べる
        let drawn = drawn(view);
        assert!(dirty || drawn == sut.last_screen, "the screen changed after {step:?} but the view did not ask to be redrawn");
        sut.last_screen = drawn;
        // 今のタブの帯と棒は、色を含む描画で見る（`screen()` は棒も foam のアイコンも `◆` にするので、帯が増えても文字では分からない）
        {
            use zellij_plugin_kit::presentation::palette::{bg, CURRENT, SELECTED};
            let bars: Vec<usize> = shown.raw.iter().enumerate().filter(|(_, row)| row.contains('\u{258c}')).map(|(i, _)| i).collect();
            let banded: Vec<usize> = shown.raw.iter().enumerate().filter(|(_, row)| row.starts_with(&bg(CURRENT))).map(|(i, _)| i).collect();
            assert_eq!(bars.len(), usize::from(!sut.model.current_folded), "one accent bar for the tab the user is on, none while folded");
            assert!(banded.iter().all(|row| bars.contains(row)), "a banded row is the one with the bar: {banded:?} {bars:?}");
            assert!(bars.iter().all(|row| shown.raw[*row].starts_with(&bg(CURRENT)) || shown.raw[*row].starts_with(&bg(SELECTED))));
        }
        let here = shown.line_of("main");
        let other_row = other_group_line(&shown.lines);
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
        let wanted: Vec<(bool, String)> = if sut.model.current_folded {
            Vec::new()
        } else {
            let name = |id: u64| sut.model.tabs.iter().find(|(t, _)| *t == id).map(|(_, n)| n.clone()).unwrap_or_default();
            sut.model.shown_order().into_iter().map(|id| (id == sut.model.active, name(id))).collect()
        };
        assert_eq!(mine, wanted, "the tabs of this session grouped by their places, only the active one marked");
        // 選んだリポジトリ・worktree の行は、出ている間は選んだ行として描かれ、消えたら何も選ばれて見えない
        // 選択の帯は、フォーカスを借りているあいだだけ、選んでいる行に出る（その行が出ていなければ、どこにも出ない）
        let selected_at = match (sut.model.leased, sut.model.sel) {
            (false, _) | (_, None) => None,
            (true, Some(Sel::Place(row))) => shown.lines.iter().position(|l| l.trim_start() == row),
            (true, Some(Sel::Group)) => shown.lines.iter().position(|l| l == "\u{25b6} main"),
            (true, Some(Sel::Tab(id))) => {
                let name = sut.model.tabs.iter().find(|(t, _)| *t == id).map(|(_, n)| n.clone());
                name.and_then(|name| shown.lines.iter().position(|l| l.trim_start().ends_with(&format!(" {name}")) && l.contains(['\u{25c6}', '\u{25c7}'])))
            }
        };
        assert_eq!(shown.selected, selected_at.into_iter().collect::<Vec<_>>(), "the selection band after {step:?}: {:?}", shown.lines);
        let wanted_other: Vec<(bool, String)> =
            if sut.model.expanded { OTHER_TABS.iter().take(sut.model.other_count).enumerate().map(|(i, n)| (i == 0, n.to_string())).collect() } else { vec![] };
        assert_eq!(theirs, wanted_other);
        assert_eq!(shown.lines[other_row].contains('▼'), sut.model.expanded);
        assert_eq!(shown.lines[here].contains('▼'), !sut.model.current_folded);
        assert_eq!(shown.lines.last().map(String::as_str), Some("+ New"), "`+ New` is on the last row");
        sut
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_tab_tree_follows_the_tabs_and_asks_zellij_only_when_it_should(sequential 1..40 => Sut);
}
