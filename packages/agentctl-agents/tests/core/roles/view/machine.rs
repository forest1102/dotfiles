//! agents の view（一覧）の状態機械を、ランダムな操作の列で確かめる。
//!
//! 操作: 一覧の到着（成功・失敗）、j・k・o・Enter、行のクリック（並べ方の行を含む）、マウスのスクロール、タイマー、時計を進める、
//! タブの切り替え、セッションを見ている人の有無、保存した並べ方の読み込み、メニューから「ペインを閉じる」「worktree を削除」、
//! `N` で開くピッカー（プロジェクトの到着、j・k・Esc・Enter、`agentctl workspace --focus` の答え）。
//! 参照モデル: 受け取った一覧、並べ方（切り替え・手が要る順の安定ソート）、選択（Claude の識別子）、
//! `agentctl list` の答え待ちの開始時刻と時計、ヒントの有無（クリックの行の数え方が変わる）を、実装を呼ばずに別に持つ。
//! 不変条件: 画面は先頭（ヒントのあと）に並べ方の行が固定され、Claude の行が増えて画面に収まらなくても、並べ方の行は先頭にあり、
//! 残りの行の中で表示範囲がずれて、選択中の Claude はいつも見える／並んでいる Claude は並べ方どおりの続きの範囲で、1 回ずつ／
//! 反転しているのは、選択中の今いる Claude だけ（一覧から消えた Claude の選択は消える）／
//! 答え待ちが 10 秒より若いあいだは新しい `agentctl list` を頼まない（待ちを諦める 10 秒は意図した仕様なので「同時に 1 つ」ではない）／
//! 並べ方の行のクリックは `o` と同じ動きで選択を変えない／画面が変わったら「見た目が変わった」と言う／
//! ピッカーの Enter は、前に走らせた `agentctl workspace --focus` の答えが来るまで次を走らせない（ピッカーを開き直しても）／
//! ピッカーが開いているあいだのマウス（クリック・スクロール）は、裏の一覧の選択を動かさない。

use crate::common::{agent, arrange, listed, running};
use agentctl_agents::core::cmd::Cmd;
use agentctl_agents::core::model::Order;
use agentctl_agents::core::roles::popup::Popup;
use agentctl_agents::core::roles::view::View;
use agentctl_agents::core::{Ev, Fx, Incoming, Outgoing};
use agentctl_types::{AgentState, Call, Observation, Project};
use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use zellij_plugin_kit::core::event::{Effect, Event, Key, Mouse};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;
use zellij_plugin_kit::testing::{left_click, opened_menu, press, screen, tabs};

/// (セッション、タブ、ペイン)。ペイン 7・8・10 は画面の配置にあり、99 はない。
const POOL: [(&str, u64, u32); 6] =
    [("main", 2, 7), ("main", 2, 8), ("main", 1, 10), ("elsewhere", 5, 1), ("elsewhere", 5, 2), ("main", 3, 99)];
/// 画面の行数。Claude が 6 つ並ぶと入りきらず、スクロールとメニューが下にはみ出して上へずれる場合を通る。
const ROWS: usize = 6;
const LOCAL_PANES: [u32; 3] = [7, 8, 10];
/// ピッカーに並ぶプロジェクト。
const PROJECTS: [&str; 2] = ["/p/x", "/p/y"];

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Down,
    Up,
    Order,
    Enter,
    /// `N`（ピッカーを開く）。
    New,
    Esc,
}

#[derive(Debug, Clone)]
enum Step {
    Listed(Vec<(usize, AgentState)>),
    ListFailed,
    Press(Pick),
    ClickLine(usize),
    /// マウスのスクロール（true で下）。
    Scroll(bool),
    Timer,
    Advance(u64),
    Activate(bool),
    Watched(bool),
    OrderLoaded(Option<Order>),
    CloseSelected,
    RemoveSelected,
    ProjectsArrive,
    /// 走らせた `agentctl workspace --focus` の答え（成功か失敗か）。
    WorkspaceDone(bool),
}

/// 開いているピッカー。
#[derive(Debug, Clone, Copy)]
struct PickerModel {
    loaded: bool,
    selected: usize,
}

#[derive(Debug, Clone)]
struct Model {
    agents: Vec<Observation>,
    order: Order,
    selected: Option<(String, u32)>,
    now: u64,
    pending_since: Option<u64>,
    active: bool,
    unwatched: bool,
    hint: bool,
    clicks: u64,
    picker: Option<PickerModel>,
    /// 答えを待っている `agentctl workspace --focus` のリポジトリ。
    opening: Option<String>,
}

/// 1 回の操作で頼むはずの `agentctl list` と、そのほかの効果。
#[derive(Debug, Default, PartialEq)]
struct Expect {
    list: bool,
    save_order: Option<Order>,
    switch_to: Option<(String, u32)>,
    focus_pane: Option<u32>,
    close: Option<(String, u32)>,
    remove: Option<String>,
    projects: bool,
    workspace: Option<String>,
}

fn rank(state: AgentState) -> u8 {
    match state {
        AgentState::Blocked => 0,
        AgentState::Idle => 1,
        AgentState::Working => 2,
        AgentState::Unknown => 3,
    }
}

impl Model {
    fn shown(&self) -> Vec<&Observation> {
        let mut rows: Vec<&Observation> = self.agents.iter().collect();
        if self.order == Order::Priority {
            rows.sort_by_key(|a| rank(a.state));
        }
        rows
    }

    fn selected_position(&self) -> Option<usize> {
        let (session, pane) = self.selected.as_ref()?;
        self.shown().iter().position(|a| a.zellij_session == *session && a.pane_id == *pane)
    }

    /// 本体（Claude の行）の見える範囲の先頭。見出し（ヒントと並べ方の行）は固定。
    fn first_visible(&self) -> usize {
        let room = ROWS - 1 - usize::from(self.hint);
        let n = self.agents.len();
        if room >= n {
            return 0;
        }
        self.selected_position().unwrap_or(0).saturating_sub(room / 2).min(n - room)
    }

    fn selected_exists(&self) -> bool {
        self.selected.as_ref().is_some_and(|(s, p)| self.agents.iter().any(|a| a.zellij_session == *s && a.pane_id == *p))
    }

    fn poll(&mut self) -> bool {
        let waiting = self.pending_since.is_some_and(|since| self.now - since < 10);
        if self.unwatched || waiting {
            return false;
        }
        self.pending_since = Some(self.now);
        true
    }

    fn toggle_order(&mut self, expect: &mut Expect) {
        self.order = if self.order == Order::Grouped { Order::Priority } else { Order::Grouped };
        expect.save_order = Some(self.order);
    }

    fn move_selection(&mut self, down: bool) {
        let keys: Vec<(String, u32)> = self.shown().iter().map(|a| (a.zellij_session.clone(), a.pane_id)).collect();
        if keys.is_empty() {
            return;
        }
        let at = self.selected.as_ref().and_then(|s| keys.iter().position(|k| k == s));
        let next = match (down, at) {
            (true, None) => 0,
            (true, Some(i)) => (i + 1).min(keys.len() - 1),
            (false, None) => keys.len() - 1,
            (false, Some(i)) => i.saturating_sub(1),
        };
        self.selected = Some(keys[next].clone());
    }

    fn step(&mut self, step: &Step) -> Expect {
        let mut expect = Expect::default();
        match step {
            Step::Listed(items) => {
                self.agents = items.iter().map(|(i, state)| agent(POOL[*i].0, POOL[*i].1, POOL[*i].2, *state)).collect();
                if !self.selected_exists() {
                    self.selected = None;
                }
                self.pending_since = None;
                self.hint = false;
            }
            Step::ListFailed => {
                self.pending_since = None;
                self.hint = true;
            }
            Step::Press(pick) if self.picker.is_some() => {
                self.hint = false;
                let picker = self.picker.as_mut().expect("checked by the guard");
                let last = if picker.loaded { PROJECTS.len() - 1 } else { 0 };
                match pick {
                    Pick::Down => picker.selected = (picker.selected + 1).min(last),
                    Pick::Up => picker.selected = picker.selected.saturating_sub(1),
                    Pick::Esc => self.picker = None,
                    Pick::Enter if picker.loaded && self.opening.is_none() => {
                        let repo = PROJECTS[picker.selected].to_string();
                        self.opening = Some(repo.clone());
                        expect.workspace = Some(repo);
                    }
                    Pick::Enter | Pick::Order | Pick::New => {}
                }
            }
            Step::Press(pick) => {
                self.hint = false;
                match pick {
                    Pick::New => {
                        self.picker = Some(PickerModel { loaded: false, selected: 0 });
                        expect.projects = true;
                    }
                    Pick::Esc => {}
                    Pick::Down => self.move_selection(true),
                    Pick::Up => self.move_selection(false),
                    Pick::Order => self.toggle_order(&mut expect),
                    Pick::Enter => {
                        if let Some((session, pane)) = self.selected.clone().filter(|_| self.selected_exists()) {
                            if session != "main" {
                                expect.switch_to = Some((session, pane));
                            } else if LOCAL_PANES.contains(&pane) {
                                expect.focus_pane = Some(pane);
                            } else {
                                self.hint = true;
                            }
                        }
                    }
                }
            }
            // ピッカーはマウスで操作せず、裏の一覧にも渡さない
            Step::ClickLine(_) | Step::Scroll(_) if self.picker.is_some() => self.clicks += 1,
            Step::Scroll(down) => {
                self.hint = false;
                self.move_selection(*down);
            }
            Step::ClickLine(line) => {
                self.clicks += 1;
                // 先頭がヒント（あれば）、次が並べ方の行、そのあとに Claude の行
                let row = line.checked_sub(usize::from(self.hint)).filter(|_| *line < ROWS);
                let first = self.first_visible();
                self.hint = false;
                match row {
                    Some(0) => self.toggle_order(&mut expect),
                    Some(n) => {
                        if let Some(a) = self.shown().get(first + n - 1) {
                            self.selected = Some((a.zellij_session.clone(), a.pane_id));
                        }
                    }
                    None => {}
                }
            }
            Step::Timer => expect.list = self.active && self.poll(),
            Step::Advance(secs) => self.now += secs,
            Step::Activate(on) => {
                let became = *on && !self.active;
                self.active = *on;
                expect.list = became && self.poll();
            }
            Step::Watched(watched) => self.unwatched = !watched,
            Step::OrderLoaded(order) => self.order = order.unwrap_or(self.order),
            Step::CloseSelected | Step::RemoveSelected => {
                self.hint = false;
                let (session, pane) = self.selected.clone().expect("excluded by the precondition");
                if matches!(step, Step::CloseSelected) {
                    expect.close = Some((session, pane));
                } else {
                    expect.remove = Some(format!("/work/proj{pane}"));
                }
                expect.list = self.poll();
            }
            Step::ProjectsArrive => {
                if let Some(picker) = &mut self.picker {
                    *picker = PickerModel { loaded: true, selected: 0 };
                }
            }
            Step::WorkspaceDone(ok) => {
                self.picker = None;
                self.opening = None;
                self.hint = !ok;
            }
        }
        expect
    }
}

impl ReferenceStateMachine for Model {
    type State = Model;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Model> {
        Just(Model {
            agents: Vec::new(),
            order: Order::Grouped,
            selected: None,
            now: 0,
            pending_since: None,
            active: true,
            unwatched: false,
            hint: false,
            clicks: 0,
            picker: None,
            opening: None,
        })
        .boxed()
    }

    fn transitions(_: &Model) -> BoxedStrategy<Step> {
        let state = prop_oneof![Just(AgentState::Working), Just(AgentState::Blocked), Just(AgentState::Idle), Just(AgentState::Unknown)];
        let list = prop::collection::vec(prop::option::of(state), POOL.len())
            .prop_map(|slots| Step::Listed(slots.into_iter().enumerate().filter_map(|(i, s)| s.map(|s| (i, s))).collect()));
        let pick = prop_oneof![
            3 => Just(Pick::Down),
            3 => Just(Pick::Up),
            3 => Just(Pick::Order),
            3 => Just(Pick::Enter),
            1 => Just(Pick::New),
            1 => Just(Pick::Esc),
        ];
        prop_oneof![
            4 => list,
            1 => Just(Step::ListFailed),
            5 => pick.prop_map(Step::Press),
            3 => (0usize..9).prop_map(Step::ClickLine),
            1 => any::<bool>().prop_map(Step::Scroll),
            2 => Just(Step::Timer),
            2 => (0u64..15).prop_map(Step::Advance),
            1 => any::<bool>().prop_map(Step::Activate),
            1 => any::<bool>().prop_map(Step::Watched),
            1 => prop::option::of(prop_oneof![Just(Order::Grouped), Just(Order::Priority)]).prop_map(Step::OrderLoaded),
            1 => Just(Step::CloseSelected),
            1 => Just(Step::RemoveSelected),
            1 => Just(Step::ProjectsArrive),
            1 => any::<bool>().prop_map(Step::WorkspaceDone),
        ]
        .boxed()
    }

    fn apply(mut state: Model, step: &Step) -> Model {
        state.step(step);
        state
    }

    fn preconditions(state: &Model, step: &Step) -> bool {
        match step {
            Step::CloseSelected | Step::RemoveSelected => state.picker.is_none() && state.selected_exists(),
            // 走らせていない workspace の答えは来ない
            Step::WorkspaceDone(_) => state.opening.is_some(),
            _ => true,
        }
    }
}

/// 色を含む描画（反転は ANSI だけの違いなので、色を含めて比べる）。
fn drawn(view: &mut View) -> Vec<String> {
    view.handle(Event::Resize { rows: ROWS, cols: 40 });
    view.draw(ROWS, 40)
}

struct Sut {
    view: View,
    model: Model,
    /// 直前の操作のあとの画面。変わったのに「見た目が変わった」と言わなければ、画面が古いままになる。
    last_screen: Vec<String>,
}

fn run(view: &mut View, now: u64, event: Ev) -> Vec<Fx> {
    view.layout_mut().now = now;
    view.handle(event)
}

fn asked_list(effects: &[Fx]) -> bool {
    effects.contains(&Effect::Run(Cmd::Agentctl(Call::List)))
}

fn effect_of<T>(effects: &[Fx], pick: impl Fn(&Fx) -> Option<T>) -> Option<T> {
    effects.iter().find_map(pick)
}

/// メニューを開き、worktree の削除を状態の確認と確認のメニューを経て実行する。
fn remove_through_menus(view: &mut View, now: u64) -> Vec<Fx> {
    let mut all = run(view, now, press('m'));
    let spec = opened_menu(&all).expect("the menu of the selected agent");
    let mut popup = Popup::new(spec, 9);
    let handle = |popup: &mut Popup, event: Ev| popup.handle(event);
    handle(&mut popup, Event::Key(Key::Down));
    let asked = handle(&mut popup, Event::Key(Key::Enter));
    let Some(Effect::Run(Cmd::Agentctl(Call::StatusCheck { path }))) = asked.into_iter().next() else {
        panic!("the worktree is checked first")
    };
    let clean = serde_json::json!({"dirty": false, "files": [], "branch_merged": true}).to_string();
    handle(&mut popup, Event::CmdDone { cmd: Cmd::Agentctl(Call::StatusCheck { path }), result: Ok(clean) });
    let confirm_asked = handle(&mut popup, Event::Key(Key::Enter));
    let Some(Effect::MenuResult { result, .. }) = confirm_asked.into_iter().next() else { panic!("a confirmation follows") };
    let opened = run(view, now, Event::MenuResult(result));
    let next = opened_menu(&opened).expect("the confirmation menu opens");
    all.extend(opened);
    let mut confirm = Popup::new(next, 9);
    handle(&mut confirm, Event::Key(Key::Down));
    let answered = handle(&mut confirm, Event::Key(Key::Enter));
    let Some(Effect::MenuResult { result, .. }) = answered.into_iter().next() else { panic!("the confirmation answers") };
    all.extend(run(view, now, Event::MenuResult(result)));
    all
}

impl StateMachineTest for Sut {
    type SystemUnderTest = Sut;
    type Reference = Model;

    fn init_test(ref_state: &Model) -> Sut {
        let mut view = running();
        // クリックの行は直近の描画で決まるので、最初に 1 度描いておく
        let last_screen = drawn(&mut view);
        view.take_dirty();
        Sut { view, model: ref_state.clone(), last_screen }
    }

    fn apply(mut sut: Sut, _: &Model, step: Step) -> Sut {
        let now = sut.model.now;
        let line_clock = (sut.model.clicks + 1) * 1000;
        let opening = sut.model.opening.clone();
        let expect = sut.model.step(&step);
        let after = sut.model.now;
        let view = &mut sut.view;
        let effects = match &step {
            Step::Listed(items) => {
                let agents: Vec<Observation> = items.iter().map(|(i, s)| agent(POOL[*i].0, POOL[*i].1, POOL[*i].2, *s)).collect();
                run(view, now, listed(&agents))
            }
            Step::ListFailed => run(view, now, Event::CmdDone { cmd: Cmd::Agentctl(Call::List), result: Err("down".into()) }),
            Step::Press(Pick::Down) => run(view, now, Event::Key(Key::Down)),
            Step::Press(Pick::Up) => run(view, now, Event::Key(Key::Up)),
            Step::Press(Pick::Order) => run(view, now, press('o')),
            Step::Press(Pick::Enter) => run(view, now, Event::Key(Key::Enter)),
            Step::Press(Pick::New) => run(view, now, press('N')),
            Step::Press(Pick::Esc) => run(view, now, Event::Key(Key::Esc)),
            Step::ProjectsArrive => {
                let projects: Vec<Project> = PROJECTS
                    .iter()
                    .map(|path| Project {
                        path: path.into(),
                        name: path.rsplit('/').next().unwrap().into(),
                        exists: true,
                        ..Project::default()
                    })
                    .collect();
                run(view, now, Event::CmdDone { cmd: Cmd::Agentctl(Call::Projects), result: Ok(serde_json::to_string(&projects).unwrap()) })
            }
            Step::WorkspaceDone(ok) => {
                let repo = opening.expect("excluded by the precondition");
                let result = if *ok { Ok(String::new()) } else { Err("exit 1: boom".into()) };
                run(view, now, Event::CmdDone { cmd: Cmd::Agentctl(Call::Workspace { repo: repo.into() }), result })
            }
            Step::ClickLine(line) => run(view, now, left_click(*line, line_clock)),
            Step::Scroll(true) => run(view, now, Event::Mouse(Mouse::ScrollDown)),
            Step::Scroll(false) => run(view, now, Event::Mouse(Mouse::ScrollUp)),
            Step::Timer => run(view, now, Event::Timer),
            Step::Advance(_) => Vec::new(),
            Step::Activate(on) => {
                view.layout_mut().now = now;
                arrange(view, tabs(if *on { 1 } else { 2 }))
            }
            Step::Watched(watched) => run(view, now, Event::Ext(Incoming::Attached { clients: usize::from(*watched) })),
            Step::OrderLoaded(order) => run(view, now, Event::Ext(Incoming::Order(*order))),
            Step::CloseSelected => {
                let mut all = run(view, now, press('m'));
                let spec = opened_menu(&all).expect("the menu of the selected agent");
                let result = zellij_plugin_kit::testing::choose(&spec, "Close pane", None).expect("Close pane is in the menu");
                all.extend(run(view, now, Event::MenuResult(result)));
                let closing = effect_of(&all, |fx| match fx {
                    Effect::Run(Cmd::ClosePane { session, pane_id }) => Some((session.clone(), *pane_id)),
                    _ => None,
                });
                let (session, pane_id) = closing.clone().expect("the pane is closed");
                all.extend(run(view, now, Event::CmdDone { cmd: Cmd::ClosePane { session, pane_id }, result: Ok(String::new()) }));
                assert_eq!(closing, expect.close);
                all
            }
            Step::RemoveSelected => {
                let mut all = remove_through_menus(view, now);
                let removing: Vec<&Fx> = all.iter().filter(|fx| matches!(fx, Effect::Run(Cmd::Agentctl(Call::Remove { .. })))).collect();
                assert_eq!(removing.len(), 1, "the removal runs once");
                let Effect::Run(Cmd::Agentctl(Call::Remove { path, delete_branch, force })) = removing[0].clone() else { unreachable!() };
                assert!(!delete_branch && !force);
                assert_eq!(Some(path.display().to_string()), expect.remove);
                all.extend(run(
                    view,
                    now,
                    Event::CmdDone { cmd: Cmd::Agentctl(Call::Remove { path, delete_branch, force }), result: Ok("{}".into()) },
                ));
                all
            }
        };
        assert_eq!(after, now + if let Step::Advance(secs) = step { secs } else { 0 });
        for fx in &effects {
            if let Effect::OpenPopup { line, height, .. } = fx {
                // サイドバーのペインは 2 行目（y = 1）から ROWS 行。メニューの下端はそこからはみ出さない（ペインより高いときは画面の先頭）
                assert!(*line + *height <= 1 + ROWS || *line == 0, "the menu at line {line} (height {height}) is out of the pane");
            }
        }
        assert_eq!(asked_list(&effects), expect.list, "asking agentctl list after {step:?}");
        assert_eq!(
            effect_of(&effects, |fx| match fx {
                Effect::Ext(Outgoing::SaveOrder(order)) => Some(*order),
                _ => None,
            }),
            expect.save_order,
            "saving the order after {step:?}"
        );
        assert_eq!(effects.contains(&Effect::Run(Cmd::Agentctl(Call::Projects))), expect.projects, "listing the projects after {step:?}");
        let workspaces: Vec<String> = effects
            .iter()
            .filter_map(|fx| match fx {
                Effect::Run(Cmd::Agentctl(Call::Workspace { repo })) => Some(repo.display().to_string()),
                _ => None,
            })
            .collect();
        assert_eq!(workspaces, Vec::from_iter(expect.workspace), "opening a workspace after {step:?}");
        if !matches!(step, Step::CloseSelected | Step::RemoveSelected) {
            assert_eq!(
                effect_of(&effects, |fx| match fx {
                    Effect::SwitchSessionPane { name, pane_id } => Some((name.clone(), *pane_id)),
                    _ => None,
                }),
                expect.switch_to
            );
            assert_eq!(
                effect_of(&effects, |fx| match fx {
                    Effect::FocusPane { pane_id } => Some(*pane_id),
                    _ => None,
                }),
                expect.focus_pane
            );
        }
        // Zellij と同じく、操作のたびに描き直した画面を見る
        let dirty = sut.view.take_dirty();
        let shown = screen(&mut sut.view, ROWS, 40);
        // 反転（選択）は ANSI だけの違いなので、色を含む描画で比べる
        let drawn = drawn(&mut sut.view);
        assert!(dirty || drawn == sut.last_screen, "the screen changed after {step:?} but the view did not ask to be redrawn");
        sut.last_screen = drawn;
        if let Some(picker) = sut.model.picker {
            assert!(shown.shows("New workspace"), "the picker is open");
            if picker.loaded {
                let selected = shown.selected_line().map(str::to_string);
                assert!(selected.is_some_and(|line| line.contains(PROJECTS[picker.selected])), "the chosen project is highlighted");
            }
            return sut;
        }
        let top = usize::from(sut.model.hint);
        let name = if sut.model.order == Order::Grouped { "grouped" } else { "priority" };
        assert_eq!(shown.lines[top], format!("order: {name} ⇅"), "the order line leads the list");
        let panes: Vec<u32> = shown.lines[top + 1..]
            .iter()
            .filter_map(|line| line.split("wt/").nth(1))
            .map(|rest| rest.chars().take_while(char::is_ascii_digit).collect::<String>().parse().unwrap())
            .collect();
        let all: Vec<u32> = sut.model.shown().iter().map(|a| a.pane_id).collect();
        let first = sut.model.first_visible();
        let room = ROWS - 1 - top;
        assert_eq!(
            panes,
            all[first..(first + room).min(all.len())],
            "the agents in the chosen order, from where the selection stays in view"
        );
        assert!(sut.model.selected_position().is_none_or(|at| (first..first + room).contains(&at)), "the selected agent is in view");
        let highlighted = shown.selected_line().map(str::to_string);
        let wanted = sut.model.selected.as_ref().filter(|_| sut.model.selected_exists()).map(|(_, pane)| format!("wt/{pane}"));
        assert_eq!(highlighted.is_some(), wanted.is_some());
        if let (Some(line), Some(wanted)) = (&highlighted, &wanted) {
            assert!(line.contains(wanted.as_str()), "{line} should be {wanted}");
        }
        sut
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_agent_list_keeps_its_order_selection_and_polling_rules_whatever_the_user_and_zellij_do(sequential 1..40 => Sut);
}
