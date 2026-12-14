//! view の下半分（Claude の一覧）の状態機械を、ランダムな操作の列で確かめる。木は前に置いてある固定の行（今のセッションのタブ 3 つ）で、
//! 1 本の選択は木の行から一覧の行へ続く。Claude 1 つは一覧の 2 行（状態・場所・タブの行と、タイトルの行）を占める。
//!
//! 操作: 一覧の答えの到着（問い合わせの全部に答える `Listed` と `ListFailed`、残っている問いを 1 つずつ成功か失敗で答える `AnswerOne`、
//! 前の世代の問いの遅れた答え `StaleAnswer`）、j・k・Enter・Esc、区切りの線と一覧の行のクリック、ポインタの移動とマウスのスクロール、
//! タイマー、時計を進める、タブの切り替え、セッションを見ている人の有無、メニューから「ペインを閉じる」。
//! 参照モデル: 受け取った一覧、選択（木の何番目の行か、Claude の識別子）、ポインタの最後の行、
//! 2 段の問い合わせ（段、答えのない問い、答えのあった分、始めた時刻）、時計（ミリ秒）、一覧のヒントの有無（クリックの行の数え方が変わる）を、実装を呼ばずに別に持つ。
//! 不変条件: 一覧の領域は先頭にヒント（あれば）が固定され、Claude の行が増えて収まらなくても、
//! 残りの行の中で表示範囲が行単位でずれて、選択中の Claude は 2 行とも見える／並んでいる Claude は（タブ、ペイン）の順の続きの範囲で、1 回ずつ／
//! 一覧に出るのは今のセッションの Claude だけで、問うのも今のセッションだけ（Zellij に他のセッションの Claude がいても）／
//! どちらの行を押しても同じ Claude／帯が出ているのは、選択中の木の 1 行か、選択中の Claude の 2 行だけ（一覧から消えた Claude の選択は消える）／
//! 答え待ちが 10 秒（ミリ秒で数える）より若いあいだは新しい問い合わせを頼まない。10 秒を過ぎたら、答えのない問いを失敗として締める（最後の保険。1 つの問いの時間切れは、問いのプロセスが `timeout` で持つ）。
//! 締めたあとの新しい問い合わせも、今のセッションを問う。出す問いの対象は、参照モデルと完全に一致する／
//! 出ている問いは、どの対象についても 1 本までで、同じ世代のもの／全部が失敗したあとは、一覧の領域の先頭にそのヒントがある／
//! スクロールは、ポインタのある領域（木か一覧）の行の中だけで選択を動かす／
//! 画面が変わったら「見た目が変わった」と言う。

use crate::common::{
    agent, arrange_with_bar, clock, command_result, listed_pending, panes_json, screen, screen_for, sidebar, timed_out_all_pending, watched,
};
use std::collections::{BTreeMap, BTreeSet};

use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use zellij_plugin_kit::core::event::{Effect, Event, Key, Mouse, SidebarCmd};
use zellij_plugin_kit::core::role::Role;
use zellij_plugin_kit::presentation::Draw;
use zellij_plugin_kit::testing::{left_click, opened_menu, press};
use zellij_workspaces::core::agents::{AgentState, Observation};
use zellij_workspaces::core::cmd::Cmd;
use zellij_workspaces::core::roles::view::View;
use zellij_workspaces::core::{Ev, Fx};

/// (セッション、タブ、ペイン)。ペイン 7・8・10 は画面の配置にあり、99 と 20 はない。`other` の Claude は、問わないので一覧に出ない。
const POOL: [(&str, u64, u32); 6] = [("main", 2, 7), ("main", 2, 8), ("main", 1, 10), ("other", 5, 1), ("main", 3, 20), ("main", 3, 99)];
/// 画面の行数。木の領域は 8 行（木の本文 3 行が全部入る）、区切りの線が 9 行目、一覧は 5 行（Claude 2 つ半）。
/// Claude が 3 つ以上並ぶと一覧に入りきらず、スクロールとメニューが下にはみ出して上へずれる場合を通る。
const ROWS: usize = 14;
const TREE_ROWS: usize = 8;
const SEPARATOR: usize = TREE_ROWS;
const LIST_TOP: usize = SEPARATOR + 1;
const LIST_ROWS: usize = ROWS - LIST_TOP;
const LOCAL_PANES: [u32; 3] = [7, 8, 10];
/// 木の選べる行（上から）。画面での表示（`screen` が読みやすくしたもの）。
const TREE_KEYS: [&str; 3] = ["t1", "t2", "t3"];
/// Claude 1 つが占める、一覧の行の数。
const AGENT_ROWS: usize = zellij_workspaces::core::roles::view::AGENT_ROWS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Outcome {
    Ok,
    Failed,
    TimedOut,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    Down,
    Up,
    Enter,
    Esc,
}

#[derive(Debug, Clone)]
enum Step {
    /// 出している問い合わせが、`POOL` のこれらの Claude を見つけて終わる（問い合わせを出しているあいだだけ）。
    Listed(Vec<(usize, AgentState)>),
    /// 出している問い合わせの 1 段目が、すべて失敗して終わる（同じく、出しているあいだだけ）。
    ListFailed,
    /// 残っている問いの `index` 番目（問いの数で割った余り）に、成功・失敗・時間切れ（`timeout` が 124 で返す）のどれかで答える。成功のときの中身は、`POOL` のこれらの Claude を見つける世界。
    AnswerOne(usize, Outcome, Vec<(usize, AgentState)>),
    /// 前の世代の問いの、遅れた答えが届く（捨てられ、何も起きない）。
    StaleAnswer,
    Press(Pick),
    /// 区切りの線から下の行（ペインの外も）をクリックする。
    ClickLine(usize),
    /// ポインタが動いた（押していない）。
    Hover(usize),
    /// マウスのスクロール（true で下）。
    Scroll(bool),
    Timer,
    /// 時計を進める（ミリ秒）。
    Advance(u64),
    Activate(bool),
    Watched(bool),
    CloseSelected,
    /// `focus` の keybind でフォーカスを借りる（選択は今のタブ t1 の行から始まる）。
    Focus,
}

#[derive(Debug, Clone, PartialEq)]
enum Sel {
    Tree(usize),
    Agent(String, u32),
}

/// 問いのプロセスの寿命（ミリ秒）。`timeout -k 1 5` で、5 秒で TERM、1 秒後に kill。
const QUERY_LIFE_MS: u64 = 6_000;

/// 問いの対象: セッションと、2 段目ならペイン。
type Target = (String, Option<u32>);

#[derive(Debug, Clone)]
enum Stage {
    /// 1 段目。まだ答えのないセッションと、答えのあったセッション（`Err` は失敗、`Ok` は見つけた Claude の `POOL` の番号）。
    One { waiting: BTreeSet<String>, listed: BTreeMap<String, Result<Vec<usize>, Outcome>> },
    /// 2 段目。まだ答えのないペインと、画面を読めた Claude（`POOL` の番号と状態）。
    Two { waiting: BTreeSet<(String, u32)>, seen: Vec<(usize, AgentState)> },
}

#[derive(Debug, Clone)]
struct Q {
    started: u64,
    stage: Stage,
}

#[derive(Debug, Clone)]
struct Model {
    agents: Vec<Observation>,
    selected: Option<Sel>,
    /// フォーカスを借りているか。選択の帯は、借りているあいだだけ出る。借りたものを返す（Esc、ほかのペインやセッションへ移る操作）と、選択は消える。
    leased: bool,
    pointer: Option<usize>,
    /// ミリ秒。
    now: u64,
    /// 出している問い合わせ。
    survey: Option<Q>,
    active: bool,
    unwatched: bool,
    hint: bool,
    /// ヒントが、1 段目がすべて失敗したことのものなら、その文（`zellij list-panes in <最初のセッション>: <理由>`）。
    failed_hint: Option<String>,
    clicks: u64,
}

/// 1 回の操作で頼むはずの問い合わせ（1 段目）と、そのほかの効果。
#[derive(Debug, Default, PartialEq)]
struct Expect {
    /// 出すはずの問い（1 段目か 2 段目）の対象。
    asks: Vec<Target>,
    focus_pane: Option<u32>,
    close: Option<(String, u32)>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Area {
    Tree,
    List,
}

impl Model {
    fn keys(&self) -> Vec<Sel> {
        (0..TREE_KEYS.len()).map(Sel::Tree).chain(self.agent_keys()).collect()
    }

    fn agent_keys(&self) -> Vec<Sel> {
        self.agents.iter().map(|a| Sel::Agent(a.zellij_session.clone(), a.pane_id)).collect()
    }

    fn selected_position(&self) -> Option<usize> {
        let selected = self.selected.as_ref()?;
        self.agent_keys().iter().position(|key| key == selected)
    }

    /// 本体（Claude の行。1 つが `AGENT_ROWS` 行）の行の数。
    fn body_lines(&self) -> usize {
        self.agents.len() * AGENT_ROWS
    }

    /// 本体の見える行の数。見出し（ヒント）は固定。
    fn room(&self) -> usize {
        LIST_ROWS - usize::from(self.hint)
    }

    /// 本体の見える範囲の先頭の行。選択中の Claude の 1 行目を基準に置く。
    fn first_visible(&self) -> usize {
        let (room, n) = (self.room(), self.body_lines());
        if room >= n {
            return 0;
        }
        (self.selected_position().unwrap_or(0) * AGENT_ROWS).saturating_sub(room / 2).min(n - room)
    }

    fn selected_exists(&self) -> bool {
        match &self.selected {
            Some(Sel::Agent(..)) => self.selected_position().is_some(),
            Some(Sel::Tree(_)) => true,
            None => false,
        }
    }

    fn selected_agent(&self) -> Option<(String, u32)> {
        match &self.selected {
            Some(Sel::Agent(session, pane)) if self.selected_position().is_some() => Some((session.clone(), *pane)),
            _ => None,
        }
    }

    /// 問い合わせの一覧を、見つけた Claude にする。ヒントは消え、一覧から消えた Claude の選択も消える。
    fn finish(&mut self, found: &[(usize, AgentState)]) {
        self.agents = found.iter().map(|(i, state)| agent(POOL[*i].0, POOL[*i].1, POOL[*i].2, *state)).collect();
        assert!(self.agents.iter().all(|agent| agent.zellij_session == "main"), "only the current session is asked");
        // 並びは、問い合わせが決める（セッション、タブ、ペインの順）
        self.agents.sort_by(|a, b| (&a.zellij_session, a.tab_id, a.pane_id).cmp(&(&b.zellij_session, b.tab_id, b.pane_id)));
        if matches!(self.selected, Some(Sel::Agent(..))) && !self.selected_exists() {
            self.selected = None;
        }
        self.hint = false;
        self.failed_hint = None;
        self.survey = None;
    }

    /// 残っている問い（セッション、ペインの順）。
    fn outstanding(&self) -> Vec<Target> {
        match self.survey.as_ref().map(|q| &q.stage) {
            Some(Stage::One { waiting, .. }) => waiting.iter().map(|session| (session.clone(), None)).collect(),
            Some(Stage::Two { waiting, .. }) => waiting.iter().map(|(session, pane)| (session.clone(), Some(*pane))).collect(),
            None => Vec::new(),
        }
    }

    /// 1 段目がそろった。全部失敗ならヒント、Claude がいなければ空の一覧、いれば 2 段目（始めたときに答えのなかったペインは問わない）。返すのは 2 段目の問い。
    fn first_stage_over(&mut self) -> Vec<Target> {
        let Some(Q { stage: Stage::One { listed, .. }, .. }) = self.survey.take() else { return Vec::new() };
        if listed.values().all(Result::is_err) {
            self.hint = true;
            let (session, outcome) =
                listed.iter().find_map(|(session, found)| found.as_ref().err().map(|o| (session, *o))).expect("a failure");
            let reason = if outcome == Outcome::TimedOut { "timed out" } else { "exit 1: x" };
            self.failed_hint = Some(format!("zellij list-panes in {session}: {reason}"));
            return Vec::new();
        }
        let waiting: BTreeSet<(String, u32)> =
            listed.iter().flat_map(|(session, found)| found.iter().flatten().map(move |i| (session.clone(), POOL[*i].2))).collect();
        if waiting.is_empty() {
            self.finish(&[]);
            return Vec::new();
        }
        let asks = waiting.iter().map(|(session, pane)| (session.clone(), Some(*pane))).collect();
        // 2 段目の上限は、1 段目が終わったときから数える
        self.survey = Some(Q { started: self.now, stage: Stage::Two { waiting, seen: Vec::new() } });
        asks
    }

    /// 問い `target` に答える（成功なら、世界 `present` の通りに）。返すのは、これで出る 2 段目の問い。
    fn answer(&mut self, target: &Target, outcome: Outcome, present: &[(usize, AgentState)]) -> Vec<Target> {
        let ok = outcome == Outcome::Ok;
        let Some(q) = self.survey.as_mut() else { return Vec::new() };
        match (&mut q.stage, target) {
            (Stage::One { waiting, listed }, (session, None)) if waiting.contains(session) => {
                waiting.remove(session);
                let found = present.iter().filter(|(i, _)| POOL[*i].0 == session).map(|(i, _)| *i).collect();
                listed.insert(session.clone(), if ok { Ok(found) } else { Err(outcome) });
                if waiting.is_empty() {
                    return self.first_stage_over();
                }
            }
            (Stage::Two { waiting, seen }, (session, Some(pane))) if waiting.contains(&(session.clone(), *pane)) => {
                waiting.remove(&(session.clone(), *pane));
                if ok {
                    let found = present.iter().find(|(i, _)| POOL[*i].0 == session && POOL[*i].2 == *pane);
                    let at = POOL.iter().position(|(s, _, p)| s == session && p == pane).expect("a pane of the pool");
                    seen.push((at, found.map_or(AgentState::Unknown, |(_, state)| *state)));
                }
                if waiting.is_empty() {
                    let seen = std::mem::take(seen);
                    self.finish(&seen);
                }
            }
            _ => {}
        }
        Vec::new()
    }

    /// 時計を `ms` 進める。問いのプロセスは、始めてから 6 秒（5 秒と kill の 1 秒）で `timeout` に打ち切られ、時間切れの答えが届く。
    /// 打ち切られる時刻ごとに時計を進めて答える（1 段目が終われば 2 段目はそこから数える）。返すのは、そのあいだに出た問い。
    fn advance(&mut self, ms: u64) -> Vec<Target> {
        let until = self.now + ms;
        let mut asks = Vec::new();
        while let Some(due) = self.survey.as_ref().map(|q| q.started + QUERY_LIFE_MS).filter(|due| *due <= until) {
            self.now = self.now.max(due);
            for target in self.outstanding() {
                asks.extend(self.answer(&target, Outcome::TimedOut, &[]));
            }
        }
        self.now = until;
        asks.sort();
        asks
    }

    /// 問い合わせを始める機会（周期のタイマー、タブが前に出たとき、ペインを閉じたあと）。返すのは、出す問い。
    fn poll(&mut self) -> Vec<Target> {
        if self.unwatched {
            return Vec::new();
        }
        // 問いは 6 秒で打ち切られるので、出ている問い合わせは、いつも段の上限（10 秒）より若い
        if let Some(q) = &self.survey {
            assert!(self.now - q.started < 10_000, "a query older than the limit of a stage is still out");
            return Vec::new();
        }
        // 問うのは今のセッションだけ（走査が他のセッションを知っていても）
        let live: BTreeSet<String> = ["main"].into_iter().map(String::from).collect();
        let asks = live.iter().map(|session| (session.clone(), None)).collect();
        self.survey = Some(Q { started: self.now, stage: Stage::One { waiting: live, listed: BTreeMap::new() } });
        asks
    }

    fn move_selection(&mut self, down: bool, keys: &[Sel]) {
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

    /// スクロールの領域。ポインタが木の領域か一覧の領域にあればそれ、区切りの線の上か見ていないときは選択のある領域（なければ木）。
    fn scroll_area(&self) -> Area {
        match self.pointer {
            Some(line) if line < TREE_ROWS => Area::Tree,
            Some(line) if line >= LIST_TOP => Area::List,
            _ if matches!(self.selected, Some(Sel::Agent(..))) => Area::List,
            _ => Area::Tree,
        }
    }

    fn step(&mut self, step: &Step) -> Expect {
        let mut expect = Expect::default();
        match step {
            // 問い合わせの全部に答える（出す問いは、答えるたびに出るので、ここでは数えない）
            Step::Listed(items) => {
                while let Some(target) = self.outstanding().first().cloned() {
                    self.answer(&target, Outcome::Ok, items);
                }
            }
            Step::ListFailed => {
                while let Some(target) = self.outstanding().first().cloned() {
                    self.answer(&target, Outcome::TimedOut, &[]);
                }
            }
            Step::AnswerOne(index, outcome, present) => {
                let outstanding = self.outstanding();
                let target = outstanding[index % outstanding.len()].clone();
                expect.asks = self.answer(&target, *outcome, present);
            }
            // 前の世代の答えは捨てられる。何も起きない
            Step::StaleAnswer => {}
            Step::Press(pick) => {
                self.hint = false;
                self.failed_hint = None;
                match pick {
                    Pick::Down => self.move_selection(true, &self.keys()),
                    Pick::Up => self.move_selection(false, &self.keys()),
                    Pick::Esc => {
                        if self.leased {
                            self.leased = false;
                            self.selected = None;
                            // 借りる前にフォーカスのあった端末（`sidebar()` では 10）へ戻す
                            expect.focus_pane = Some(10);
                        }
                    }
                    Pick::Enter => {
                        if let Some((_, pane)) = self.selected_agent() {
                            if LOCAL_PANES.contains(&pane) {
                                expect.focus_pane = Some(pane);
                            } else {
                                self.hint = true;
                                self.failed_hint = None;
                            }
                            // 別のペインへ移ると、借りていたフォーカスは返る
                            if self.leased && expect.focus_pane.is_some() {
                                self.leased = false;
                                self.selected = None;
                            }
                        }
                    }
                }
            }
            Step::Hover(line) => self.pointer = Some(*line),
            Step::Scroll(down) => {
                self.hint = false;
                self.failed_hint = None;
                let area = self.scroll_area();
                let keys: Vec<Sel> = match area {
                    Area::Tree => (0..TREE_KEYS.len()).map(Sel::Tree).collect(),
                    Area::List => self.agent_keys(),
                };
                if !self.leased {
                    // 借りていないときは、表示の先頭を 1 行動かした位置が基準の行を真ん中に置く位置になるよう、Claude を選ぶ
                    // （Claude の 1 行目だけが選べる。進む向きの次の 1 行目、なければ端の Claude）。木は全部見えているので動かない
                    let (n, room) = (self.body_lines(), self.room());
                    if matches!(area, Area::List) && n > 0 && room < n {
                        let start = self.first_visible();
                        let moved = if *down { (start + 1).min(n - room) } else { start.saturating_sub(1) };
                        if moved != start {
                            let at = moved + room / 2;
                            let count = self.agents.len();
                            let index = if *down {
                                (0..count).find(|i| i * AGENT_ROWS >= at).unwrap_or(count - 1)
                            } else {
                                (0..count).rev().find(|i| i * AGENT_ROWS <= at).unwrap_or(0)
                            };
                            let a = &self.agents[index];
                            self.selected = Some(Sel::Agent(a.zellij_session.clone(), a.pane_id));
                        }
                    }
                } else if self.selected.as_ref().is_some_and(|selected| keys.contains(selected)) {
                    self.move_selection(*down, &keys);
                } else {
                    // 借りているときは、選択がなければ今見えている位置から 1 つ動き、別の領域にあれば起点を選ぶだけ
                    let none = self.selected.is_none();
                    let start = match area {
                        // 今のタブの行（アクティブなら t1、そうでなければ t2 がアクティブなタブ）
                        Area::Tree => Some(Sel::Tree(if self.active { 0 } else { 1 })),
                        // 見えている先頭の行の Claude（2 行目から見えていれば、その Claude）
                        Area::List => self.agents.get(self.first_visible() / AGENT_ROWS).map(|a| Sel::Agent(a.zellij_session.clone(), a.pane_id)),
                    };
                    if let Some(start) = start.filter(|start| keys.contains(start)) {
                        self.selected = Some(start);
                        if none {
                            self.move_selection(*down, &keys);
                        }
                    }
                }
            }
            Step::ClickLine(line) => {
                self.clicks += 1;
                self.pointer = Some(*line);
                // 区切りの線より上は木。そこから先頭がヒント（あれば）、そのあとに Claude の行（1 つが 2 行。どちらの行でも同じ Claude）
                let row = line.checked_sub(LIST_TOP).and_then(|local| local.checked_sub(usize::from(self.hint))).filter(|_| *line < ROWS);
                let first = self.first_visible();
                self.hint = false;
                self.failed_hint = None;
                let target = row.and_then(|n| self.agents.get((first + n) / AGENT_ROWS).map(|a| Sel::Agent(a.zellij_session.clone(), a.pane_id)));
                self.selected = target.or(self.selected.take());
            }
            Step::Timer => expect.asks = if self.active { self.poll() } else { Vec::new() },
            Step::Advance(ms) => expect.asks = self.advance(*ms),
            Step::Activate(on) => {
                let became = *on && !self.active;
                self.active = *on;
                // 前に出てきた view は、借りていなければ、前の選択を引き継がない
                if became && !self.leased {
                    self.selected = None;
                }
                expect.asks = if became { self.poll() } else { Vec::new() };
            }
            Step::Watched(watched) => self.unwatched = !watched,
            Step::Focus => {
                self.leased = true;
                self.selected = Some(Sel::Tree(0));
            }
            Step::CloseSelected => {
                self.hint = false;
                self.failed_hint = None;
                expect.close = Some(self.selected_agent().expect("excluded by the precondition"));
                expect.asks = self.poll();
            }
        }
        expect
    }
}

fn outcome() -> impl Strategy<Value = Outcome> {
    prop_oneof![8 => Just(Outcome::Ok), 1 => Just(Outcome::Failed), 1 => Just(Outcome::TimedOut)]
}

/// Zellij にいる Claude（`POOL` のうちのいくつかと、その状態）。
fn present() -> impl Strategy<Value = Vec<(usize, AgentState)>> {
    let state = prop_oneof![Just(AgentState::Working), Just(AgentState::Blocked), Just(AgentState::Idle), Just(AgentState::Unknown)];
    prop::collection::vec(prop::option::of(state), POOL.len())
        .prop_map(|slots| slots.into_iter().enumerate().filter_map(|(i, s)| s.map(|s| (i, s))).collect())
}

impl ReferenceStateMachine for Model {
    type State = Model;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Model> {
        Just(Model {
            agents: Vec::new(),
            selected: None,
            leased: false,
            pointer: None,
            now: 0,
            survey: None,
            active: true,
            unwatched: false,
            hint: false,
            failed_hint: None,
            clicks: 0,
        })
        .boxed()
    }

    fn transitions(_: &Model) -> BoxedStrategy<Step> {
        let list = present().prop_map(Step::Listed);
        let pick = prop_oneof![
            3 => Just(Pick::Down),
            3 => Just(Pick::Up),
            3 => Just(Pick::Enter),
            1 => Just(Pick::Esc),
        ];
        prop_oneof![
            4 => list,
            1 => Just(Step::ListFailed),
            4 => (any::<usize>(), outcome(), present()).prop_map(|(i, outcome, present)| Step::AnswerOne(i, outcome, present)),
            2 => Just(Step::StaleAnswer),
            5 => pick.prop_map(Step::Press),
            3 => (SEPARATOR..ROWS + 3).prop_map(Step::ClickLine),
            2 => (0..ROWS + 3).prop_map(Step::Hover),
            2 => any::<bool>().prop_map(Step::Scroll),
            2 => Just(Step::Timer),
            2 => prop_oneof![4 => 0u64..15_000, 1 => Just(5_999u64), 1 => Just(6_000u64), 1 => Just(9_999u64), 1 => Just(10_000u64)].prop_map(Step::Advance),
            1 => any::<bool>().prop_map(Step::Activate),
            1 => any::<bool>().prop_map(Step::Watched),
            1 => Just(Step::CloseSelected),
            1 => Just(Step::Focus),
        ]
        .boxed()
    }

    fn apply(mut state: Model, step: &Step) -> Model {
        state.step(step);
        state
    }

    fn preconditions(state: &Model, step: &Step) -> bool {
        match step {
            Step::CloseSelected => state.selected_agent().is_some(),
            // keybind に応えるのは、アクティブなタブの view だけ
            Step::Focus => state.active && !state.leased,
            // 答えが届くのは、問い合わせを出しているあいだだけ
            Step::Listed(_) | Step::AnswerOne(..) => state.survey.is_some(),
            Step::ListFailed => state.survey.as_ref().is_some_and(|q| matches!(q.stage, Stage::One { .. })),
            // 木の行での Enter は、木の操作（タブへ移る、開閉）。ここで見るのは一覧の操作
            Step::Press(Pick::Enter) => !matches!(state.selected, Some(Sel::Tree(_))),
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
    /// これまでに出した問い（`StaleAnswer` が、前の世代の問いに遅れて答えるのに使う）。
    asked: Vec<Cmd>,
    /// 生きている問い（出して、まだ答えが届いていない問いのプロセス）と、出した時刻。view の中の状態とは別に、出した問いと届けた答えだけから数える。
    alive: Vec<(Cmd, u64)>,
}

fn run(view: &mut View, now: u64, event: Ev) -> Vec<Fx> {
    clock(view, now);
    view.handle(event)
}

/// 効果が出した問い（対象の順）。
fn asked_targets(effects: &[Fx]) -> Vec<Target> {
    let mut asks: Vec<Target> = effects
        .iter()
        .filter_map(|fx| match fx {
            Effect::Run(Cmd::ListPanes { session, .. }) => Some((session.clone(), None)),
            Effect::Run(Cmd::DumpScreen { session, pane_id, .. }) => Some((session.clone(), Some(*pane_id))),
            _ => None,
        })
        .collect();
    asks.sort();
    asks
}

fn pool_agents(present: &[(usize, AgentState)]) -> Vec<Observation> {
    present.iter().map(|(i, s)| agent(POOL[*i].0, POOL[*i].1, POOL[*i].2, *s)).collect()
}

/// Zellij が問い `cmd` に答えたとして、ホストが view に届ける `CmdDone`（kit の本物の `translate` を通す）。
/// 時間切れは、`timeout` が打ち切ったときの終了コード 124（stderr は空）。
fn reply(cmd: &Cmd, outcome: Outcome, present: &[(usize, AgentState)]) -> Ev {
    let agents = pool_agents(present);
    let (code, stdout, stderr): (i32, String, &str) = match (cmd, outcome) {
        (_, Outcome::Failed) => (1, String::new(), "x"),
        (_, Outcome::TimedOut) => (124, String::new(), ""),
        (Cmd::ListPanes { session, .. }, Outcome::Ok) => (0, panes_json(session, &agents), ""),
        (Cmd::DumpScreen { session, pane_id, .. }, Outcome::Ok) => {
            let found = agents.iter().find(|a| a.zellij_session == *session && a.pane_id == *pane_id);
            (0, screen_for(found.map_or(AgentState::Unknown, |a| a.state)).to_string(), "")
        }
        (other, _) => panic!("{other:?}"),
    };
    command_result(cmd, Some(code), stdout.as_bytes(), stderr.as_bytes())
}

/// 問いの対象。
fn target_of(cmd: &Cmd) -> Target {
    match cmd {
        Cmd::ListPanes { session, .. } => (session.clone(), None),
        Cmd::DumpScreen { session, pane_id, .. } => (session.clone(), Some(*pane_id)),
        other => panic!("{other:?}"),
    }
}

/// 効果が出した問いを、生きている問い（出した時刻 `at`）と出した問いの記録に加える。
fn record(sut_alive: &mut Vec<(Cmd, u64)>, sut_asked: &mut Vec<Cmd>, effects: &[Fx], at: u64) {
    for fx in effects {
        if let Effect::Run(cmd @ (Cmd::ListPanes { .. } | Cmd::DumpScreen { .. })) = fx {
            sut_asked.push(cmd.clone());
            sut_alive.push((cmd.clone(), at));
        }
    }
}

fn effect_of<T>(effects: &[Fx], pick: impl Fn(&Fx) -> Option<T>) -> Option<T> {
    effects.iter().find_map(pick)
}

impl StateMachineTest for Sut {
    type SystemUnderTest = Sut;
    type Reference = Model;

    fn init_test(ref_state: &Model) -> Sut {
        let mut view = sidebar();
        // クリックの行は直近の描画で決まるので、最初に 1 度描いておく
        let last_screen = drawn(&mut view);
        view.take_dirty();
        Sut { view, model: ref_state.clone(), last_screen, asked: Vec::new(), alive: Vec::new() }
    }

    fn apply(mut sut: Sut, _: &Model, step: Step) -> Sut {
        let now = sut.model.now;
        let line_clock = (sut.model.clicks + 1) * 1000;
        let expect = sut.model.step(&step);
        let after = sut.model.now;
        let mut recorded = false;
        let view = &mut sut.view;
        let effects = match &step {
            Step::Listed(items) => {
                clock(view, now);
                let effects = listed_pending(view, &pool_agents(items));
                sut.alive.clear();
                effects
            }
            Step::AnswerOne(index, outcome, present) => {
                let outstanding = view.outstanding_asks();
                let cmd = outstanding[index % outstanding.len()].clone();
                sut.alive.retain(|(alive, _)| *alive != cmd);
                run(view, now, reply(&cmd, *outcome, present))
            }
            // 前の世代の問いに答える（なければ、世代 0。始まる世代は 1 から）。今の問い合わせにも、一覧にも、何も起きない
            Step::StaleAnswer => {
                let current = view.outstanding_asks().first().map(|cmd| match cmd {
                    Cmd::ListPanes { generation, .. } | Cmd::DumpScreen { generation, .. } => *generation,
                    _ => 0,
                });
                let older = sut.asked.iter().find(|cmd| match cmd {
                    Cmd::ListPanes { generation, .. } | Cmd::DumpScreen { generation, .. } => Some(*generation) != current,
                    _ => false,
                });
                let cmd = older.cloned().unwrap_or(Cmd::ListPanes { session: "main".into(), generation: 0 });
                let effects = run(view, now, reply(&cmd, Outcome::Ok, &[(0, AgentState::Idle), (3, AgentState::Working)]));
                assert!(effects.is_empty(), "a late answer of an old generation changes nothing: {effects:?}");
                effects
            }
            Step::ListFailed => {
                clock(view, now);
                let effects = timed_out_all_pending(view);
                sut.alive.clear();
                effects
            }
            Step::Press(Pick::Down) => run(view, now, Event::Key(Key::Down)),
            Step::Press(Pick::Up) => run(view, now, Event::Key(Key::Up)),
            Step::Press(Pick::Enter) => run(view, now, Event::Key(Key::Enter)),
            Step::Press(Pick::Esc) => run(view, now, Event::Key(Key::Esc)),
            Step::ClickLine(line) => run(view, now, left_click(*line, line_clock)),
            Step::Hover(line) => run(view, now, Event::Mouse(Mouse::Hover { line: *line })),
            Step::Scroll(true) => run(view, now, Event::Mouse(Mouse::ScrollDown)),
            Step::Scroll(false) => run(view, now, Event::Mouse(Mouse::ScrollUp)),
            Step::Timer => run(view, now, Event::Timer),
            // 生きている問いは、出してから 6 秒で `timeout` に打ち切られ、時間切れの答えが届く。打ち切られる時刻ごとに時計を進めて届ける
            Step::Advance(ms) => {
                let until = now + ms;
                let mut all = Vec::new();
                while let Some(due) = sut.alive.iter().map(|(_, at)| at + QUERY_LIFE_MS).filter(|due| *due <= until).min() {
                    let at = sut.alive.iter().position(|(_, at)| at + QUERY_LIFE_MS == due).expect("a question is due");
                    let (cmd, _) = sut.alive.remove(at);
                    let effects = run(view, due, reply(&cmd, Outcome::TimedOut, &[]));
                    record(&mut sut.alive, &mut sut.asked, &effects, due);
                    all.extend(effects);
                }
                clock(view, until);
                recorded = true;
                all
            }
            Step::Activate(on) => {
                clock(view, now);
                arrange_with_bar(view, if *on { 1 } else { 2 })
            }
            Step::Watched(watched) => run(view, now, watched_event(*watched)),
            Step::Focus => run(view, now, Event::Sidebar(SidebarCmd::Focus)),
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
        };
        assert_eq!(after, now + if let Step::Advance(ms) = step { ms } else { 0 });
        for fx in &effects {
            if let Effect::OpenPopup { line, height, .. } = fx {
                // サイドバーのペインは 2 行目（y = 1）から ROWS 行。メニューの下端はそこからはみ出さない（ペインより高いときは画面の先頭）
                assert!(*line + *height <= 1 + ROWS || *line == 0, "the menu at line {line} (height {height}) is out of the pane");
            }
        }
        assert_eq!(asked_targets(&effects), expect.asks, "the questions asked after {step:?}");
        if !recorded {
            record(&mut sut.alive, &mut sut.asked, &effects, now);
        }
        // 生きている問い（出して、まだ答えが届いていないもの）は、どの対象についても 1 本まで（前の世代の問いも数える）
        let mut alive_targets = BTreeSet::new();
        for (cmd, _) in &sut.alive {
            assert!(alive_targets.insert(target_of(cmd)), "a question is alive twice for one target after {step:?}: {:?}", sut.alive);
        }
        // 出ている問いは、どの対象についても 1 本までで、同じ世代のもの
        let outstanding = sut.view.outstanding_asks();
        let targets: BTreeSet<Target> = outstanding.iter().map(target_of).collect();
        assert_eq!(targets.len(), outstanding.len(), "a question out twice for one target after {step:?}: {outstanding:?}");
        let generations: BTreeSet<u64> = outstanding
            .iter()
            .map(|cmd| match cmd {
                Cmd::ListPanes { generation, .. } | Cmd::DumpScreen { generation, .. } => *generation,
                _ => 0,
            })
            .collect();
        assert!(generations.len() <= 1, "questions of two generations are out after {step:?}: {outstanding:?}");
        if !matches!(step, Step::CloseSelected) {
            assert_eq!(
                effect_of(&effects, |fx| match fx {
                    Effect::FocusPane { pane_id } => Some(*pane_id),
                    _ => None,
                }),
                expect.focus_pane
            );
        }
        if matches!(step, Step::Hover(_) | Step::Scroll(_)) || (matches!(step, Step::Press(Pick::Esc)) && expect.focus_pane.is_none()) {
            assert!(!effects.iter().any(|fx| !matches!(fx, Effect::Ext(_))), "{step:?} changes only the selection: {effects:?}");
        }
        // Zellij と同じく、操作のたびに描き直した画面を見る
        let dirty = sut.view.take_dirty();
        let shown = screen(&mut sut.view, ROWS, 40);
        // 反転（選択）は ANSI だけの違いなので、色を含む描画で比べる
        let drawn = drawn(&mut sut.view);
        assert!(dirty || drawn == sut.last_screen, "the screen changed after {step:?} but the view did not ask to be redrawn");
        sut.last_screen = drawn;
        assert_eq!(shown.lines[SEPARATOR], "─".repeat(40), "the line between the areas");
        // 1 段目が全部失敗した周期のあとは、一覧の領域の先頭にそのヒント（理由まで）がある（キーなどで消えるまで）
        match &sut.model.failed_hint {
            Some(text) => {
                assert!(shown.lines[LIST_TOP].contains(text.as_str()), "the hint of a failed round after {step:?}: {:?}", shown.lines)
            }
            None => assert!(
                !shown.lines[LIST_TOP].contains("zellij list-panes in "),
                "no hint of a failed round after {step:?}: {:?}",
                shown.lines
            ),
        }
        let top = LIST_TOP + usize::from(sut.model.hint);
        // 見えている本文の行（`first` から `room` 行）。Claude の 1 行目はペインの番号、2 行目はタイトル（ここでは `claude`）
        let first = sut.model.first_visible();
        let room = ROWS - top;
        let model = &sut.model;
        let wanted_lines: Vec<String> = (first..(first + room).min(model.body_lines()))
            .map(|line| {
                let agent = &model.agents[line / AGENT_ROWS];
                if line % AGENT_ROWS == 0 {
                    format!("proj{} \u{b7} tab{}", agent.pane_id, agent.tab_id)
                } else {
                    "claude".to_string()
                }
            })
            .collect();
        let body: Vec<String> = shown.lines[top..].iter().filter(|line| !line.is_empty()).map(|line| line.trim_start().chars().skip_while(|c| *c != 'p' && *c != 'c').collect()).collect();
        if !model.agents.is_empty() {
            assert_eq!(body, wanted_lines, "the agents ordered by tab and pane, two rows each, from where the selection stays in view: {:?}", shown.lines);
        }
        assert!(
            model.selected_position().is_none_or(|at| first <= at * AGENT_ROWS && at * AGENT_ROWS + AGENT_ROWS <= first + room),
            "both rows of the selected agent are in view"
        );
        // 帯が出るのは、フォーカスを借りているあいだだけ。木の行なら 1 行、Claude なら 2 行
        let wanted: Vec<usize> = match &model.selected {
            _ if !model.leased => Vec::new(),
            Some(Sel::Tree(i)) => vec![shown.line_of(TREE_KEYS[*i])],
            Some(Sel::Agent(_, pane)) if model.selected_exists() => {
                let line = shown.lines.iter().position(|line| line.contains(&format!("proj{pane} "))).expect("the selected agent is drawn");
                vec![line, line + 1]
            }
            _ => Vec::new(),
        };
        assert_eq!(shown.selected, wanted, "the band after {step:?}: {:?}", shown.lines);
        sut
    }
}

fn watched_event(watched_now: bool) -> Ev {
    watched(usize::from(watched_now))
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn the_agent_list_keeps_its_order_selection_and_polling_rules_whatever_the_user_and_zellij_do(sequential 1..40 => Sut);
}

/// この状態機械が前提にする、木の選べる行（3 つ、上から `TREE_KEYS`）と領域の分け方（木 8 行、線 1 行、一覧 5 行）が、実装の描画と合っていること。
#[test]
fn the_tree_in_front_has_the_selectable_rows_and_the_areas_the_model_assumes() {
    let mut view = sidebar();
    let shown = screen(&mut view, ROWS, 40);
    assert_eq!(shown.lines[..TREE_KEYS.len()], ["▌· t1", "· t2", "· t3"]);
    assert!(shown.lines[TREE_KEYS.len()..TREE_ROWS].iter().all(String::is_empty));
    assert_eq!(shown.lines[SEPARATOR], "─".repeat(40));
    assert_eq!(shown.line_of("(no agents)"), LIST_TOP);
    assert_eq!(shown.lines.len(), LIST_TOP + LIST_ROWS);
    // 借りたときの始まりは今のタブ（t1）の行。そこから上へ送って、先頭から数える
    crate::common::focus_top(&mut view);
    for (i, label) in TREE_KEYS.iter().enumerate() {
        if i > 0 {
            view.handle(press('j'));
        }
        let selected = screen(&mut view, ROWS, 40).selected_line().map(str::to_string);
        assert!(selected.is_some_and(|line| line.contains(label)), "row {i} is {label}");
    }
    view.handle(press('j'));
    let last = screen(&mut view, ROWS, 40).selected_line().map(str::to_string);
    assert!(last.is_some_and(|line| line.contains("t3")), "with no agents the selection stops at the last row of the tree");
}
