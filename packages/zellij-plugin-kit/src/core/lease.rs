use super::event::{Effect, Key};
use super::layout::Layout;

/// `ctrl+b s` / `ctrl+b a` で一時的にフォーカスを借りている間の状態。普段のサイドバーは選択不可で、フォーカスを受けない。
pub struct FocusLease {
    previous: Option<u32>,
}

impl FocusLease {
    pub fn acquire<C, O>(layout: &Layout, collapsed: &mut bool) -> (FocusLease, Vec<Effect<C, O>>) {
        let mut effects = Vec::new();
        if std::mem::take(collapsed) {
            effects.push(Effect::SetCollapsed(false));
        }
        effects.extend([Effect::SetSelectable(true), Effect::FocusSelf]);
        (FocusLease { previous: layout.focused_terminal() }, effects)
    }

    /// Esc（重なっているメニューなどがなければ）では元のペインへ戻し、フォーカスが移る操作の後は選択不可に戻すだけ。借りが終わったときに true。
    pub fn release<C, O>(&self, key: Option<Key>, overlay_before: bool, effects: &mut Vec<Effect<C, O>>) -> bool {
        let moved = effects.iter().any(|e| {
            matches!(
                e,
                Effect::FocusTab { .. }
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
