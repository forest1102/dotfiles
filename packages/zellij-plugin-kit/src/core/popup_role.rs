//! 浮動メニュー（popup のモード）の役。キーとクリックを `PopupState` に渡し、結果を呼び出し元のペインへ返す。
//! プラグインごとに違うのは、役が使う `Cmd`・`Incoming`・`Outgoing` の型だけ（浮動メニューはコマンドを走らせない）なので、それを `PopupTypes` で受ける。

use std::marker::PhantomData;

use super::event::{Effect, Event, Mouse};
use super::layout::Layout;
use super::popup::{effects, MenuSpec, PopupState};
use super::role::Role;

/// 浮動メニューを置くプラグインの型。浮動メニューはコマンドを走らせず、役の型だけを合わせる。
pub trait PopupTypes {
    type Cmd;
    type In;
    type Out;
}

pub struct PopupRole<Q> {
    layout: Layout,
    state: PopupState,
    origin: u32,
    dirty: bool,
    types: PhantomData<Q>,
}

impl<Q> PopupRole<Q> {
    /// `origin` は、メニューを開いたペイン。結果はそこへ返す。開いた直後に 1 回描く。
    pub fn new(spec: MenuSpec, origin: u32) -> Self {
        PopupRole { layout: Layout::default(), state: PopupState::new(spec), origin, dirty: true, types: PhantomData }
    }

    pub fn state(&self) -> &PopupState {
        &self.state
    }
}

impl<Q: PopupTypes> Role<Q::Cmd, Q::In, Q::Out> for PopupRole<Q> {
    fn handle(&mut self, event: Event<Q::Cmd, Q::In>) -> Vec<Effect<Q::Cmd, Q::Out>> {
        let outs = match event {
            Event::Key(key) => self.state.key(key),
            Event::Mouse(Mouse::LeftClick { line, col, .. }) => self.state.click(line, col),
            _ => return Vec::new(),
        };
        self.dirty = true;
        effects(self.origin, outs)
    }

    fn take_dirty(&mut self) -> bool {
        std::mem::take(&mut self.dirty)
    }

    fn layout_mut(&mut self) -> &mut Layout {
        &mut self.layout
    }
}

/// プラグインによらない振る舞い。
#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::event::Key;
    use crate::testing::{left_click, menu, press_keys, result_of};

    const FROM_PANE: u32 = 9;

    /// 型だけを決める、テスト用の浮動メニュー。
    struct TestTypes;

    impl PopupTypes for TestTypes {
        type Cmd = String;
        type In = ();
        type Out = ();
    }

    type Popup = PopupRole<TestTypes>;

    #[test]
    fn choosing_an_item_returns_it_to_the_view_and_closes_and_escape_closes_without_a_result() {
        let spec = menu();
        let mut popup = Popup::new(spec.clone(), FROM_PANE);
        let effects = press_keys(&mut popup, &[Key::Enter]);
        assert_eq!(result_of(&effects, FROM_PANE).item, "go");
        assert_eq!(effects.last(), Some(&Effect::ClosePopup));

        assert_eq!(press_keys(&mut Popup::new(spec.clone(), FROM_PANE), &[Key::Esc]), [Effect::ClosePopup]);
        let mut clicked = Popup::new(spec, FROM_PANE);
        assert_eq!(result_of(&clicked.handle(left_click(2, 0)), FROM_PANE).item, "go");
    }

    #[test]
    fn the_popup_asks_to_be_drawn_when_it_opens_and_after_a_key_but_not_in_between() {
        let mut popup = Popup::new(menu(), FROM_PANE);
        assert!(popup.take_dirty(), "the first draw");
        assert!(!popup.take_dirty(), "nothing changed since");
        press_keys(&mut popup, &[Key::Down]);
        assert!(popup.take_dirty(), "the selection moved");
    }
}
