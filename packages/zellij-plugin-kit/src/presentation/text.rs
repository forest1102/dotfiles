use anodized::spec;
use unicode_width::UnicodeWidthStr;

use super::palette::{self, Rgb, SELECTED};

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

/// ANSI を除いた、表示の幅（全角は 2 桁）。
pub fn display_width(text: &str) -> usize {
    strip_ansi(text).width()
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
            // CSI は終端バイト（ECMA-48 の 0x40-0x7E）で終わる。英字だけでなく `~`（`ESC [ 3 ~`）や `@` もある
            Some('[') => {
                for n in chars.by_ref() {
                    if ('\x40'..='\x7e').contains(&n) {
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
    /// パレットの色の文字。
    Fg(Rgb),
    /// パレットの色の太字。
    BoldFg(Rgb),
    /// 一覧のメニューの選択中の行と同じ強調（`SELECTED` の帯）。
    Highlight,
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

/// 背景 `bg` で塗った、`cols` 桁の空白の行。`bg` が `None` なら、色は塗らない（空の行）。
pub fn blank(cols: usize, bg: Option<Rgb>) -> String {
    match bg {
        Some(color) if cols > 0 => format!("{}{}\x1b[0m", palette::bg(color), " ".repeat(cols)),
        _ => String::new(),
    }
}

/// 1 行を `cols` 桁に塗る。`bg` があるときは、行全体をその背景で塗って幅いっぱいまで埋める。
/// 文字の色の戻しは前景と太さだけにして（`\x1b[0m` は行末だけ）、行の途中で背景が消えないようにする。
#[spec(
    ensures: |ref out| [
        strip_ansi(out).width() <= cols,
        bg.is_none() || strip_ansi(out).width() == cols,
    ],
)]
pub fn paint(segs: &[Seg], cols: usize, bg: Option<Rgb>) -> String {
    if cols == 0 {
        return String::new();
    }
    let mut remaining = cols;
    let mut out = String::new();
    // 背景を塗る行は、文字の色も決める（端末のテーマに左右されないように）。前景だけを戻すときは、この色に戻す
    let base = bg.map(|_| palette::fg(palette::TEXT));
    let restore = base.as_deref().unwrap_or("\x1b[39m");
    if let Some(color) = bg {
        out.push_str(&palette::bg(color));
        out.push_str(restore);
    }
    for seg in segs {
        if remaining == 0 {
            break;
        }
        let text = truncate_width(&sanitise(&seg.text), remaining);
        remaining = remaining.saturating_sub(text.width());
        match seg.style {
            Style::Plain => out.push_str(&text),
            Style::Dim if bg.is_some() => out.push_str(&format!("{}{text}{restore}", palette::fg(palette::SUBTLE))),
            Style::Dim => out.push_str(&format!("\x1b[2m{text}\x1b[22m")),
            Style::Bold => out.push_str(&format!("\x1b[1m{text}\x1b[22m")),
            Style::Fg(color) => out.push_str(&format!("{}{text}{restore}", palette::fg(color))),
            Style::BoldFg(color) => out.push_str(&format!("\x1b[1m{}{text}{restore}\x1b[22m", palette::fg(color))),
            Style::Highlight => out.push_str(&format!("{}{text}{}", palette::bg(SELECTED), palette::bg_or_default(bg))),
        }
    }
    if bg.is_some() {
        out.push_str(&" ".repeat(remaining));
        out.push_str("\x1b[0m");
    }
    out
}

/// 外から来た文字（失敗したコマンドの出力、タブやセッションの名前、`zellij pipe` のバッジ）を、描ける文字だけにする。
/// ANSI のエスケープは取り除き、タブや改行などの制御文字は空白 1 つにする（幅の数えと背景を壊さないため）。
pub fn sanitise(text: &str) -> String {
    strip_ansi(text).chars().map(|c| if c.is_control() { ' ' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::presentation::palette::{FOAM, PANEL};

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
    fn painted_segments_share_the_width_and_a_line_with_a_background_is_filled() {
        let segs = [Seg::new("日本", Style::Bold), Seg::new("abcdef", Style::Dim), Seg::new("never", Style::Fg(FOAM))];
        assert_eq!(strip_ansi(&paint(&segs, 8, None)), "日本abc…");
        assert_eq!(strip_ansi(&paint(&segs, 3, Some(PANEL))), "日…");
        let short = [Seg::new("ab", Style::Plain)];
        let selected = paint(&short, 5, Some(SELECTED));
        assert_eq!(strip_ansi(&selected), "ab   ");
        assert!(selected.starts_with(&palette::bg(SELECTED)) && selected.ends_with("\x1b[0m"), "the whole row has the background");
        assert_eq!(paint(&short, 0, None), "");
        assert_eq!(paint(&short, 0, Some(PANEL)), "", "as blank(0, ..)");
    }

    #[test]
    fn the_background_survives_every_style_inside_a_line() {
        let segs = [
            Seg::new("a", Style::Dim),
            Seg::new("b", Style::Bold),
            Seg::new("c", Style::Fg(FOAM)),
            Seg::new("d", Style::Fg(FOAM)),
            Seg::new("e", Style::BoldFg(FOAM)),
            Seg::new("f", Style::Highlight),
            Seg::new("g", Style::Plain),
        ];
        let line = paint(&segs, 10, Some(PANEL));
        assert!(line.starts_with(&palette::bg(PANEL)));
        // 全部を戻す `\x1b[0m` は行末の 1 回だけ。途中の戻しは背景に触れない
        assert_eq!(line.matches("\x1b[0m").count(), 1);
        assert!(line.ends_with("\x1b[0m"));
        assert!(!line.contains("\x1b[49m") && !line.contains("\x1b[7m") && !line.contains("\x1b[39m"));
        // `Highlight` は帯の色を塗り、そのあとで行の背景に戻す
        let after = line.split(&palette::bg(SELECTED)).nth(1).unwrap();
        assert!(after.starts_with("f") && after[1..].starts_with(&palette::bg(PANEL)));
        // 背景のない行（メニュー）では、`Highlight` のあとは既定の背景に戻す
        assert!(paint(&segs, 10, None).contains("\x1b[49m"));
    }

    #[test]
    fn a_line_with_a_background_also_sets_the_text_colour_and_returns_to_it() {
        let segs = [Seg::new("a", Style::Plain), Seg::new("b", Style::Dim), Seg::new("c", Style::Fg(FOAM)), Seg::new("d", Style::Plain)];
        let line = paint(&segs, 6, Some(PANEL));
        let text = palette::fg(palette::TEXT);
        assert!(line.starts_with(&format!("{}{text}", palette::bg(PANEL))), "the text colour is set up front");
        assert!(line.contains(&format!("{}b{text}", palette::fg(palette::SUBTLE))), "dim is subtle, then back to text");
        assert!(line.contains(&format!("{}c{text}d", palette::fg(FOAM))), "a colour is followed by the text colour");
        assert!(!line.contains("\x1b[39m") && !line.contains("\x1b[2m"), "no reset to the terminal default");
        // 背景のない行（メニュー）は、端末の色のまま
        assert!(paint(&segs, 6, None).contains("\x1b[2m") && !paint(&segs, 6, None).contains(&text));
    }

    #[test]
    fn text_from_outside_cannot_break_the_width_or_the_background() {
        let hostile = [
            Seg::new("a\x1b[0mb", Style::Plain),
            Seg::new("\tx\ny\r", Style::Plain),
            Seg::new("\x1b]0;title\x07z\x07\x08", Style::Bold),
            Seg::new("日本\x1b", Style::Dim),
        ];
        for cols in [0, 1, 5, 12, 30] {
            let line = paint(&hostile, cols, Some(PANEL));
            if cols == 0 {
                assert_eq!(line, "");
                continue;
            }
            let plain = strip_ansi(&line);
            assert_eq!(plain.width(), cols, "{line:?}");
            assert!(!plain.contains(|c: char| c.is_control()), "{plain:?}");
            assert_eq!(line.matches('\x1b').count(), line.matches("\x1b[").count(), "only our own sequences: {line:?}");
            assert_eq!(line.matches("\x1b[0m").count(), 1, "the background is not reset: {line:?}");
        }
        assert_eq!(strip_ansi(&paint(&hostile[..2], 10, Some(PANEL))), "ab x y    ");
    }

    #[test]
    fn a_blank_line_is_the_panel_colour_at_the_full_width() {
        assert_eq!(strip_ansi(&blank(7, Some(PANEL))), " ".repeat(7));
        assert!(blank(7, Some(PANEL)).starts_with(&palette::bg(PANEL)));
        assert_eq!(blank(0, Some(PANEL)), "");
        assert_eq!(blank(7, None), "");
    }

    #[test]
    fn strip_ansi_removes_csi_and_osc() {
        assert_eq!(strip_ansi("\x1b[1mhi\x1b[0m \x1b]8;;\x1b\\x"), "hi x");
        assert_eq!(strip_ansi("\x1b]0;title\x07after"), "after");
        assert_eq!(strip_ansi("plain"), "plain");
    }
}
