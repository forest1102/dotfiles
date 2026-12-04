use anodized::spec;
use unicode_width::UnicodeWidthStr;

use super::palette::SELECTED;
use super::text::{paint, strip_ansi, Seg, Style};
use super::Draw;
use crate::core::popup::{Button, PopupRow, PopupState, Stage, BUTTONS};
use crate::core::popup_role::PopupRole;

fn frame(lines: &[String], inner: usize) -> Vec<String> {
    let bar = "─".repeat(inner);
    let mut framed = vec![format!("╭{bar}╮")];
    framed.extend(lines.iter().map(|line| format!("│{line}{}│", " ".repeat(inner.saturating_sub(strip_ansi(line).width())))));
    framed.push(format!("╰{bar}╯"));
    framed
}

impl<Q> Draw for PopupRole<Q> {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        self.state().draw(rows, cols)
    }
}

impl Draw for PopupState {
    #[spec(
        requires: cols >= 2,
        ensures: |ref lines| [
            rows < 2 || lines.len() == rows,
            lines.iter().all(|line| strip_ansi(line).width() == cols),
        ],
    )]
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let inner = cols.saturating_sub(2);
        let plain = |text: String, style| paint(&[Seg::new(text, style)], inner, None);
        let dialog = self.spec.dialog;
        let mut lines: Vec<String> = self
            .rows()
            .into_iter()
            .map(|row| match row {
                PopupRow::Title if dialog => {
                    let title = self.spec.items.first().map_or(self.spec.title.as_str(), |item| item.label.as_str()).to_lowercase();
                    plain(format!(" {title}"), Style::Bold)
                }
                PopupRow::Title => plain(self.spec.title.clone(), Style::Bold),
                PopupRow::Hint => plain(self.hint.clone().unwrap_or_default(), Style::Dim),
                PopupRow::Note(i) if dialog => plain(format!(" {}", self.spec.notes[i]), Style::Dim),
                PopupRow::Note(i) => plain(self.spec.notes[i].clone(), Style::Dim),
                PopupRow::Item(i) => {
                    let segs = [Seg::new(format!(" {}", self.spec.items[i].label), Style::Plain)];
                    paint(&segs, inner, (i == self.selected && !matches!(self.stage, Stage::Checking)).then_some(SELECTED))
                }
                PopupRow::Prompt => plain("checking...".into(), Style::Bold),
                PopupRow::Blank => String::new(),
                PopupRow::Input => self.draw_input(inner),
                PopupRow::Buttons => self.draw_buttons(inner),
            })
            .collect();
        if rows > 0 {
            lines.resize(rows.saturating_sub(2), String::new());
        }
        frame(&lines, inner)
    }
}

impl PopupState {
    /// 背景を塗らない 1 行。末尾を残して先頭側を切る（入力が増えても、最後の文字とカーソルが見えるように）。
    fn draw_input(&self, inner: usize) -> String {
        let text = match &self.stage {
            Stage::Input(text) => text.as_str(),
            _ => "",
        };
        // 残す末尾の幅は、文字列全体で測る（文字ごとの幅の合計では VS16 を含む絵文字の幅が足りず、はみ出た分が `…` になってカーソルが消える）
        let full = format!("{text}▏");
        let start = full.char_indices().map(|(at, _)| at).find(|at| full[*at..].width() < inner).unwrap_or(full.len());
        paint(&[Seg::new(format!(" {}", &full[start..]), Style::Bold)], inner, None)
    }

    /// ボタンは `button_ranges` の桁に置く（クリックの当たり判定と同じ）。
    fn draw_buttons(&self, inner: usize) -> String {
        let mut segs = Vec::new();
        let mut at = 1;
        for ((button, range), (_, label)) in self.button_ranges().into_iter().zip(BUTTONS) {
            segs.push(Seg::new(" ".repeat(range.start - at), Style::Plain));
            segs.push(Seg::new(label, if button == Button::Save { Style::Highlight } else { Style::Plain }));
            at = range.end;
        }
        paint(&segs, inner, None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::event::Key;
    use crate::core::popup::{Item, Kind, MenuSpec, Out};
    use crate::presentation::palette;
    use crate::testing::menu;

    fn screen(popup: &PopupState) -> String {
        let (width, height) = popup.spec.popup_size();
        strip_ansi(&popup.draw(height, width).join("\n"))
    }

    #[test]
    fn the_menu_shows_its_title_notes_and_items_inside_a_rounded_frame() {
        let popup = PopupState::new(MenuSpec { notes: vec!["a note".into()], ..menu() });
        let (width, height) = popup.spec.popup_size();
        let lines: Vec<String> = popup.draw(height, width).iter().map(|line| strip_ansi(line)).collect();
        assert!(lines[0].starts_with('╭') && lines[0].ends_with('╮') && lines[height - 1].starts_with('╰'));
        assert!(lines[1].contains("Title") && lines[2].contains("a note") && lines[3].contains(" Go") && lines[6].contains("Check..."));
        assert!(lines[1..height - 1].iter().all(|line| line.starts_with('│') && line.ends_with('│')));
    }

    #[test]
    fn typing_keeps_the_end_of_the_text_and_the_cursor_in_view() {
        let input = MenuSpec {
            target: "t".into(),
            title: "Branch".into(),
            notes: vec![],
            dialog: true,
            items: vec![Item::new("b", "Branch name", Kind::Input { prefill: "feat/agent-launcher".into() })],
        };
        let mut popup = PopupState::new(input);
        assert!(screen(&popup).contains("feat/agent-launcher▏"));
        for c in std::iter::repeat_n('x', 100).chain("END".chars()) {
            popup.key(Key::Char(c));
        }
        assert!(screen(&popup).contains("xxEND▏"));
    }

    #[test]
    fn typing_emoji_with_a_variation_selector_still_keeps_the_cursor_in_view() {
        let mut popup = dialog();
        // `❤` と VS16 で 2 桁の絵文字になる（文字ごとの幅では 1 + 0 桁）
        for _ in 0..40 {
            popup.key(Key::Char('\u{2764}'));
            popup.key(Key::Char('\u{fe0f}'));
        }
        let shown = screen(&popup);
        let input = shown.lines().nth(3).expect("the input line");
        assert!(input.ends_with("\u{fe0f}▏│"), "the end of the text and the cursor are drawn, not an ellipsis: {input:?}");
    }

    #[test]
    fn exactly_the_selected_item_is_highlighted_and_only_while_choosing() {
        let highlighted = |popup: &PopupState| -> Vec<String> {
            popup.draw(10, 40).iter().filter(|line| line.contains(&palette::bg(SELECTED))).map(|line| strip_ansi(line)).collect()
        };
        let mut popup = PopupState::new(menu());
        assert_eq!(highlighted(&popup).len(), 1);
        assert!(highlighted(&popup)[0].contains("Go"));
        popup.key(Key::Down);
        assert!(highlighted(&popup)[0].contains("Kill it"), "the highlight follows the selection");
        for _ in 0..2 {
            popup.key(Key::Down);
        }
        popup.key(Key::Enter);
        assert!(highlighted(&popup).is_empty(), "nothing is chosen while waiting for the answer");
        popup.expanded(Err("boom".into()));
        assert_eq!(highlighted(&popup).len(), 1, "the choice is back once the answer came");
        let input = MenuSpec { dialog: true, items: vec![Item::new("i", "Name", Kind::Input { prefill: "a".into() })], ..menu() };
        assert!(
            highlighted(&PopupState::new(input)).iter().all(|line| line.contains("↵ save")),
            "only the save button is highlighted, not the input line"
        );
    }

    #[test]
    fn a_height_of_zero_draws_everything_the_menu_has() {
        let popup = PopupState::new(menu());
        let (width, _) = popup.spec.popup_size();
        assert_eq!(popup.draw(0, width).len(), 1 + 4 + 2);
    }

    #[test]
    fn a_dialog_shows_the_name_of_the_action_the_input_with_a_cursor_and_the_three_buttons_with_the_same_frame_and_highlight_as_the_list() {
        let spec = MenuSpec {
            dialog: true,
            notes: vec![],
            items: vec![Item::new("rename", "Rename tab", Kind::Input { prefill: "feat-x".into() })],
            ..menu()
        };
        let popup = PopupState::new(spec);
        let (width, height) = popup.spec.popup_size();
        let raw = popup.draw(height, width);
        let lines: Vec<String> = raw.iter().map(|line| strip_ansi(line)).collect();
        assert_eq!(height, 7);
        assert!(lines[1].contains("rename tab") && !lines[1].contains("Rename"), "the title is the action, in lower case: {lines:?}");
        assert!(lines[3].starts_with("│ feat-x▏"), "one column of margin, the text, then the cursor: {:?}", lines[3]);
        assert!(lines[5].contains("↵ save") && lines[5].contains("^c clear") && lines[5].contains("esc cancel"), "{:?}", lines[5]);
        assert!(raw[5].contains(&palette::bg(SELECTED)), "the save button has the selection highlight of the list menus");
    }

    #[test]
    fn a_query_in_progress_shows_that_it_is_checking_then_the_new_choices_or_the_reason_it_failed() {
        let mut popup = PopupState::new(menu());
        for _ in 0..3 {
            popup.key(Key::Down);
        }
        popup.key(Key::Enter);
        assert!(screen(&popup).contains("checking..."));
        popup.expanded(Ok(crate::core::popup::Expansion { notes: vec!["note".into()], items: vec![Item::new("a", "A", Kind::Run)] }));
        let shown = screen(&popup);
        assert!(shown.contains("note") && shown.contains(" A") && !shown.contains("Go"), "{shown}");

        let mut failed = PopupState::new(menu());
        for _ in 0..3 {
            failed.key(Key::Down);
        }
        failed.key(Key::Enter);
        failed.expanded(Err("boom".into()));
        assert!(screen(&failed).contains("boom"));
    }

    fn dialog() -> PopupState {
        let spec =
            MenuSpec { dialog: true, items: vec![Item::new("rename", "Rename tab", Kind::Input { prefill: "old".into() })], ..menu() };
        PopupState::new(spec)
    }

    /// 描いた画面で、ボタンの文字（`label`）のある行と、最初・最後の桁。
    fn button_on_screen(popup: &PopupState, label: &str) -> (usize, usize, usize) {
        let (width, height) = popup.spec.popup_size();
        let lines: Vec<String> = popup.draw(height, width).iter().map(|line| strip_ansi(line)).collect();
        let (row, text) = lines.iter().enumerate().find(|(_, text)| text.contains(label)).expect("the button is drawn");
        let first = text[..text.find(label).unwrap()].width();
        (row, first, first + label.width() - 1)
    }

    #[test]
    fn each_button_is_hit_from_the_space_before_its_text_to_the_space_after_it_and_not_one_column_outside() {
        // どのボタンも、ボタンが押されたかは「答えが返る」か「入力が空になる」かで見る
        let pressed = |row: usize, col: usize, label: &str| {
            let mut popup = dialog();
            let outs = popup.click(row, col);
            match label {
                "^c clear" => popup.key(Key::Enter) == [Out::Close],
                _ => !outs.is_empty(),
            }
        };
        for label in ["↵ save", "^c clear", "esc cancel"] {
            let (row, first, last) = button_on_screen(&dialog(), label);
            let hits: Vec<bool> = [first - 2, first - 1, last + 1, last + 2].into_iter().map(|col| pressed(row, col, label)).collect();
            assert_eq!(hits, [false, true, true, false], "{label}");
        }
    }

    #[test]
    fn the_save_button_answers_like_enter_the_clear_button_empties_the_input_and_cancel_closes() {
        let (row, first, _) = button_on_screen(&dialog(), "↵ save");
        let saved = dialog().click(row, first);
        assert!(saved.iter().any(|out| matches!(out, Out::Result(r) if r.item == "rename" && r.text.as_deref() == Some("old"))));
        assert!(saved.contains(&Out::Close));

        let (row, first, _) = button_on_screen(&dialog(), "esc cancel");
        assert_eq!(dialog().click(row, first), [Out::Close]);

        let (row, first, _) = button_on_screen(&dialog(), "^c clear");
        let mut cleared = dialog();
        assert!(cleared.click(row, first).is_empty(), "clearing does not answer");
        for c in "new".chars() {
            cleared.key(Key::Char(c));
        }
        let outs = cleared.key(Key::Enter);
        assert!(outs.iter().any(|out| matches!(out, Out::Result(r) if r.text.as_deref() == Some("new"))), "the old text is gone");
    }

    #[test]
    fn the_three_buttons_are_centred_in_the_dialog_with_two_columns_between_them() {
        let popup = dialog();
        let (width, height) = popup.spec.popup_size();
        let (row, first, last) = button_on_screen(&popup, "↵ save");
        let line = strip_ansi(&popup.draw(height, width)[row]);
        let inner = &line[line.find('│').unwrap() + '│'.len_utf8()..line.rfind('│').unwrap()];
        // ボタンの文字は 8 + 2 + 10 + 2 + 12 = 34 桁で、前後の空きは等しい（奇数なら右が 1 桁多い）
        assert_eq!(
            inner.chars().take_while(|c| *c == ' ').count(),
            (width - 2 - 34) / 2 + 1,
            "the margin, then the space inside the first button"
        );
        assert_eq!(
            inner.trim_end().width(),
            (width - 2 - 34) / 2 + 34 - 1,
            "34 columns from the margin, minus the last space that trim removed"
        );
        assert!(inner.contains(" ↵ save    ^c clear    esc cancel "), "{inner:?}");
        assert_eq!(first, (width - 2 - 34) / 2 + 2, "the text of the first button starts after the frame and its own space");
        assert!(last > first);
    }

    #[test]
    fn rows_other_than_the_buttons_row_are_not_buttons() {
        let (row, first, _) = button_on_screen(&dialog(), "↵ save");
        for line in [row - 1, row + 1, 0] {
            assert!(dialog().click(line, first).is_empty(), "line {line}");
        }
    }
}
