//! workspaces の view（タブの木）の状態機械を、ランダムな操作の列で確かめる。
//!
//! 操作: タブの切り替え、親のタブの行の右端の畳む印のクリック（畳む・開く）、別の view が配った開き具合の到着、
//! セッションの走査（他のセッションの増減、今のセッションが一覧にない走査）、タイマー、
//! メニューからのタブの名前の変更と閉じる操作、daemon が配るタブの場所（リポジトリと linked worktree）の変化、
//! タブの行の右クリック（選んでメニューを開く）、フォーカスを借りる（keybind）・返す（Esc）。view はタブの名前や並びを自分では変えないので、
//! 名前の変更・閉じる操作・フォーカスの移動は、Zellij が返すはずの `TabUpdate`（`Event::Tabs`）を返して反映する。
//! 参照モデル: タブ（id と名前、並び順＝位置）とその場所、アクティブなタブ、最近使った順（切り替えの履歴）、畳んだリポジトリ、開き具合の番号、
//! フォーカスを借りているか、選んでいるタブ（借りたときの今のタブ・隠れた子なら、そのリポジトリのいちばん左の親、右クリックで選んだタブ、畳む印を押した親）を、
//! 実装を呼ばずに別に持つ。view のペインはタブ 1 にあり、タブ 1 は閉じない（サイドバー自身が消えるため）。
//! 不変条件: 木の行はモデルから組み立てた行とちょうど同じ（herdr の形。メインのチェックアウトのタブとリンクした worktree のタブが両方ある
//! リポジトリだけがまとまり、まとまりは最初のタブの場所に親、子の順で出る。ほかのタブは親の段にタブの順。他のセッション、グループの行、`+ New` はない）／
//! 畳んだリポジトリは、今のタブでない子を隠す（今のタブは最後の子として残る）。畳む印は、まとまりの親だけが持ち、畳んでいれば `▸`、開いていれば `▾`／
//! 今のタブの棒はいつもちょうど 1 行で、今のタブの帯はその行だけ（色で見る）／
//! 選択の帯は、フォーカスを借りているあいだだけ、選んだ行に出る（借りていないときは、右クリックで選んだ行があっても帯は出ない）／
//! 選んでいたタブが隠れたら（借りるとき、配られた開き具合、走査、場所の変化のとき）、選択はそのリポジトリのいちばん左の親へ移る／
//! Esc で返すと選択は消える／タブのメニューの Collapse / Expand は、まとまりの親だけにあり、ラベルは開き具合に従う／
//! 畳む印のクリックは何も実行せず開閉だけして、変えた分を保存する（`SetFold`。名前はリポジトリのルートのパス）。配られた開き具合は保存しない／
//! アクティブなタブを閉じるときは最近使ったタブ（なければ左隣、なければ先頭）へ先に移る／閉じるのがアクティブでなければ移らない／
//! コマンドは走らせない。セッションの走査（`RefreshSessions`）を頼むのは、自分のタブが前に出たときと、タイマー（アクティブで、前の走査から 5 秒以上たったときだけ）。
//! タイマーは毎回鳴らし直す（鎖は 1 本。追加の走査の予定はない）／走査は描き直しを頼まない（今のセッションのタブの木は変わらない）。

use crate::common::{pane_height_for_tree, running, sessions, tree_screen};
use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use std::collections::{BTreeMap, BTreeSet};
use zellij_plugin_kit::core::event::{Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::layout::TabRef;
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;
use zellij_plugin_kit::testing::{choose, opened_menu, right_click};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::model::{Folds, Place, Repos};
use zellij_workspaces::core::roles::view::{View, FOLD_CLOSED, FOLD_OPEN};
use zellij_workspaces::core::roles::TICK_SECS;
use zellij_workspaces::core::{Fx, Incoming, Outgoing};
use zellij_workspaces::presentation::roles::view::{CHILD_LAST, CHILD_MID, NO_AGENT};

/// ペインの幅。畳む印は最後の桁にある。
const COLS: usize = 32;

#[derive(Debug, Clone)]
enum Step {
    Switch(u64),
    /// 親のタブ（値はタブ id）の行の右端の畳む印を押す（畳む・開く）。
    Toggle(u64),
    /// 別の view が、自分より新しい番号で配った開き具合（畳んだリポジトリ）。
    Received(Vec<&'static str>),
    /// セッションの走査。`SCANS` のどれか（他のセッションの増減、今のセッションが載っていない一覧）。
    Scan(usize),
    /// タイマーが鳴る。時計を `u64` ミリ秒進める（前の走査から 5 秒たつかたたないか、の両方を通る）。
    Timer(u64),
    Rename(u64),
    Close(u64),
    /// daemon が、タブの場所を配り直す（そのタブの場所だけが変わる）。
    Place(u64, Spot),
    /// 出ているタブの行を右クリックする。
    Menu(u64),
    /// `focus` の keybind でフォーカスを借りる（アクティブなタブの view だけが応える）。
    Focus,
    /// Esc でフォーカスを返す。
    Esc,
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

const REPOS: [&str; 2] = ["/r/app", "/r/lib"];

/// パスの最後の名前（行のラベル）。
fn leaf(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or_default()
}

/// 走査が届ける一覧。（セッションの名前、今のセッションか）。
const SCANS: [&[(&str, bool)]; 3] = [&[("main", true), ("other", false)], &[("main", true)], &[("other", false), ("new", false)]];

/// 木の行の段（`tree::Nest` と同じ形を、実装を呼ばずに持つ）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Nest {
    Top,
    Child { last: bool },
}

#[derive(Debug, Clone)]
struct Model {
    /// 位置の順（添字が位置）。
    tabs: Vec<(u64, String)>,
    active: u64,
    mru: Vec<u64>,
    /// 畳んだリポジトリ（ルートのパス）。まとまっていないリポジトリの名前が入っていてもよい（まとまるまで何も隠さない）。
    closed: BTreeSet<&'static str>,
    /// 開き具合の番号（自分で変えるたびに 1 進む。配られた内容を採用すると、その番号になる）。
    seq: u64,
    /// 時計（ミリ秒）と、前に走査を頼んだ時刻（ミリ秒）。
    now_ms: u64,
    last_scan_ms: Option<u64>,
    clicks: u64,
    /// タブの場所（ないタブは場所なし）。
    spots: BTreeMap<u64, Spot>,
    /// フォーカスを借りているか。借りているあいだだけ、選択の帯が出る。
    leased: bool,
    /// 選んでいるタブ。フォーカスを返すと消える。
    sel: Option<u64>,
}

#[derive(Debug, Default, PartialEq)]
struct Expect {
    /// 保存する開き具合（自分で変えた分。リポジトリのルートと、畳んだか）。
    saved: Option<(&'static str, bool)>,
    rename: Option<(u64, String)>,
    close: Option<u64>,
    focus_position: Option<usize>,
    /// セッションを走査し直すか（タイマーのとき、自分のタブが前に出たとき）。
    refresh: bool,
    /// 周期のタイマー（`TICK_SECS`）を鳴らし直すか。
    rearm: bool,
}

/// 自分（タブ 1）がアクティブになったか。
fn became_visible(before: u64, after: u64) -> bool {
    after == 1 && before != 1
}

impl Model {
    fn visit(&mut self, id: u64) {
        self.mru.retain(|other| *other != id);
        self.mru.insert(0, id);
        self.active = id;
    }

    fn position(&self, id: u64) -> usize {
        self.tabs.iter().position(|(other, _)| *other == id).unwrap()
    }

    fn name(&self, id: u64) -> &str {
        &self.tabs[self.position(id)].1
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

    fn places(&self) -> Vec<(u64, Option<SpotPlace>)> {
        self.tabs.iter().map(|(id, _)| (*id, self.spot(*id).place())).collect()
    }

    /// リポジトリがまとまるか（メインのチェックアウトのタブと、linked worktree のタブの両方がある）。
    fn grouped(&self, repo: &str) -> bool {
        let places = self.places();
        let has = |worktree: bool| places.iter().any(|(_, place)| matches!(place, Some((r, w)) if *r == repo && w.is_some() == worktree));
        has(false) && has(true)
    }

    /// まとまったリポジトリの親（メインのチェックアウトのタブ）か。畳む印を持ち、そのリポジトリを畳める。
    fn fold_of(&self, id: u64) -> Option<&'static str> {
        match self.spot(id).place() {
            Some((repo, None)) if self.grouped(repo) => Some(repo),
            _ => None,
        }
    }

    /// 畳めるリポジトリの親のタブ。
    fn parents(&self) -> Vec<u64> {
        self.tabs.iter().map(|(id, _)| *id).filter(|id| self.fold_of(*id).is_some()).collect()
    }

    /// タブの行が出ているか。隠れるのは、畳んだ、まとまったリポジトリの、今のタブでない子だけ。
    fn tab_shown(&self, id: u64) -> bool {
        match self.spot(id).place() {
            Some((repo, Some(_))) => id == self.active || !self.grouped(repo) || !self.closed.contains(repo),
            _ => true,
        }
    }

    /// 木の行（タブ id と段）。並びはタブの順で、まとまりは最初のタブの場所に、親（タブの順）、出ている子（タブの順）の順で出る。
    fn rows(&self) -> Vec<(u64, Nest)> {
        let places = self.places();
        let mut rows = Vec::new();
        let mut done: Vec<&str> = Vec::new();
        for (id, place) in &places {
            let Some(repo) = place.map(|(repo, _)| repo).filter(|repo| self.grouped(repo)) else {
                rows.push((*id, Nest::Top));
                continue;
            };
            if done.contains(&repo) {
                continue;
            }
            done.push(repo);
            rows.extend(places.iter().filter(|(_, place)| *place == Some((repo, None))).map(|(id, _)| (*id, Nest::Top)));
            let children: Vec<u64> = places
                .iter()
                .filter(|(id, place)| matches!(place, Some((r, Some(_))) if *r == repo) && self.tab_shown(*id))
                .map(|(id, _)| *id)
                .collect();
            for (i, child) in children.iter().enumerate() {
                rows.push((*child, Nest::Child { last: i + 1 == children.len() }));
            }
        }
        rows
    }

    /// 木の行の字（`common::screen` の読み方。左端の余白の空白は落ち、今のタブの棒は残り、畳む印の前の空白は 1 つ）。
    /// Claude の一覧には答えないので、どの行も印は `·`。ブランチは配らないので、ブランチの行はない。
    fn line(&self, id: u64, nest: Nest) -> String {
        let name = self.name(id).to_string();
        let mut line = String::from(if id == self.active { "\u{258c}" } else { "" });
        match nest {
            Nest::Top => {}
            Nest::Child { last } => line.push_str(if last { CHILD_LAST } else { CHILD_MID }),
        }
        line.push_str(NO_AGENT);
        line.push(' ');
        let (title, dir) = match self.spot(id).place() {
            None => (name.clone(), None),
            Some((repo, None)) => (leaf(repo).to_string(), Some(leaf(repo))),
            Some((_, Some(root))) => (leaf(root).to_string(), Some(leaf(root))),
        };
        line.push_str(&title);
        if dir.is_some_and(|dir| name != dir && name != title) {
            line.push_str(&format!(" \u{b7} {name}"));
        }
        if let Some(repo) = self.fold_of(id) {
            line.push(' ');
            line.push_str(if self.closed.contains(repo) { FOLD_CLOSED } else { FOLD_OPEN });
        }
        line
    }

    fn lines(&self) -> Vec<String> {
        self.rows().into_iter().map(|(id, nest)| self.line(id, nest)).collect()
    }

    /// タブの行の位置（出ていなければ `None`）。
    fn line_of(&self, id: u64) -> Option<usize> {
        self.rows().iter().position(|(row, _)| *row == id)
    }

    /// 選んでいたタブが隠れていたら、選択をそのリポジトリのいちばん左の親へ移す（view の `settle_selection`）。
    fn settle(&mut self) {
        let Some(id) = self.sel.filter(|id| self.tabs.iter().any(|(t, _)| t == id) && !self.tab_shown(*id)) else { return };
        let Some((repo, _)) = self.spot(id).place() else { return };
        self.sel = self.tabs.iter().map(|(t, _)| *t).find(|t| self.spot(*t).place() == Some((repo, None)));
    }

    fn step(&mut self, step: &Step) -> Expect {
        let mut expect = Expect::default();
        // メニューから選ぶ操作は、選んでいた行を外す（借りていないあいだだけ行う。借りるときに選び直すので、外れたことは画面に出ない）
        if matches!(step, Step::Rename(_) | Step::Close(_)) {
            self.sel = None;
        }
        match step {
            Step::Switch(id) => {
                let before = self.active;
                self.visit(*id);
                expect.refresh = became_visible(before, *id);
            }
            // 畳む印のクリックは、その親のタブの行を選んでから開閉する
            Step::Toggle(id) => {
                self.clicks += 1;
                let repo = self.fold_of(*id).expect("a parent");
                let folding = !self.closed.contains(repo);
                if folding {
                    self.closed.insert(repo);
                } else {
                    self.closed.remove(repo);
                }
                self.seq += 1;
                self.sel = Some(*id);
                expect.saved = Some((repo, folding));
            }
            Step::Received(closed) => {
                self.seq += 1;
                self.closed = closed.iter().copied().collect();
                self.settle();
            }
            Step::Scan(_) => self.settle(),
            Step::Timer(advance) => {
                self.now_ms += advance;
                let due = self.last_scan_ms.is_none_or(|last| self.now_ms - last >= 5000);
                expect.refresh = self.active == 1 && due;
                expect.rearm = true;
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
            // 選んでいたタブが、畳んだリポジトリの隠れる子になったら、選択はそのリポジトリの親へ移る
            Step::Place(id, spot) => {
                self.spots.insert(*id, *spot);
                self.settle();
            }
            Step::Menu(id) => self.sel = Some(*id),
            Step::Focus => {
                self.leased = true;
                self.sel = Some(self.active);
                self.settle();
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
                closed: BTreeSet::new(),
                seq: 0,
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
        let shown: Vec<u64> = ids.iter().copied().filter(|id| state.tab_shown(*id)).collect();
        let folds = prop::sample::subsequence(REPOS.to_vec(), 0..=REPOS.len()).prop_map(Step::Received);
        let mut choices: Vec<(u32, BoxedStrategy<Step>)> = vec![
            (4, prop::sample::select(ids.clone()).prop_map(Step::Switch).boxed()),
            (2, folds.boxed()),
            (2, (0..SCANS.len()).prop_map(Step::Scan).boxed()),
            (2, Just(Step::Focus).boxed()),
            (2, Just(Step::Esc).boxed()),
            (3, prop::sample::select(vec![200u64, 1000, 1600, 3000, 6000]).prop_map(Step::Timer).boxed()),
            (2, prop::sample::select(ids.clone()).prop_map(Step::Rename).boxed()),
            (6, (prop::sample::select(ids), prop::sample::select(SPOTS.to_vec())).prop_map(|(id, spot)| Step::Place(id, spot)).boxed()),
            (2, prop::sample::select(shown).prop_map(Step::Menu).boxed()),
        ];
        let parents = state.parents();
        if !parents.is_empty() {
            choices.push((5, prop::sample::select(parents).prop_map(Step::Toggle).boxed()));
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
            // 隠れた子のタブは、行がないのでメニューを開けない
            // フォーカスを借りているあいだのメニューの操作と、タブの切り替えは、借りたものを返してから（選択の動きを、この機械の外のテストで見る）
            Step::Rename(id) => exists(id) && state.tab_shown(*id) && !state.leased,
            Step::Switch(id) => exists(id) && !state.leased,
            // keybind に応えるのは、アクティブなタブの view だけ（この view はタブ 1 にある）
            Step::Focus => state.active == 1 && !state.leased,
            Step::Esc => state.leased,
            Step::Close(id) => *id != 1 && exists(id) && state.tabs.len() > 1 && state.tab_shown(*id) && !state.leased,
            Step::Place(id, _) => exists(id),
            Step::Toggle(id) => exists(id) && state.fold_of(*id).is_some(),
            Step::Menu(id) => exists(id) && state.tab_shown(*id),
            _ => true,
        }
    }
}

/// 色を含む描画（反転は ANSI だけの違いなので、色を含めて比べる）。
fn drawn(view: &mut View) -> Vec<String> {
    // 木の領域が 20 行になる高さのペイン（下に区切りの線と一覧が続く）
    let rows = pane_height_for_tree(20);
    view.handle(Event::Resize { rows, cols: COLS });
    view.draw(rows, COLS)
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
    Repos { places, ..Default::default() }
}

/// タブ `id` の行（操作の前のモデルで求めた位置）でメニューを開き、項目を選ぶ。
fn pick(view: &mut View, before: &Model, id: u64, label: &str, input: Option<&str>) -> Vec<Fx> {
    tree_screen(view, 20, COLS);
    let line = before.line_of(id).expect("the row of the tab");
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
            Step::Toggle(id) => {
                // クリックが印に当たるかは、最後に知らされた幅で決まる
                tree_screen(view, 20, COLS);
                let line = before.line_of(*id).expect("the row of the parent");
                view.handle(Event::Mouse(Mouse::LeftClick { line, col: COLS - 1, at_ms: click_at }))
            }
            Step::Received(closed) => {
                let folds = Folds { seq: sut.model.seq, from: 8, sender: 8, closed: closed.iter().map(|repo| repo.to_string()).collect() };
                view.handle(Event::Ext(Incoming::Folds(folds)))
            }
            Step::Scan(at) => {
                let scan = SCANS[*at];
                let others: Vec<(&str, &[(u64, &str)])> = scan.iter().filter(|(_, current)| !current).map(|(name, _)| (*name, &[(9, "remote")][..])).collect();
                view.handle(sessions(scan, &others))
            }
            // 時計は操作の前に、参照モデルの時計に合わせてある
            Step::Timer(_) => view.handle(Event::Timer),
            Step::Rename(id) => {
                let mut effects = pick(view, &before, *id, "Rename", Some(&format!("renamed{id}")));
                effects.extend(view.handle(Event::Tabs(zellij_tabs(&sut.model))));
                effects
            }
            Step::Close(id) => {
                let mut effects = pick(view, &before, *id, "Close", None);
                // Zellij は閉じて、フォーカスの移動があればそのタブをアクティブにして知らせる
                effects.extend(view.handle(Event::Tabs(zellij_tabs(&sut.model))));
                effects
            }
            Step::Place(..) => view.handle(Event::Ext(Incoming::Repos(repos(&sut.model)))),
            Step::Focus => view.handle(Event::Sidebar(SidebarCmd::Focus)),
            Step::Esc => view.handle(Event::Key(Key::Esc)),
            Step::Menu(id) => {
                tree_screen(view, 20, COLS);
                let line = before.line_of(*id).expect("the row of the tab");
                let effects = view.handle(right_click(line));
                let menu = opened_menu(&effects).expect("the menu of the tab");
                assert_eq!(menu.title, before.name(*id), "{id}: {menu:?}");
                // Collapse / Expand は、まとまりの親だけ。ラベルは今の開き具合
                let toggle: Vec<&str> = menu.items.iter().filter(|item| item.id == "toggle_fold").map(|item| item.label.as_str()).collect();
                let wanted: Vec<&str> = before.fold_of(*id).map(|repo| if before.closed.contains(repo) { "Expand" } else { "Collapse" }).into_iter().collect();
                assert_eq!(toggle, wanted, "{id}: {menu:?}");
                effects
            }
        };
        let commands = |effects: &[Fx]| effects.iter().filter(|fx| matches!(fx, Fx::Run(cmd) if !matches!(cmd, Cmd::ListPanes { .. } | Cmd::DumpScreen { .. }))).count();
        assert_eq!(commands(&effects), 0, "the view runs no command (but the questions for the list of agents) after {step:?}: {effects:?}");
        let refreshes = effects.iter().filter(|fx| matches!(fx, Fx::Ext(Outgoing::RefreshSessions))).count();
        assert_eq!(refreshes, usize::from(expect.refresh), "scanning the sessions after {step:?}");
        let rearms = effects.iter().filter(|fx| **fx == Fx::SetTimeout(TICK_SECS)).count();
        assert_eq!(rearms, usize::from(expect.rearm), "re-arming the periodic timer after {step:?}");
        assert!(effects.iter().all(|fx| !matches!(fx, Fx::SetTimeout(t) if *t != TICK_SECS)), "no extra timer after {step:?}: {effects:?}");
        let saves: Vec<(String, bool)> = effects
            .iter()
            .filter_map(|fx| match fx {
                Fx::Ext(Outgoing::SetFold { name, fold }) => Some((name.clone(), *fold == zellij_workspaces::core::model::Fold::Closed)),
                _ => None,
            })
            .collect();
        assert_eq!(saves, expect.saved.map(|(repo, closed)| (repo.to_string(), closed)).into_iter().collect::<Vec<_>>(), "saving the folds after {step:?}");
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
        assert!(!effects.iter().any(|fx| matches!(fx, Fx::NewTab { .. })), "nothing adds a tab after {step:?}");

        let dirty = view.take_dirty();
        let shown = tree_screen(view, 20, COLS);
        // 反転（選択）は ANSI だけの違いなので、色を含む描画で比べる
        let drawn = drawn(view);
        assert!(dirty || drawn == sut.last_screen, "the screen changed after {step:?} but the view did not ask to be redrawn");
        // 走査は今のセッションの木を変えない（借りているあいだは、隠れた選択が親へ移って帯が動くことはある）
        if matches!(step, Step::Scan(_)) && !sut.model.leased {
            assert_eq!(drawn, sut.last_screen, "a scan does not change the tree of this session");
        }
        sut.last_screen = drawn;
        let model = &sut.model;
        // 木の行は、モデルから組み立てた行とちょうど同じ（他のセッションも、グループの行も、`+ New` も出ない）
        let mut wanted = model.lines();
        wanted.resize(20, String::new());
        assert_eq!(shown.lines, wanted, "the tree after {step:?}");
        // 今のタブは隠れないので、棒はいつもちょうど 1 行。今のタブの帯は、その行だけ
        {
            use zellij_plugin_kit::presentation::palette::{bg, CURRENT, SELECTED};
            let bars: Vec<usize> = shown.raw.iter().enumerate().filter(|(_, row)| row.contains('\u{258c}')).map(|(i, _)| i).collect();
            let banded: Vec<usize> = shown.raw.iter().enumerate().filter(|(_, row)| row.starts_with(&bg(CURRENT))).map(|(i, _)| i).collect();
            assert_eq!(bars, model.line_of(model.active).into_iter().collect::<Vec<_>>(), "one accent bar, on the tab the user is on");
            assert!(banded.iter().all(|row| bars.contains(row)), "a banded row is the one with the bar: {banded:?} {bars:?}");
            assert!(bars.iter().all(|row| shown.raw[*row].starts_with(&bg(CURRENT)) || shown.raw[*row].starts_with(&bg(SELECTED))));
        }
        // 選択の帯は、フォーカスを借りているあいだだけ、選んでいるタブの行に出る（その行が出ていなければ、どこにも出ない）
        let selected_at = model.sel.filter(|_| model.leased).and_then(|id| model.line_of(id));
        assert_eq!(shown.selected, selected_at.into_iter().collect::<Vec<_>>(), "the selection band after {step:?}: {:?}", shown.lines);
        sut
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_tab_tree_follows_the_tabs_and_the_folds_and_asks_zellij_only_when_it_should(sequential 1..40 => Sut);
}
