//! 浮動メニュー（popup のモード）の役。キーとクリックを `PopupState` に渡し、結果を呼び出し元のペインへ返す。
//! プラグインごとに違うのは、問い合わせの項目（`Kind::Query`）で何を走らせ、その答えをどんな選択肢にするかだけなので、
//! それを `PopupQuery` で受ける。

use std::marker::PhantomData;

use super::event::{Effect, Event, Mouse};
use super::layout::Layout;
use super::popup::{effects, Expansion, MenuSpec, PopupState};
use super::role::Role;

/// 浮動メニューの問い合わせ。既定では、問い合わせの項目を持たない（何も走らせず、どの答えも受けない）。
pub trait PopupQuery {
    type Cmd;
    type In;
    type Out;

    /// 問い合わせの項目を選んだときに走らせる効果。`target` はメニューの `MenuSpec::target`。
    fn query(target: &str) -> Option<Effect<Self::Cmd, Self::Out>> {
        let _ = target;
        None
    }

    /// 走らせたコマンドの答えを、メニューの新しい選択肢にする。自分の問い合わせの答えでなければ `None`（その答えは受けない）。
    fn expanded(cmd: &Self::Cmd, result: Result<String, String>) -> Option<Result<Expansion, String>> {
        let _ = (cmd, result);
        None
    }
}

pub struct PopupRole<Q> {
    layout: Layout,
    state: PopupState,
    origin: u32,
    dirty: bool,
    query: PhantomData<Q>,
}

impl<Q> PopupRole<Q> {
    /// `origin` は、メニューを開いたペイン。結果はそこへ返す。開いた直後に 1 回描く。
    pub fn new(spec: MenuSpec, origin: u32) -> Self {
        PopupRole { layout: Layout::default(), state: PopupState::new(spec), origin, dirty: true, query: PhantomData }
    }

    pub fn state(&self) -> &PopupState {
        &self.state
    }
}

impl<Q: PopupQuery> Role<Q::Cmd, Q::In, Q::Out> for PopupRole<Q> {
    fn handle(&mut self, event: Event<Q::Cmd, Q::In>) -> Vec<Effect<Q::Cmd, Q::Out>> {
        let outs = match event {
            Event::Key(key) => self.state.key(key),
            Event::Mouse(Mouse::LeftClick { line, col, .. }) => self.state.click(line, col),
            Event::CmdDone { cmd, result } => match Q::expanded(&cmd, result) {
                Some(expansion) => self.state.expanded(expansion),
                None => return Vec::new(),
            },
            _ => return Vec::new(),
        };
        self.dirty = true;
        let target = self.state.spec.target.clone();
        effects(self.origin, outs, |_| Q::query(&target))
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.layout
    }
}
