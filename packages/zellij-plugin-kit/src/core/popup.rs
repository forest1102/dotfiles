use anodized::spec;
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use unicode_width::UnicodeWidthStr;

use super::event::{Effect, Key};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    Run,
    Confirm,
    Cancel,
    Input { prefill: String },
    Query { token: String },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    pub id: String,
    pub label: String,
    pub kind: Kind,
}

impl Item {
    pub fn new(id: impl Into<String>, label: impl Into<String>, kind: Kind) -> Self {
        Item { id: id.into(), label: label.into(), kind }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuSpec {
    pub target: String,
    pub title: String,
    pub notes: Vec<String>,
    pub items: Vec<Item>,
    /// 入力だけのダイアログ（項目は `Kind::Input` の 1 つ）。最初から入力欄が開く。右クリックのメニューは項目が 1 つでも一覧から始まる。
    #[serde(default)]
    pub dialog: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MenuResult {
    pub target: String,
    pub item: String,
    pub text: Option<String>,
    /// 続きがある項目（確認、入力）なら、次に開く浮動メニュー。呼び出し元はまだ実行せず、これを開く。
    #[serde(default)]
    pub next: Option<MenuSpec>,
}

const INPUT_ROOM: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Button {
    Save,
    Clear,
    Cancel,
}

pub const BUTTONS: [(Button, &str); 3] = [(Button::Save, " ↵ save "), (Button::Clear, " ^c clear "), (Button::Cancel, " esc cancel ")];

pub const BUTTON_GAP: usize = 2;

pub fn buttons_width() -> usize {
    BUTTONS.iter().map(|(_, label)| label.width()).sum::<usize>() + BUTTON_GAP * (BUTTONS.len() - 1)
}

const DIALOG_MARGIN: usize = 4;

fn dialog_height(notes: usize) -> usize {
    notes.max(1) + 6
}

impl MenuSpec {
    #[spec(
        ensures: |ref size| [
            (32..=62).contains(&size.0),
            self.dialog || self.items.iter().all(|item| item.label.width() < size.0 - 2 || size.0 == 62),
            !self.dialog
                || (size.0 >= buttons_width() + DIALOG_MARGIN + 2
                    && (size.0 == 62 || self.items.iter().all(|item| match &item.kind {
                        Kind::Input { prefill } => prefill.width() + 1 + INPUT_ROOM + DIALOG_MARGIN + 2 <= size.0,
                        _ => true,
                    }))),
            size.1 == if self.dialog { dialog_height(self.notes.len()) } else { self.notes.len() + self.items.len() + 4 },
        ],
    )]
    pub fn popup_size(&self) -> (usize, usize) {
        let notes = self.notes.iter().map(|n| n.width());
        if self.dialog {
            let typed = self
                .items
                .iter()
                .map(|i| match &i.kind {
                    Kind::Input { prefill } => prefill.width() + 1 + INPUT_ROOM,
                    _ => 0,
                })
                .max()
                .unwrap_or(0);
            let widest = notes.chain([buttons_width(), typed, self.items.first().map_or(0, |i| i.label.width())]).max().unwrap_or(0);
            return ((widest + DIALOG_MARGIN).min(60) + 2, dialog_height(self.notes.len()));
        }
        let widest = self.items.iter().map(|i| i.label.width() + 1).chain(notes).chain([self.title.width()]).max().unwrap_or(0);
        let width = (widest + 6).clamp(30, 60);
        (width + 2, 1 + self.notes.len() + self.items.len() + 1 + 2)
    }
}

pub struct Expansion {
    pub notes: Vec<String>,
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Out {
    Result(MenuResult),
    Query(String),
    Resize { width: usize, height: usize },
    Close,
}

pub(crate) enum Stage {
    List,
    Input(String),
    Checking,
    /// 結果を返したあと。二重の実行や二重の確認メニューを防ぐため、何も受け付けない。
    Done,
}

/// 枠の内側の 1 行が何か。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupRow {
    Title,
    Hint,
    Note(usize),
    Item(usize),
    /// 問い合わせの答え待ち。
    Prompt,
    Blank,
    Input,
    Buttons,
}

pub struct PopupState {
    pub spec: MenuSpec,
    pub(crate) selected: usize,
    pub(crate) stage: Stage,
    pub(crate) hint: Option<String>,
}

impl PopupState {
    pub fn new(spec: MenuSpec) -> Self {
        let stage = match spec.items.as_slice() {
            [Item { kind: Kind::Input { prefill }, .. }] if spec.dialog => Stage::Input(prefill.clone()),
            _ => Stage::List,
        };
        PopupState { spec, selected: 0, stage, hint: None }
    }

    fn close(&mut self) -> Vec<Out> {
        self.stage = Stage::Done;
        vec![Out::Close]
    }

    fn finish(&mut self, text: Option<String>) -> Vec<Out> {
        self.stage = Stage::Done;
        let item = self.spec.items.get(self.selected).map(|i| i.id.clone()).unwrap_or_default();
        vec![Out::Result(MenuResult { target: self.spec.target.clone(), item, text, next: None }), Out::Close]
    }

    /// 続きの浮動メニューを呼び出し元に渡して閉じる。呼び出し元が `next` を見なくても実行しないよう、項目は空にする。
    fn hand_over(&mut self, next: MenuSpec) -> Vec<Out> {
        self.stage = Stage::Done;
        let result = MenuResult { target: self.spec.target.clone(), item: String::new(), text: None, next: Some(next) };
        vec![Out::Result(result), Out::Close]
    }

    fn choose(&mut self) -> Vec<Out> {
        let Some(item) = self.spec.items.get(self.selected) else { return Vec::new() };
        match &item.kind {
            Kind::Run => self.finish(None),
            Kind::Cancel => self.close(),
            Kind::Confirm => {
                // 既定（先頭）は Cancel
                let next = MenuSpec {
                    target: self.spec.target.clone(),
                    title: format!("{} {}?", item.label, self.spec.title),
                    notes: self.spec.notes.clone(),
                    items: vec![Item::new("", "Cancel", Kind::Cancel), Item::new(item.id.clone(), item.label.clone(), Kind::Run)],
                    dialog: false,
                };
                self.hand_over(next)
            }
            Kind::Input { prefill } => {
                let next = MenuSpec {
                    target: self.spec.target.clone(),
                    title: item.label.clone(),
                    notes: Vec::new(),
                    items: vec![Item::new(item.id.clone(), item.label.clone(), Kind::Input { prefill: prefill.clone() })],
                    dialog: true,
                };
                self.hand_over(next)
            }
            Kind::Query { token } => {
                let token = token.clone();
                self.hint = None;
                self.stage = Stage::Checking;
                vec![Out::Query(token)]
            }
        }
    }

    #[spec(ensures: |ref outs| answers_at_most_once(outs, &self.spec.target))]
    pub fn key(&mut self, key: Key) -> Vec<Out> {
        match &mut self.stage {
            Stage::Done => Vec::new(),
            Stage::Checking if matches!(key, Key::Esc) => self.close(),
            Stage::Checking => Vec::new(),
            Stage::Input(text) => match key {
                Key::Esc => self.close(),
                Key::Char(c) => {
                    text.push(c);
                    Vec::new()
                }
                Key::Backspace => {
                    text.pop();
                    Vec::new()
                }
                Key::CtrlC => {
                    text.clear();
                    Vec::new()
                }
                Key::Enter if text.is_empty() => self.close(),
                Key::Enter => {
                    let text = std::mem::take(text);
                    self.finish(Some(text))
                }
                _ => Vec::new(),
            },
            Stage::List => match key {
                Key::Esc => self.close(),
                Key::Down | Key::Char('j') => {
                    self.selected = (self.selected + 1).min(self.spec.items.len().saturating_sub(1));
                    Vec::new()
                }
                Key::Up | Key::Char('k') => {
                    self.selected = self.selected.saturating_sub(1);
                    Vec::new()
                }
                Key::Enter => self.choose(),
                _ => Vec::new(),
            },
        }
    }

    /// 枠の内側に上から並ぶ行。クリックの当たり判定と描画が、同じ並びを使う。
    pub fn rows(&self) -> Vec<PopupRow> {
        let notes = (0..self.spec.notes.len()).map(PopupRow::Note);
        if self.spec.dialog {
            let mut rows = vec![PopupRow::Title];
            rows.extend(notes);
            if self.spec.notes.is_empty() {
                rows.push(PopupRow::Blank);
            }
            rows.extend([PopupRow::Input, PopupRow::Blank, PopupRow::Buttons]);
            return rows;
        }
        let mut rows = vec![PopupRow::Title];
        rows.extend(self.hint.is_some().then_some(PopupRow::Hint));
        rows.extend(notes);
        rows.extend((0..self.spec.items.len()).map(PopupRow::Item));
        rows.extend(matches!(self.stage, Stage::Checking).then_some(PopupRow::Prompt));
        rows
    }

    /// ボタンの桁の範囲（左の枠が 0 桁目）。ボタンの行は中央に寄せる。
    pub fn button_ranges(&self) -> Vec<(Button, std::ops::Range<usize>)> {
        let inner = self.spec.popup_size().0 - 2;
        let mut at = 1 + inner.saturating_sub(buttons_width()) / 2;
        let mut ranges = Vec::new();
        for (i, (button, label)) in BUTTONS.iter().enumerate() {
            if i > 0 {
                at += BUTTON_GAP;
            }
            ranges.push((*button, at..at + label.width()));
            at += label.width();
        }
        ranges
    }

    #[spec(ensures: |ref outs| answers_at_most_once(outs, &self.spec.target))]
    pub fn click(&mut self, line: usize, col: usize) -> Vec<Out> {
        // 1 行目は枠
        let Some(row) = line.checked_sub(1).and_then(|at| self.rows().get(at).copied()) else { return Vec::new() };
        match row {
            PopupRow::Buttons => {
                let button = self.button_ranges().into_iter().find(|(_, cols)| cols.contains(&col)).map(|(button, _)| button);
                match button {
                    Some(Button::Save) => self.key(Key::Enter),
                    Some(Button::Clear) => self.key(Key::CtrlC),
                    Some(Button::Cancel) => self.key(Key::Esc),
                    None => Vec::new(),
                }
            }
            PopupRow::Item(item) if matches!(self.stage, Stage::List) => {
                self.selected = item;
                self.choose()
            }
            _ => Vec::new(),
        }
    }

    pub fn expanded(&mut self, result: Result<Expansion, String>) -> Vec<Out> {
        if matches!(self.stage, Stage::Done) {
            return Vec::new();
        }
        self.stage = Stage::List;
        match result {
            Ok(expansion) => {
                self.spec.notes = expansion.notes;
                self.spec.items = expansion.items;
                self.selected = 0;
                let (width, height) = self.spec.popup_size();
                vec![Out::Resize { width, height }]
            }
            Err(error) => {
                self.hint = Some(error);
                Vec::new()
            }
        }
    }
}

pub fn popup_config(config: &BTreeMap<String, String>) -> Option<(MenuSpec, u32)> {
    let spec = serde_json::from_str(config.get("menu")?).ok()?;
    Some((spec, config.get("origin")?.parse().ok()?))
}

/// 選んだ結果は 1 回だけ返り、返すときは必ず閉じる。続きのメニューがあるときは、まだ実行する項目を持たない。
fn answers_at_most_once(outs: &[Out], target: &str) -> bool {
    let results: Vec<&MenuResult> = outs
        .iter()
        .filter_map(|out| match out {
            Out::Result(result) => Some(result),
            _ => None,
        })
        .collect();
    results.len() <= 1
        && (results.is_empty() || outs.contains(&Out::Close))
        && results.iter().all(|r| r.target == target && (r.next.is_none() || r.item.is_empty()))
}

pub fn effects<C, O>(origin: u32, outs: Vec<Out>, mut query: impl FnMut(&str) -> Option<Effect<C, O>>) -> Vec<Effect<C, O>> {
    outs.into_iter()
        .filter_map(|out| match out {
            Out::Result(result) => Some(Effect::MenuResult { origin, result }),
            Out::Query(token) => query(&token),
            Out::Resize { width, height } => Some(Effect::SetPopupSize { width, height }),
            Out::Close => Some(Effect::ClosePopup),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::menu;

    fn choose(popup: &mut PopupState, label: &str) -> Vec<Out> {
        let index = popup.spec.items.iter().position(|i| i.label == label).expect("label");
        for _ in 0..index {
            popup.key(Key::Down);
        }
        popup.key(Key::Enter)
    }

    fn result(out: &[Out]) -> Option<&MenuResult> {
        out.iter().find_map(|o| match o {
            Out::Result(r) => Some(r),
            _ => None,
        })
    }

    #[test]
    fn a_plain_item_returns_its_id_and_closes() {
        let mut popup = PopupState::new(menu());
        let out = choose(&mut popup, "Go");
        assert_eq!(result(&out).map(|r| (r.item.as_str(), r.target.as_str(), r.next.is_none())), Some(("go", "row", true)));
        assert!(out.contains(&Out::Close));
    }

    #[test]
    fn the_selection_moves_with_arrows_and_j_k_and_stops_at_the_ends() {
        let mut popup = PopupState::new(menu());
        for key in [Key::Up, Key::Char('j'), Key::Char('j'), Key::Down, Key::Down, Key::Down, Key::Char('k')] {
            popup.key(key);
        }
        assert_eq!(result(&popup.key(Key::Enter)).and_then(|r| r.next.as_ref()).map(|n| n.title.as_str()), Some("Rename"));
        let mut other_keys = PopupState::new(menu());
        assert!(other_keys.key(Key::Char('x')).is_empty() && other_keys.key(Key::Backspace).is_empty());
        assert_eq!(other_keys.key(Key::Esc), [Out::Close], "Esc closes without a result");
    }

    #[test]
    fn a_destructive_item_hands_back_a_confirmation_menu_that_defaults_to_cancel() {
        let mut popup = PopupState::new(menu());
        let out = choose(&mut popup, "Kill it");
        assert!(out.contains(&Out::Close));
        let confirm = result(&out).and_then(|r| r.next.clone()).expect("a confirmation menu");
        assert_eq!(confirm.target, "row");
        assert_eq!(result(&out).map(|r| r.item.as_str()), Some(""), "nothing to run until confirmed");
        assert_eq!(confirm.items.iter().map(|i| i.label.as_str()).collect::<Vec<_>>(), ["Cancel", "Kill it"]);

        assert_eq!(PopupState::new(confirm.clone()).key(Key::Enter), [Out::Close], "Enter is Cancel");
        assert_eq!(PopupState::new(confirm.clone()).key(Key::Esc), [Out::Close]);
        let done = choose(&mut PopupState::new(confirm), "Kill it");
        assert_eq!(result(&done).map(|r| (r.item.as_str(), r.next.is_none())), Some(("kill", true)));
    }

    #[test]
    fn a_name_is_asked_in_its_own_menu_and_returned_with_the_result() {
        let mut popup = PopupState::new(menu());
        let out = choose(&mut popup, "Rename");
        assert!(out.contains(&Out::Close));
        let asked = result(&out).expect("a result that hands over the input menu");
        assert_eq!(asked.item, "", "nothing to run until a name is given");
        let input = asked.next.clone().expect("an input menu");
        assert!(input.dialog);
        assert_eq!(input.items, [Item::new("rename", "Rename", Kind::Input { prefill: "old".into() })]);

        assert_eq!(PopupState::new(input.clone()).key(Key::Esc), [Out::Close], "Esc closes without a result");
        let mut typing = PopupState::new(input);
        for _ in 0..3 {
            typing.key(Key::Backspace);
        }
        for c in ['j', 'm'] {
            typing.key(Key::Char(c));
        }
        let done = typing.key(Key::Enter);
        assert_eq!(result(&done).map(|r| (r.item.as_str(), r.text.as_deref())), Some(("rename", Some("jm"))));
    }

    #[test]
    fn an_empty_name_closes_without_a_result_and_the_prefill_is_returned_as_it_is() {
        let input = MenuSpec { dialog: true, items: vec![Item::new("r", "Rename", Kind::Input { prefill: "old".into() })], ..menu() };
        let mut cleared = PopupState::new(input.clone());
        for _ in 0..3 {
            cleared.key(Key::Backspace);
        }
        assert_eq!(cleared.key(Key::Enter), [Out::Close]);
        assert_eq!(result(&PopupState::new(input).key(Key::Enter)).and_then(|r| r.text.as_deref()), Some("old"));
    }

    #[test]
    fn a_menu_with_one_input_item_starts_as_a_list_and_a_dialog_starts_in_the_input() {
        let mut spec = menu();
        spec.items = vec![Item::new("new", "New group", Kind::Input { prefill: String::new() })];
        let handed = PopupState::new(spec.clone()).key(Key::Enter);
        assert_eq!(result(&handed).and_then(|r| r.next.as_ref().map(|n| n.dialog)), Some(true), "Enter opens the input dialog");
        spec.dialog = true;
        let mut popup = PopupState::new(spec);
        for c in "dev".chars() {
            popup.key(Key::Char(c));
        }
        let outs = popup.key(Key::Enter);
        assert_eq!(outs[0], Out::Result(MenuResult { target: "row".into(), item: "new".into(), text: Some("dev".into()), next: None }));
    }

    #[test]
    fn a_query_waits_for_its_answer_then_rebuilds_the_choices() {
        let mut popup = PopupState::new(menu());
        assert_eq!(choose(&mut popup, "Check..."), [Out::Query("t".into())]);
        assert!(popup.key(Key::Enter).is_empty() && popup.key(Key::Down).is_empty(), "keys wait for the answer");
        let out = popup.expanded(Ok(Expansion { notes: vec!["note".into()], items: vec![Item::new("a", "A", Kind::Run)] }));
        assert_eq!(out, [Out::Resize { width: 32, height: 6 }]);
        assert_eq!(result(&popup.key(Key::Enter)).map(|r| r.item.as_str()), Some("a"), "the new first item is selected");
    }

    #[test]
    fn a_failed_query_leaves_the_menu_usable() {
        let mut failed = PopupState::new(menu());
        choose(&mut failed, "Check...");
        assert!(failed.expanded(Err("boom".into())).is_empty());
        assert_eq!(failed.key(Key::Enter), [Out::Query("t".into())], "Enter tries the query again");
        let mut escaped = PopupState::new(menu());
        choose(&mut escaped, "Check...");
        assert_eq!(escaped.key(Key::Esc), [Out::Close], "Esc closes while waiting");
    }

    #[test]
    fn clicks_pick_items_and_other_lines_do_nothing() {
        let mut popup = PopupState::new(menu());
        assert_eq!(result(&popup.click(2, 5)).map(|r| r.item.as_str()), Some("go"));
        let mut second = PopupState::new(menu());
        assert!(result(&second.click(3, 5)).is_some_and(|r| r.next.is_some()), "the second item asks for a confirmation");
        for line in [0, 1, 9] {
            let mut popup = PopupState::new(menu());
            assert!(popup.click(line, 5).is_empty(), "the frame, the title and the outside are not items");
        }
        let mut typing = PopupState::new(MenuSpec {
            items: vec![Item::new("r", "Rename", Kind::Input { prefill: "old".into() })],
            dialog: true,
            ..menu()
        });
        for line in 0..7 {
            assert!(typing.click(line, 0).is_empty(), "the frame is not a button");
        }
        assert!(result(&typing.key(Key::Enter)).is_some_and(|r| r.text.as_deref() == Some("old")), "typed text survives clicks");
    }

    #[test]
    fn the_popup_is_as_wide_as_its_longest_text_within_limits_and_only_a_dialog_makes_room_for_typing() {
        let size = |label: &str| MenuSpec { items: vec![Item::new("a", label, Kind::Run)], ..menu() }.popup_size();
        assert_eq!(size("x"), (32, 5), "short text gets the minimum width");
        assert_eq!(size(&"x".repeat(40)).0, 49);
        assert_eq!(size(&"x".repeat(100)).0, 62, "long text is capped");
        assert_eq!(size("日本語日本語日本語日本語日本語日本語").0, 45, "full-width characters take two columns");
        let notes = MenuSpec { notes: vec!["a".into(), "b".into()], ..menu() };
        assert_eq!(notes.popup_size().1, menu().popup_size().1 + 2);

        let dialog = MenuSpec {
            dialog: true,
            items: vec![Item::new("b", "Branch name", Kind::Input { prefill: "feat/agent-launcher".into() })],
            ..menu()
        };
        assert_eq!(dialog.popup_size(), (42, 7));
        let narrow = MenuSpec { items: vec![Item::new("b", "Name", Kind::Input { prefill: String::new() })], ..dialog.clone() };
        assert_eq!(narrow.popup_size().0, 40, "the three buttons (34 columns) always fit, with the margin and the frame");
        let noted = MenuSpec { notes: vec!["from a".into(), "from b".into()], ..dialog };
        assert_eq!(noted.popup_size().1, 8, "notes take the place of the blank line and then add rows");

        let mut with_input = menu();
        with_input.items[2].kind = Kind::Input { prefill: "a-long-name-to-start-from".into() };
        let mut without = with_input.clone();
        without.items[2].kind = Kind::Run;
        assert_eq!(with_input.popup_size(), without.popup_size(), "a list does not");
        with_input.items = vec![with_input.items.swap_remove(2)];
        without.items = vec![Item::new("r", "Rename", Kind::Run)];
        with_input.dialog = true;
        assert!(with_input.popup_size().0 > without.popup_size().0, "a dialog does");
    }

    fn dialog() -> PopupState {
        let spec =
            MenuSpec { dialog: true, items: vec![Item::new("rename", "Rename tab", Kind::Input { prefill: "old".into() })], ..menu() };
        PopupState::new(spec)
    }

    #[test]
    fn ctrl_c_empties_the_input_in_a_dialog_and_does_nothing_in_a_list() {
        let mut popup = dialog();
        assert!(popup.key(Key::CtrlC).is_empty());
        assert_eq!(popup.key(Key::Enter), [Out::Close], "the input is empty now");
        let mut list = PopupState::new(menu());
        assert!(list.key(Key::CtrlC).is_empty());
        assert!(result(&list.key(Key::Enter)).is_some(), "the list still works");
    }
}
