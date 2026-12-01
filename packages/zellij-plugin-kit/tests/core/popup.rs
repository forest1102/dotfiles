//! 浮動メニューの状態機械（List → Input / Checking → Done）を、ランダムな操作の列で確かめる。
//!
//! 操作: 矢印・j・k・Enter・Esc・Ctrl+C・文字・Backspace、行のクリック、入力のダイアログのボタン（save・clear・cancel）のクリック、問い合わせの答え（成功・失敗）。
//! 参照モデル: 段階（一覧・入力・待ち・終わり）、選択、項目の種類、入力中の文字を、実装を呼ばずに別に持つ。
//! ボタンは、描いた画面の中の文字（`↵ save` など）を探してその桁をクリックするので、桁の計算は参照モデルにも実装の表にも頼らない。
//! 不変条件: 結果は高々 1 回しか返らない／終わったあとは何も出ない／どの操作の後でも、
//! 描画は `popup_size` の枠にぴったり収まる／各操作で返るものが参照モデルの予想と一致する。
//! 入力の段階に問い合わせの答えは来ない（入力のダイアログは問い合わせの項目を持たない）ので、その組み合わせは前提で外す。

use proptest::prelude::*;
use proptest_state_machine::{prop_state_machine, ReferenceStateMachine, StateMachineTest};
use unicode_width::UnicodeWidthStr;
use zellij_plugin_kit::core::event::Key;
use zellij_plugin_kit::core::popup::{Expansion, Item, Kind, MenuSpec, Out, PopupState};
use zellij_plugin_kit::presentation::text::strip_ansi;
use zellij_plugin_kit::presentation::Draw;

#[derive(Debug, Clone, Copy, PartialEq)]
enum Sort {
    Run,
    Confirm,
    Cancel,
    Input,
    Query,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Btn {
    Save,
    Clear,
    Cancel,
}

#[derive(Debug, Clone, PartialEq)]
enum Phase {
    List,
    Input(String),
    Checking,
    Done,
}

#[derive(Debug, Clone)]
struct Model {
    dialog: bool,
    items: Vec<(&'static str, Sort)>,
    notes: usize,
    selected: usize,
    hint: bool,
    phase: Phase,
}

#[derive(Debug, Clone)]
enum Step {
    Key(Key),
    /// 左の枠（0 桁目）での行のクリック。一覧の項目の行なら項目を選ぶ。
    Click(usize),
    ClickButton(Btn),
    AnswerOk,
    AnswerErr,
}

/// 1 回の操作で返るはずのもの。
#[derive(Debug, Clone, PartialEq)]
enum Expect {
    Nothing,
    Close,
    Finish { item: String, text: Option<String> },
    Handover,
    Query,
    Resize,
}

fn spec_of(model: &Model, prefill: &str) -> MenuSpec {
    let kind = |sort| match sort {
        Sort::Run => Kind::Run,
        Sort::Confirm => Kind::Confirm,
        Sort::Cancel => Kind::Cancel,
        Sort::Input => Kind::Input { prefill: prefill.into() },
        Sort::Query => Kind::Query { token: "t".into() },
    };
    MenuSpec {
        target: "row".into(),
        title: "Title".into(),
        notes: Vec::new(),
        items: model.items.iter().map(|(id, sort)| Item::new(*id, format!("Item {id}"), kind(*sort))).collect(),
        dialog: model.dialog,
    }
}

impl Model {
    /// 次の操作で返るはずのもの。モデルも進める。
    fn step(&mut self, step: &Step) -> Expect {
        match (&mut self.phase, step) {
            (Phase::Done, _) => Expect::Nothing,
            (Phase::Checking, Step::Key(Key::Esc)) => self.close(),
            (Phase::Checking, Step::Key(_) | Step::Click(_)) => Expect::Nothing,
            (Phase::Input(text), Step::Key(key)) => match key {
                Key::Esc => self.close(),
                Key::Char(c) => {
                    text.push(*c);
                    Expect::Nothing
                }
                Key::Backspace => {
                    text.pop();
                    Expect::Nothing
                }
                Key::CtrlC => {
                    text.clear();
                    Expect::Nothing
                }
                Key::Enter if text.is_empty() => self.close(),
                Key::Enter => {
                    let text = std::mem::take(text);
                    self.phase = Phase::Done;
                    Expect::Finish { item: self.items[0].0.into(), text: Some(text) }
                }
                _ => Expect::Nothing,
            },
            (Phase::Input(_), Step::Click(_)) => Expect::Nothing,
            (Phase::Input(_), Step::ClickButton(button)) => {
                let key = match button {
                    Btn::Save => Key::Enter,
                    Btn::Clear => Key::CtrlC,
                    Btn::Cancel => Key::Esc,
                };
                self.step(&Step::Key(key))
            }
            (_, Step::ClickButton(_)) => Expect::Nothing,
            (Phase::Input(_), Step::AnswerOk | Step::AnswerErr) => unreachable!("excluded by the precondition"),
            (Phase::List | Phase::Checking, Step::AnswerOk) => {
                self.items = vec![("a", Sort::Run), ("b", Sort::Confirm)];
                self.notes = 1;
                self.selected = 0;
                self.phase = Phase::List;
                Expect::Resize
            }
            (Phase::List | Phase::Checking, Step::AnswerErr) => {
                self.hint = true;
                self.phase = Phase::List;
                Expect::Nothing
            }
            (Phase::List, Step::Key(key)) => match key {
                Key::Down | Key::Char('j') => {
                    self.selected = (self.selected + 1).min(self.items.len() - 1);
                    Expect::Nothing
                }
                Key::Up | Key::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    Expect::Nothing
                }
                Key::Esc => self.close(),
                Key::Enter => self.choose(),
                _ => Expect::Nothing,
            },
            (Phase::List, Step::Click(line)) => {
                // 1 行目は枠、2 行目は題名、そのあとにヒント・notes・項目が並ぶ
                let first = 2 + usize::from(self.hint) + self.notes;
                match line.checked_sub(first).filter(|i| *i < self.items.len()) {
                    Some(item) => {
                        self.selected = item;
                        self.choose()
                    }
                    None => Expect::Nothing,
                }
            }
        }
    }

    fn close(&mut self) -> Expect {
        self.phase = Phase::Done;
        Expect::Close
    }

    fn choose(&mut self) -> Expect {
        let (id, sort) = self.items[self.selected];
        match sort {
            Sort::Run => {
                self.phase = Phase::Done;
                Expect::Finish { item: id.into(), text: None }
            }
            Sort::Cancel => self.close(),
            Sort::Confirm | Sort::Input => {
                self.phase = Phase::Done;
                Expect::Handover
            }
            Sort::Query => {
                self.hint = false;
                self.phase = Phase::Checking;
                Expect::Query
            }
        }
    }
}

fn outcome(outs: &[Out]) -> Expect {
    match outs {
        [] => Expect::Nothing,
        [Out::Close] => Expect::Close,
        [Out::Query(_)] => Expect::Query,
        [Out::Resize { .. }] => Expect::Resize,
        [Out::Result(result), Out::Close] if result.next.is_some() => {
            assert!(result.item.is_empty(), "nothing to run before the next menu answers");
            Expect::Handover
        }
        [Out::Result(result), Out::Close] => Expect::Finish { item: result.item.clone(), text: result.text.clone() },
        other => panic!("unexpected outs: {other:?}"),
    }
}

impl ReferenceStateMachine for Model {
    type State = Model;
    type Transition = Step;

    fn init_state() -> BoxedStrategy<Model> {
        let list = Model {
            dialog: false,
            items: vec![
                ("go", Sort::Run),
                ("kill", Sort::Confirm),
                ("rename", Sort::Input),
                ("check", Sort::Query),
                ("stop", Sort::Cancel),
            ],
            notes: 0,
            selected: 0,
            hint: false,
            phase: Phase::List,
        };
        let dialog = Model { dialog: true, items: vec![("form", Sort::Input)], phase: Phase::Input("あbc".into()), ..list.clone() };
        prop_oneof![Just(list), Just(dialog)].boxed()
    }

    fn transitions(state: &Model) -> BoxedStrategy<Step> {
        let key = prop_oneof![
            Just(Key::Up),
            Just(Key::Down),
            Just(Key::Enter),
            Just(Key::Esc),
            Just(Key::Backspace),
            Just(Key::CtrlC),
            prop::sample::select(vec!['j', 'k', 'x', 'あ']).prop_map(Key::Char),
        ];
        let mut choices: Vec<(u32, BoxedStrategy<Step>)> = vec![
            (4, key.prop_map(Step::Key).boxed()),
            (2, (0usize..12).prop_map(Step::Click).boxed()),
            (1, Just(Step::AnswerOk).boxed()),
            (1, Just(Step::AnswerErr).boxed()),
        ];
        if state.dialog {
            let button = prop_oneof![Just(Btn::Save), Just(Btn::Clear), Just(Btn::Cancel)];
            choices.push((3, button.prop_map(Step::ClickButton).boxed()));
        }
        proptest::strategy::Union::new_weighted(choices).boxed()
    }

    fn apply(mut state: Model, step: &Step) -> Model {
        state.step(step);
        state
    }

    fn preconditions(state: &Model, step: &Step) -> bool {
        match step {
            Step::AnswerOk | Step::AnswerErr => !matches!(state.phase, Phase::Input(_)),
            Step::ClickButton(_) => state.dialog,
            _ => true,
        }
    }
}

struct Popup {
    state: PopupState,
    /// 操作ごとに予想を得るため、実装の側でも参照モデルを進める。
    model: Model,
    results: usize,
}

impl StateMachineTest for Popup {
    type SystemUnderTest = Popup;
    type Reference = Model;

    fn init_test(ref_state: &Model) -> Popup {
        let prefill = if ref_state.dialog { "あbc" } else { "" };
        let state = PopupState::new(spec_of(ref_state, prefill));
        Popup { state, model: ref_state.clone(), results: 0 }
    }

    fn apply(mut sut: Popup, _: &Model, step: Step) -> Popup {
        let expected = sut.model.step(&step);
        let outs = match &step {
            Step::Key(key) => sut.state.key(*key),
            Step::Click(line) => sut.state.click(*line, 0),
            Step::ClickButton(button) => {
                // 描いた画面から、ボタンの文字のある行と桁を探してクリックする
                let (width, height) = sut.state.spec.popup_size();
                let label = match button {
                    Btn::Save => "↵ save",
                    Btn::Clear => "^c clear",
                    Btn::Cancel => "esc cancel",
                };
                let screen: Vec<String> = sut.state.draw(height, width).iter().map(|line| strip_ansi(line)).collect();
                let (line, text) = screen.iter().enumerate().find(|(_, text)| text.contains(label)).expect("the button is drawn");
                let col = text[..text.find(label).unwrap()].width();
                sut.state.click(line, col)
            }
            Step::AnswerOk => sut.state.expanded(Ok(Expansion {
                notes: vec!["note".into()],
                items: vec![Item::new("a", "Item a", Kind::Run), Item::new("b", "Item b", Kind::Confirm)],
            })),
            Step::AnswerErr => sut.state.expanded(Err("boom".into())),
        };
        assert_eq!(outcome(&outs), expected, "after {step:?}");
        sut.results += outs.iter().filter(|out| matches!(out, Out::Result(_))).count();
        // どの操作のあとも、描画は popup_size の枠にぴったり収まる
        let (width, height) = sut.state.spec.popup_size();
        let lines = sut.state.draw(height, width);
        assert_eq!(lines.len(), height, "the frame has the height it asked for");
        assert!(lines.iter().all(|line| strip_ansi(line).width() == width), "{lines:?}");
        sut
    }

    // 終わったあとの沈黙は、各操作の予想（Nothing）が確かめている
    fn check_invariants(sut: &Popup, _: &Model) {
        assert!(sut.results <= 1, "a menu answers at most once, not {} times", sut.results);
    }
}

prop_state_machine! {
    #![proptest_config(ProptestConfig { failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn a_menu_answers_at_most_once_and_says_nothing_after_it_is_done(sequential 1..30 => Popup);
}
