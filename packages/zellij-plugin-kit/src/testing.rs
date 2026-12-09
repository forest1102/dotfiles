//! 各プラグインの仕様テストで共通に使う部品（`testing` feature か、この crate のテストでだけ有効）。
//! 画面の配置、操作、描画された画面、メニューの選択を、利用者の言葉で書けるようにする。

use std::collections::BTreeMap;

use crate::core::event::{Effect, Event, Key, Mouse};
use crate::core::layout::{PaneRef, TabRef};
use crate::core::popup::{Item, Kind, MenuResult, MenuSpec, Out, PopupState};
use crate::core::role::Role;
use crate::infrastructure::host::PluginDef;
use crate::infrastructure::{plan, translate, Call};
use crate::presentation::palette::{self, Rgb};
use crate::presentation::text::{display_width, strip_ansi};
use crate::presentation::Draw;

pub fn tab(position: usize, tab_id: u64, name: &str, active: bool) -> TabRef {
    TabRef { position, tab_id, name: name.into(), active }
}

pub fn tabs(active: u64) -> Vec<TabRef> {
    (1..=3).map(|id| tab(id as usize - 1, id, &format!("t{id}"), id == active)).collect()
}

pub fn terminal(id: u32, x: usize, y: usize, focused: bool) -> PaneRef {
    PaneRef { id, is_focused: focused, x, y, ..PaneRef::default() }
}

pub fn plugin(id: u32, url: &str) -> PaneRef {
    PaneRef { id, is_plugin: true, plugin_url: Some(url.into()), ..PaneRef::default() }
}

pub fn panes(list: Vec<(usize, Vec<PaneRef>)>) -> BTreeMap<usize, Vec<PaneRef>> {
    list.into_iter().collect()
}

pub fn place<C, I, O>(
    role: &mut impl Role<C, I, O>,
    session: &str,
    own_id: u32,
    tabs: Vec<TabRef>,
    panes: BTreeMap<usize, Vec<PaneRef>>,
) -> Vec<Effect<C, O>> {
    role.layout_mut().own_id = Some(own_id);
    let mut effects = role.handle(Event::Mode { session: Some(session.into()), keymap: Default::default() });
    effects.extend(role.handle(Event::Tabs(tabs)));
    effects.extend(role.handle(Event::Panes(panes)));
    effects
}

pub fn press<C, I>(key: char) -> Event<C, I> {
    Event::Key(Key::Char(key))
}

/// `keys` を順に押して、出た効果を並べて返す。1 文字の操作を作る `press` と違い、役に押させる。
pub fn press_keys<C, I, O>(role: &mut impl Role<C, I, O>, keys: &[Key]) -> Vec<Effect<C, O>> {
    keys.iter().flat_map(|key| role.handle(Event::Key(*key))).collect()
}

/// 効果の中のメニューの結果。結果は、メニューを開いたペイン（`origin`）に返ること。
pub fn result_of<C: std::fmt::Debug, O: std::fmt::Debug>(effects: &[Effect<C, O>], origin: u32) -> MenuResult {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::MenuResult { origin: to, result } => {
                assert_eq!(*to, origin, "the result goes back to the pane that opened the menu");
                Some(result.clone())
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("no menu result in {effects:?}"))
}

/// 描かれた行が、`backgrounds` のどれかの色で塗り始められ、ちょうど `cols` 桁で、全部を戻す SGR は行末の 1 回だけであること。
pub fn assert_painted(raw: &[String], rows: usize, cols: usize, backgrounds: &[Rgb], context: &str) {
    assert_eq!(raw.len(), rows, "{context}: the number of rows");
    for (i, line) in raw.iter().enumerate() {
        let starts_with_colour = backgrounds.iter().any(|color| line.starts_with(&palette::bg(*color)));
        assert!(starts_with_colour, "{context}: row {i} is not painted: {line:?}");
        assert_eq!(display_width(line), cols, "{context}: row {i} is not {cols} columns: {line:?}");
        assert_eq!(line.matches("\x1b[0m").count(), 1, "{context}: row {i} resets the background inside the line: {line:?}");
        assert!(line.ends_with("\x1b[0m"), "{context}: row {i} does not end with the reset: {line:?}");
    }
}

pub fn left_click<C, I>(line: usize, at_ms: u64) -> Event<C, I> {
    Event::Mouse(Mouse::LeftClick { line, col: 1, at_ms })
}

pub fn right_click<C, I>(line: usize) -> Event<C, I> {
    Event::Mouse(Mouse::RightClick { line })
}

pub struct Screen {
    pub lines: Vec<String>,
    /// 色を含む、描かれたままの行。
    pub raw: Vec<String>,
    pub selected: Vec<usize>,
}

pub fn screen<C, I, O>(role: &mut (impl Role<C, I, O> + Draw), rows: usize, cols: usize) -> Screen {
    role.handle(Event::Resize { rows, cols });
    let raw = role.draw(rows, cols);
    let cursor = palette::bg(palette::SELECTED);
    Screen {
        selected: raw.iter().enumerate().filter(|(_, line)| line.starts_with(&cursor)).map(|(i, _)| i).collect(),
        lines: raw.iter().map(|line| strip_ansi(line).trim_end().to_string()).collect(),
        raw,
    }
}

impl Screen {
    /// 文字が 1 つも描かれていない（色だけで塗られた画面を含む）。
    pub fn is_blank(&self) -> bool {
        self.lines.iter().all(String::is_empty)
    }

    pub fn shows(&self, text: &str) -> bool {
        self.lines.iter().any(|line| line.contains(text))
    }

    pub fn line_of(&self, text: &str) -> usize {
        self.lines
            .iter()
            .position(|line| line.contains(text))
            .unwrap_or_else(|| panic!("{text:?} is not on the screen:\n{}", self.lines.join("\n")))
    }

    pub fn line(&self, text: &str) -> &str {
        &self.lines[self.line_of(text)]
    }

    pub fn selected_line(&self) -> Option<&str> {
        match self.selected.as_slice() {
            [only] => Some(&self.lines[*only]),
            _ => None,
        }
    }
}

/// 効果が、順序を問わず期待と同じ集まりであること。効果の並び順は仕様ではないので、順番までは見ない。
pub fn assert_effects<C: std::fmt::Debug + PartialEq, O: std::fmt::Debug + PartialEq>(
    actual: Vec<Effect<C, O>>,
    expected: Vec<Effect<C, O>>,
) {
    let mut rest = actual.iter().collect::<Vec<_>>();
    for want in &expected {
        let at = rest.iter().position(|got| *got == want).unwrap_or_else(|| panic!("missing {want:?} in {actual:?}"));
        rest.remove(at);
    }
    assert!(rest.is_empty(), "unexpected {rest:?} besides {expected:?}");
}

pub fn menu() -> MenuSpec {
    MenuSpec {
        target: "row".into(),
        title: "Title".into(),
        notes: vec![],
        dialog: false,
        items: vec![
            Item::new("go", "Go", Kind::Run),
            Item::new("kill", "Kill it", Kind::Confirm),
            Item::new("rename", "Rename", Kind::Input { prefill: "old".into() }),
        ],
    }
}

pub fn opened_menu<C, O>(effects: &[Effect<C, O>]) -> Option<MenuSpec> {
    effects.iter().find_map(|effect| match effect {
        Effect::OpenPopup { spec, .. } => Some(spec.clone()),
        _ => None,
    })
}

pub fn choose(spec: &MenuSpec, label: &str, input: Option<&str>) -> Option<MenuResult> {
    let index = spec.items.iter().position(|i| i.label == label)?;
    let mut state = PopupState::new(spec.clone());
    let mut outs = Vec::new();
    // 入力のダイアログは、最初から入力欄が開いている
    if !spec.dialog {
        for _ in 0..index {
            outs.extend(state.key(Key::Down));
        }
        outs.extend(state.key(Key::Enter));
    }
    let next = outs.iter().find_map(|o| match o {
        Out::Result(MenuResult { next: Some(spec), .. }) => Some(spec.clone()),
        _ => None,
    });
    let mut state = next.map_or(state, PopupState::new);
    match &spec.items[index].kind {
        Kind::Confirm => {
            let at = state.spec.items.iter().position(|i| i.id == spec.items[index].id)?;
            for _ in 0..at {
                state.key(Key::Down);
            }
            outs = state.key(Key::Enter);
        }
        Kind::Input { .. } => {
            // 入力欄は初期値入りなので、消してから答えを打つ
            state.key(Key::CtrlC);
            for c in input.unwrap_or_default().chars() {
                state.key(Key::Char(c));
            }
            outs = state.key(Key::Enter);
        }
        _ => {}
    }
    outs.into_iter().find_map(|out| match out {
        Out::Result(result) => Some(result),
        _ => None,
    })
}

/// `cmd` を走らせる依頼（`plan`）に、Zellij が `RunCommandResult(code, stdout, stderr)` を返したとして、kit の本物の `translate` に通した `CmdDone`。
/// 失敗の理由の文字列は、実際にホストが作るもの（`failed (exit 124)`、`exit 1: <stderr の最初の行>`、`D::JSON_ERROR` が stdout から読む理由など）になる。
pub fn command_result<D: PluginDef>(cmd: &D::Cmd, code: Option<i32>, stdout: &[u8], stderr: &[u8]) -> Event<D::Cmd, D::In>
where
    D::Cmd: Clone,
{
    let Ok(Call::RunCommand { context, .. }) = plan::<D::Cmd, ()>(Effect::Run(cmd.clone())) else { panic!("a command is run") };
    let result = zellij_tile::prelude::Event::RunCommandResult(code, stdout.to_vec(), stderr.to_vec(), context);
    translate::<D::Cmd, D::In>(&result, D::JSON_ERROR).expect("a command result is translated")
}
