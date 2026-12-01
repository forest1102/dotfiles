use anodized::spec;
use unicode_width::UnicodeWidthStr;

/// 文字ごとの幅の合計では VS16 を含む絵文字の幅がずれるため、文字列全体の幅で測る。
#[spec(
    ensures: |ref out| [
        out.width() <= max,
        text.width() > max || out == text,
        text.width() <= max || max == 0 || out.strip_suffix('…').is_some_and(|kept| text.starts_with(kept)),
    ],
)]
pub fn truncate_width(text: &str, max: usize) -> String {
    if text.width() <= max {
        return text.to_string();
    }
    let Some(budget) = max.checked_sub(1) else {
        return String::new();
    };
    let mut out = String::new();
    for ch in text.chars() {
        out.push(ch);
        if out.width() > budget {
            out.pop();
            break;
        }
    }
    out.push('…');
    out
}

#[spec(ensures: |ref out| !out.contains('\x1b'))]
pub fn strip_ansi(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\x1b' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('[') => {
                for n in chars.by_ref() {
                    if n.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            Some(']') => {
                while let Some(n) = chars.next() {
                    if n == '\x07' || (n == '\x1b' && chars.next_if_eq(&'\\').is_some()) {
                        break;
                    }
                }
            }
            _ => {}
        }
    }
    out
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Style {
    Plain,
    Dim,
    Bold,
    Color(&'static str),
    /// 一覧のメニューの選択中の行と同じ強調。
    Reverse,
}

pub struct Seg {
    pub text: String,
    pub style: Style,
}

impl Seg {
    pub fn new(text: impl Into<String>, style: Style) -> Self {
        Seg { text: text.into(), style }
    }
}

#[spec(
    ensures: |ref out| [
        strip_ansi(out).width() <= cols,
        !selected || strip_ansi(out).width() == cols,
    ],
)]
pub fn paint(segs: &[Seg], cols: usize, selected: bool) -> String {
    let mut remaining = cols;
    let mut out = String::new();
    if selected {
        out.push_str("\x1b[7m");
    }
    for seg in segs {
        if remaining == 0 {
            break;
        }
        let text = truncate_width(&seg.text, remaining);
        remaining = remaining.saturating_sub(text.width());
        match seg.style {
            Style::Plain => out.push_str(&text),
            Style::Dim => out.push_str(&format!("\x1b[2m{text}\x1b[22m")),
            Style::Bold => out.push_str(&format!("\x1b[1m{text}\x1b[22m")),
            Style::Color(sgr) => out.push_str(&format!("\x1b[{sgr}m{text}\x1b[39m\x1b[22m")),
            Style::Reverse => out.push_str(&format!("\x1b[7m{text}\x1b[27m")),
        }
    }
    if selected {
        out.push_str(&" ".repeat(remaining));
        out.push_str("\x1b[0m");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_that_fits_is_kept_and_text_that_does_not_ends_with_an_ellipsis() {
        // 性質は `#[spec]` が検査する。ここは入力の例（全角、結合文字、ZWJ の絵文字を含む）
        assert_eq!(truncate_width("abc", 3), "abc");
        assert_eq!(truncate_width("abcd", 3), "ab…");
        assert_eq!(truncate_width("abcd", 1), "…");
        assert_eq!(truncate_width("abcd", 0), "");
        assert_eq!(truncate_width("", 0), "");
        for text in ["日本語のテキスト", "e\u{301}e\u{301}e\u{301}", "👨\u{200d}👩\u{200d}👧👨\u{200d}👩\u{200d}👧", "a日b本c語"]
        {
            for max in 0..=text.width() + 1 {
                assert!(truncate_width(text, max).width() <= max, "{text:?} at {max}");
            }
        }
    }

    #[test]
    fn a_wide_character_that_does_not_fit_is_left_out() {
        // 3 桁なら「日」（2 桁）と `…` で 3 桁になり、「本」は入らない
        assert_eq!(truncate_width("日本語", 3), "日…");
        assert_eq!(truncate_width("日本語", 2), "…");
    }

    #[test]
    fn painted_segments_share_the_width_and_a_selected_line_is_filled() {
        let segs = [Seg::new("日本", Style::Bold), Seg::new("abcdef", Style::Dim), Seg::new("never", Style::Color("31"))];
        assert_eq!(strip_ansi(&paint(&segs, 8, false)), "日本abc…");
        assert_eq!(strip_ansi(&paint(&segs, 3, true)), "日…");
        let short = [Seg::new("ab", Style::Plain)];
        let selected = paint(&short, 5, true);
        assert_eq!(strip_ansi(&selected), "ab   ");
        assert!(selected.starts_with("\x1b[7m") && selected.ends_with("\x1b[0m"), "the whole row is reversed");
        assert_eq!(paint(&short, 0, false), "");
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc() {
        assert_eq!(strip_ansi("\x1b[1mhi\x1b[0m \x1b]8;;\x1b\\x"), "hi x");
        assert_eq!(strip_ansi("\x1b]0;title\x07after"), "after");
        assert_eq!(strip_ansi("plain"), "plain");
    }
}
