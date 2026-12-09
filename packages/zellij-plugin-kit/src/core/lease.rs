use super::event::{Effect, Key};
use super::layout::Layout;

/// `ctrl+b s` / `ctrl+b a` で一時的にフォーカスを借りている間の状態。普段のサイドバーは選択不可で、フォーカスを受けない。
pub struct FocusLease {
    previous: Option<u32>,
    /// 借りてから、自分のペインがフォーカスを得たのを `PaneUpdate` で見たか。`FocusSelf` の直後の（Esc の直後も）古い `PaneUpdate` で、借りを終えないための印。借りるときは古いレイアウトから決めず、false から始める。
    focused: bool,
}

impl FocusLease {
    pub fn acquire<C, O>(layout: &Layout, collapsed: &mut bool) -> (FocusLease, Vec<Effect<C, O>>) {
        let mut effects = Vec::new();
        if std::mem::take(collapsed) {
            effects.push(Effect::SetCollapsed(false));
        }
        effects.extend([Effect::SetSelectable(true), Effect::FocusSelf]);
        (FocusLease { previous: layout.focused_terminal(), focused: false }, effects)
    }

    /// `PaneUpdate` のあとに呼ぶ。自分のペインが一度フォーカスを得てから離れ、同じタブの端末にフォーカスが移ったら、借りを終える（選択不可に戻すだけ。
    /// 元のペインへは戻さない）。メニューなど、端末でないペインへ移ったときは続ける。借りが終わったときに true。
    pub fn on_panes<C, O>(&mut self, layout: &Layout, effects: &mut Vec<Effect<C, O>>) -> bool {
        if layout.own_pane().is_some_and(|pane| pane.is_focused) {
            self.focused = true;
            return false;
        }
        if self.focused && layout.focused_terminal().is_some() {
            effects.push(Effect::SetSelectable(false));
            return true;
        }
        false
    }

    /// Esc（重なっているメニューなどがなければ）では元のペインへ戻し、フォーカスが移る操作の後は選択不可に戻すだけ。借りが終わったときに true。
    pub fn release<C, O>(&self, key: Option<Key>, overlay_before: bool, effects: &mut Vec<Effect<C, O>>) -> bool {
        let moved = effects.iter().any(|e| {
            matches!(
                e,
                Effect::FocusTab { .. }
                    | Effect::NewTab { .. }
                    | Effect::FocusPane { .. }
                    | Effect::SwitchSession { .. }
                    | Effect::SwitchSessionTab { .. }
                    | Effect::SwitchSessionPane { .. }
            )
        });
        if key == Some(Key::Esc) && !overlay_before {
            effects.push(Effect::SetSelectable(false));
            effects.extend(self.previous.map(|pane_id| Effect::FocusPane { pane_id }));
            true
        } else if moved {
            // 操作でフォーカスが移るので、元のペインには戻さない
            effects.push(Effect::SetSelectable(false));
            true
        } else {
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    type Fx = Effect<(), ()>;

    #[test]
    fn an_action_that_moves_the_focus_ends_the_loan_without_returning_to_the_previous_pane() {
        let lease = FocusLease { previous: Some(4), focused: false };
        let moving: [Fx; 4] = [
            Effect::NewTab { cwd: None },
            Effect::FocusTab { position: 1 },
            Effect::SwitchSession { name: "x".into() },
            Effect::FocusPane { pane_id: 3 },
        ];
        for effect in moving {
            let mut effects = vec![effect.clone()];
            assert!(lease.release(Some(Key::Enter), false, &mut effects), "{effect:?}");
            assert_eq!(effects, [effect, Effect::SetSelectable(false)]);
        }
        let mut quiet: Vec<Fx> = vec![Effect::CloseTab { tab_id: 1 }];
        assert!(!lease.release(Some(Key::Enter), false, &mut quiet), "an action that keeps the focus keeps the loan");
    }

    #[test]
    fn the_loan_ends_when_the_focus_moves_to_a_terminal_after_the_sidebar_had_it_and_not_before() {
        use crate::testing::{panes, plugin, terminal};
        let layout_with = |own_focused: bool, terminal_focused: bool| {
            let mut layout = Layout { own_id: Some(9), ..Layout::default() };
            let mut own = plugin(9, "file:/x/w.wasm");
            own.is_focused = own_focused;
            layout.set_panes(panes(vec![(0, vec![own, terminal(10, 32, 0, terminal_focused)])]));
            layout
        };
        let mut lease = FocusLease { previous: Some(10), focused: false };
        let mut effects: Vec<Fx> = Vec::new();
        // `FocusSelf` の直後の、まだ端末にフォーカスがある `PaneUpdate`
        assert!(!lease.on_panes(&layout_with(false, true), &mut effects) && effects.is_empty());
        assert!(!lease.on_panes(&layout_with(true, false), &mut effects), "the sidebar has the focus now");
        // メニューなどへ移っても（端末にはフォーカスがない）続ける
        assert!(!lease.on_panes(&layout_with(false, false), &mut effects));
        assert!(lease.on_panes(&layout_with(false, true), &mut effects));
        assert_eq!(effects, [Effect::SetSelectable(false)]);
    }
}
