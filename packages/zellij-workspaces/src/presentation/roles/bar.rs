use anodized::spec;
use unicode_width::UnicodeWidthStr;

use zellij_plugin_kit::core::event::{Keymap, MESSAGE_PLUGIN_ACTION};
use zellij_plugin_kit::presentation::palette::{
    bg, fg, Rgb, BASE, CURRENT, FOAM, GOLD, IRIS, LOVE, MUTED, PANEL, PINE, ROSE, SUBTLE, TEXT,
};
use zellij_plugin_kit::presentation::text::{blank, paint, strip_ansi, sanitise, truncate_width, Seg, Style};
use zellij_plugin_kit::presentation::Draw;

use crate::core::roles::bar::Bar;

pub fn mode_label(mode: &str) -> String {
    match mode {
        "Normal" => "NORMAL".to_string(),
        "Tmux" => "PREFIX".to_string(),
        "Search" | "EnterSearch" => "SEARCH".to_string(),
        "RenameTab" | "RenamePane" => "RENAME".to_string(),
        other => other.to_uppercase(),
    }
}

fn is_bound(keymap: &Keymap, key: &str, action: &str) -> bool {
    keymap.bindings.iter().any(|b| b.key == key && b.actions.iter().any(|a| a == action))
}

struct Hint {
    keys: &'static [&'static str],
    label: &'static str,
    action: &'static str,
}

const fn hint(keys: &'static [&'static str], label: &'static str, action: &'static str) -> Hint {
    Hint { keys, label, action }
}

/// prefix のあとのヒント。グループの間は ` │ `。サイドバーの操作は、どれも同じ `MessagePlugin`（Zellij の名前は `KeybindPipe`。payload は読めない）なので、キーで見分ける。
const PREFIX_GROUPS: [&[Hint]; 4] = [
    &[hint(&["N"], "new ws", "NewTab"), hint(&["W"], "rename", "SwitchToMode:RenameTab"), hint(&["D"], "close", "CloseTab")],
    // herdr の help の "new worktree" / "open worktree"
    &[
        hint(&["b"], "sidebar", MESSAGE_PLUGIN_ACTION),
        hint(&["g"], "focus", MESSAGE_PLUGIN_ACTION),
        hint(&["G"], "new worktree", MESSAGE_PLUGIN_ACTION),
        hint(&["O"], "open worktree", MESSAGE_PLUGIN_ACTION),
    ],
    &[
        hint(&["v", "-"], "split", "NewPane"),
        hint(&["h", "j", "k", "l"], "move", "MoveFocus"),
        hint(&["z"], "zoom", "ToggleFocusFullscreen"),
        hint(&["x"], "close", "CloseFocus"),
    ],
    &[
        hint(&["w"], "sessions", "LaunchOrFocusPlugin"),
        hint(&["q"], "detach", "Detach"),
        hint(&["["], "scroll", "SwitchToMode:Scroll"),
        hint(&["r"], "resize", "SwitchToMode:Resize"),
    ],
];

/// 英字 1 文字のキーは `hjkl`、それ以外は `v/-` のように並べる。
fn join_keys(keys: &[&str]) -> String {
    let letters = keys.len() > 1 && keys.iter().all(|k| k.chars().count() == 1 && k.chars().all(char::is_alphabetic));
    keys.join(if letters { "" } else { "/" })
}

fn action_label(action: &str) -> Option<&'static str> {
    Some(match action {
        "Resize" => "resize",
        "ScrollDown" | "ScrollUp" => "scroll",
        "PageScrollDown" | "PageScrollUp" => "page",
        "HalfPageScrollDown" | "HalfPageScrollUp" => "half page",
        "ScrollToBottom" | "ScrollToTop" => "jump",
        "EditScrollback" => "edit",
        "SwitchToMode:EnterSearch" => "search",
        "Search" => "next/prev",
        "SearchToggleOption" => "toggle",
        "MoveFocus" => "move",
        "MovePane" => "swap",
        _ => return None,
    })
}

pub fn hints(keymap: &Keymap) -> String {
    match keymap.mode.as_str() {
        "Normal" => keymap
            .bindings
            .iter()
            .find(|b| b.actions.iter().any(|a| a == "SwitchToMode:Tmux"))
            .map(|b| format!("{} prefix", b.key))
            .unwrap_or_default(),
        "Tmux" => PREFIX_GROUPS
            .iter()
            .map(|group| {
                group
                    .iter()
                    .filter_map(|h| {
                        let bound: Vec<&str> = h.keys.iter().copied().filter(|k| is_bound(keymap, k, h.action)).collect();
                        (!bound.is_empty()).then(|| format!("{} {}", join_keys(&bound), h.label))
                    })
                    .collect::<Vec<_>>()
                    .join("  ")
            })
            .filter(|g| !g.is_empty())
            .collect::<Vec<_>>()
            .join(" │ "),
        _ => {
            let mut groups: Vec<(&'static str, Vec<&str>)> = Vec::new();
            for binding in &keymap.bindings {
                let Some(label) = binding.actions.iter().find_map(|a| action_label(a)) else { continue };
                match groups.iter_mut().find(|(l, _)| *l == label) {
                    Some((_, keys)) => keys.push(&binding.key),
                    None => groups.push((label, vec![&binding.key])),
                }
            }
            let mut parts: Vec<String> = groups.iter().map(|(label, keys)| format!("{} {label}", join_keys(keys))).collect();
            parts.push("Esc exit".to_string());
            parts.join("  ")
        }
    }
}

/// 丸いラベルの左端（Nerd Font の left half circle）。前景色をラベルの色にして、バーの背景の上に出す。
pub const CAP_LEFT: &str = "\u{e0b6}";
/// 丸いラベルの右端（Nerd Font の right half circle）。
pub const CAP_RIGHT: &str = "\u{e0b4}";

fn mode_color(mode: &str) -> Rgb {
    match mode {
        "Normal" => PINE,
        "Tmux" => GOLD,
        "Locked" => LOVE,
        "RenameTab" | "RenamePane" => ROSE,
        _ => IRIS,
    }
}

/// 丸いラベル。`color` の端の間に、`text_color` の `text`（前後の空白は呼び出し側で付ける）を `color` の背景で置く。
/// 行の背景（`PANEL`）は、ラベルの前後で塗り直す。
fn pill(color: Rgb, text_color: Rgb, text: &str, bold: bool) -> String {
    let (on, off) = if bold { ("\x1b[1m", "\x1b[22m") } else { ("", "") };
    format!("{}{CAP_LEFT}{}{}{on}{text}{off}{}{}{CAP_RIGHT}\x1b[39m", fg(color), bg(color), fg(text_color), bg(PANEL), fg(color))
}

/// ヒントの 1 つ（`ctrl+b prefix`、`v/- split` など）。キーを明るく、ラベルを控えめにする。見える文字は変えない。
fn style_hint(item: &str) -> String {
    match item.split_once(' ') {
        Some((keys, label)) => format!("{}{keys} {}{label}", fg(TEXT), fg(SUBTLE)),
        None => format!("{}{item}", fg(TEXT)),
    }
}

/// `hints` を切り詰めたあとの文字を、キーとラベルと区切りで塗り分ける（グループは ` │ `、項目は 2 つの空白で区切る）。
fn style_hints(text: &str) -> String {
    let groups: Vec<String> = text.split(" │ ").map(|group| group.split("  ").map(style_hint).collect::<Vec<_>>().join("  ")).collect();
    format!("{}\x1b[39m", groups.join(&format!("{} │ ", fg(MUTED))))
}

/// 狭いときはヒントを右から切り詰める。行全体を `PANEL` で塗り、ちょうど `cols` 桁にする。
/// 左はモードの丸いラベル、右はセッション名の丸いラベルと外から受け取った文字。
#[spec(
    requires: cols >= mode_label(&keymap.mode).width() + 6 + if sanitise(extra).is_empty() { 0 } else { sanitise(extra).width() + 1 },
    ensures: |ref line| [
        strip_ansi(line).width() == cols,
        sanitise(extra).trim().is_empty() || strip_ansi(line).trim_end().ends_with(sanitise(extra).trim()),
    ],
)]
pub fn render(keymap: &Keymap, session: Option<&str>, extra: &str, cols: usize) -> String {
    let label = format!(" {} ", mode_label(&keymap.mode));
    // バッジは `zellij pipe` で誰からでも届くので、ANSI や制御文字を取り除いてから測る
    let extra = sanitise(extra);
    let extra = if extra.is_empty() { String::new() } else { format!(" {extra}") };
    let session = session.map(sanitise);
    let left_w = label.width() + 2;
    let extra_w = extra.width();
    // 左と外から受け取った文字だけで幅を超えるときはセッション名を切る（残りがなければ丸いラベルごと出さない）
    let name = truncate_width(session.as_deref().unwrap_or(""), cols.saturating_sub(left_w + 1 + extra_w + 1 + 4));
    let pill_w = if name.is_empty() { 0 } else { name.width() + 4 };
    let right_w = pill_w + extra_w;
    let hint_text = truncate_width(&hints(keymap), cols.saturating_sub(left_w + 1 + right_w + 1));
    let gap = cols.saturating_sub(left_w + 1 + hint_text.width() + right_w + 1);

    let mut out = bg(PANEL);
    out.push_str(&pill(mode_color(&keymap.mode), BASE, &label, true));
    out.push(' ');
    out.push_str(&style_hints(&hint_text));
    out.push_str(&" ".repeat(gap));
    if !name.is_empty() {
        out.push_str(&pill(CURRENT, IRIS, &format!(" {name} "), false));
    }
    if !extra.is_empty() {
        out.push_str(&format!("{}{extra}\x1b[39m", fg(FOAM)));
    }
    out.push(' ');
    out.push_str("\x1b[0m");
    out
}

impl Draw for Bar {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let (keymap, extra) = (self.keymap(), sanitise(&self.extra()));
        // `render` の `requires` より狭いときは、丸いラベルもヒントも出さず、モード名だけを切り詰めて出す（ペインの幅を超えて折り返さないように）
        let needed = mode_label(&keymap.mode).width() + 6 + if extra.is_empty() { 0 } else { extra.width() + 1 };
        let line = if cols >= needed {
            render(keymap, self.session(), &extra, cols)
        } else {
            paint(&[Seg::new(mode_label(&keymap.mode), Style::BoldFg(mode_color(&keymap.mode)))], cols, Some(PANEL))
        };
        // 2 行以上あるときは最下行に描き、上の行もバーの色で塗る
        let mut lines = vec![blank(cols, Some(PANEL)); rows.saturating_sub(1)];
        lines.push(line);
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::Incoming;
    use zellij_plugin_kit::core::badges::Badges;
    use zellij_plugin_kit::core::event::{Binding, Event};
    use zellij_plugin_kit::core::role::Role;

    fn bind(key: &str, actions: &[&str]) -> Binding {
        Binding { key: key.into(), actions: actions.iter().map(|a| a.to_string()).collect() }
    }

    fn prefix_keymap() -> Keymap {
        let bindings = [
            ("Esc", "SwitchToMode:Normal"),
            ("N", "NewTab"),
            ("W", "SwitchToMode:RenameTab"),
            ("D", "CloseTab"),
            ("b", MESSAGE_PLUGIN_ACTION),
            ("g", MESSAGE_PLUGIN_ACTION),
            ("G", MESSAGE_PLUGIN_ACTION),
            ("O", MESSAGE_PLUGIN_ACTION),
            ("v", "NewPane"),
            ("-", "NewPane"),
            ("h", "MoveFocus"),
            ("j", "MoveFocus"),
            ("k", "MoveFocus"),
            ("l", "MoveFocus"),
            ("z", "ToggleFocusFullscreen"),
            ("x", "CloseFocus"),
            ("w", "LaunchOrFocusPlugin"),
            ("q", "Detach"),
            ("[", "SwitchToMode:Scroll"),
            ("r", "SwitchToMode:Resize"),
        ];
        Keymap { mode: "Tmux".into(), bindings: bindings.iter().map(|(k, a)| bind(k, &[a])).collect() }
    }

    #[test]
    fn prefix_hints_follow_the_actual_bindings() {
        assert_eq!(
            hints(&prefix_keymap()),
            "N new ws  W rename  D close │ b sidebar  g focus  G new worktree  O open worktree │ v/- split  hjkl move  z zoom  x close │ w sessions  q detach  [ scroll  r resize"
        );
        let mut keymap = prefix_keymap();
        keymap.bindings.retain(|b| b.key != "z" && b.key != "D" && b.key != "N" && b.key != "W");
        let text = hints(&keymap);
        assert!(!text.contains("zoom") && !text.contains("D close") && !text.starts_with("N "), "{text}");
        assert!(text.starts_with("b sidebar") && text.contains("v/- split") && text.contains("x close"), "{text}");
        keymap.bindings.retain(|b| b.key != "h" && b.key != "j");
        assert!(hints(&keymap).contains("kl move"), "only the bound keys are listed");
        // サイドバーのキーは、`MessagePlugin` に割り当てたときだけ出る（別の操作に割り当て直したキーは出ない）
        keymap.bindings.retain(|b| b.key != "O");
        keymap.bindings.push(bind("O", &["NewTab"]));
        let text = hints(&keymap);
        assert!(text.contains("G new worktree") && !text.contains("open worktree"), "{text}");
    }

    #[test]
    fn normal_mode_shows_only_the_prefix_key_and_other_modes_their_keys_and_how_to_leave() {
        let normal = Keymap { mode: "Normal".into(), bindings: vec![bind("ctrl+b", &["SwitchToMode:Tmux"])] };
        assert_eq!(hints(&normal), "ctrl+b prefix");
        assert_eq!(hints(&Keymap { mode: "Normal".into(), bindings: vec![] }), "");

        let resize = Keymap {
            mode: "Resize".into(),
            bindings: ["h", "j", "k", "l"].iter().map(|k| bind(k, &["Resize"])).chain([bind("Esc", &["SwitchToMode:Normal"])]).collect(),
        };
        assert_eq!(hints(&resize), "hjkl resize  Esc exit");
        let scroll = Keymap {
            mode: "Scroll".into(),
            bindings: vec![
                bind("j", &["ScrollDown"]),
                bind("k", &["ScrollUp"]),
                bind("d", &["HalfPageScrollDown"]),
                bind("s", &["SwitchToMode:EnterSearch"]),
            ],
        };
        assert_eq!(hints(&scroll), "jk scroll  d half page  s search  Esc exit");
    }

    #[test]
    fn the_mode_names_are_shown_in_capitals_and_a_prefix_is_called_that() {
        for (mode, label) in [
            ("Normal", "NORMAL"),
            ("Tmux", "PREFIX"),
            ("Search", "SEARCH"),
            ("EnterSearch", "SEARCH"),
            ("RenameTab", "RENAME"),
            ("RenamePane", "RENAME"),
            ("Locked", "LOCKED"),
        ] {
            assert_eq!(mode_label(mode), label);
        }
    }

    #[test]
    fn a_wide_bar_has_the_mode_on_the_left_and_the_session_and_extra_on_the_right_and_a_narrow_one_cuts_the_hints() {
        let line = strip_ansi(&render(&prefix_keymap(), Some("g1"), "2● 1!", 160));
        assert!(
            line.starts_with(&format!("{CAP_LEFT} PREFIX {CAP_RIGHT} ")) && line.trim_end().ends_with(&format!("g1 {CAP_RIGHT} 2● 1!")),
            "{line:?}"
        );
        assert_eq!(line.width(), 160);
        let narrow = strip_ansi(&render(&prefix_keymap(), Some("a-long-session-name"), "2●", 40));
        assert!(narrow.width() <= 40 && narrow.trim_end().ends_with("2●") && narrow.contains('…'), "{narrow:?}");
        let tiny = strip_ansi(&render(&prefix_keymap(), Some("日本語のセッション"), "", 24));
        assert_eq!(tiny.width(), 24, "{tiny:?}");
    }

    #[test]
    fn the_whole_row_is_the_panel_colour_and_the_mode_and_session_are_pills() {
        let normal = Keymap { mode: "Normal".into(), bindings: vec![bind("ctrl+b", &["SwitchToMode:Tmux"])] };
        let line = render(&normal, Some("g1"), "2●", 120);
        assert!(line.starts_with(&bg(PANEL)));
        // 全部を戻す SGR は行末だけ。途中で背景が消えない
        assert_eq!(line.matches("\x1b[0m").count(), 1);
        assert!(line.ends_with("\x1b[0m"));
        // モードのラベルは、モードの色の背景に base の太字
        assert!(line.contains(&format!("{}{CAP_LEFT}{}{}\x1b[1m NORMAL \x1b[22m", fg(PINE), bg(PINE), fg(BASE))));
        // セッション名のラベルは CURRENT の背景に iris の文字
        assert!(line.contains(&format!("{}{CAP_LEFT}{}{} g1 ", fg(CURRENT), bg(CURRENT), fg(IRIS))));
        // ヒントはキーが text、ラベルが subtle
        assert!(line.contains(&format!("{}ctrl+b {}prefix", fg(TEXT), fg(SUBTLE))));
        // 見える文字は、塗り分ける前の文字のまま
        assert!(strip_ansi(&line).contains("ctrl+b prefix"));
        let prefix = render(&prefix_keymap(), None, "", 160);
        assert_eq!(strip_ansi(&prefix).trim_end().chars().filter(|c| *c == '│').count(), 3, "the separators of the four groups");
        assert_eq!(strip_ansi(&prefix).matches(CAP_LEFT).count(), 1, "no session, no session pill");
    }

    #[test]
    fn a_bar_narrower_than_the_minimum_never_exceeds_the_pane() {
        let mut bar = Bar::default();
        bar.handle(Event::Mode { session: Some("a-long-session-name".into()), keymap: prefix_keymap() });
        bar.handle(Event::Ext(Incoming::Badges(Badges { source: "agents".into(), bar: "2● 1!".into(), ..Badges::default() })));
        for cols in 0..=20 {
            for rows in [1, 3] {
                let drawn = bar.draw(rows, cols);
                assert_eq!(drawn.len(), rows);
                for line in &drawn {
                    assert!(strip_ansi(line).width() <= cols, "{cols} cols: {line:?}");
                }
            }
        }
        // 日本語のセッション名や、ほかのモードでも
        let mut other = Bar::default();
        other.handle(Event::Mode { session: Some("日本語のセッション".into()), keymap: Keymap { mode: "Locked".into(), bindings: vec![] } });
        for cols in 0..=20 {
            assert!(other.draw(1, cols).iter().all(|line| strip_ansi(line).width() <= cols));
        }
    }

    #[test]
    fn a_session_name_or_a_badge_from_outside_cannot_break_the_width_or_the_background() {
        let hostile = ["a\x1b[0mb", "x\ny", "\ttab\t", "日本語のバッジ", "\x1b]0;t\x07ok\x1b", ""];
        for session in hostile {
            for extra in hostile {
                for cols in [30, 60, 120] {
                    let line = render(&prefix_keymap(), Some(session), extra, cols);
                    let plain = strip_ansi(&line);
                    assert_eq!(plain.width(), cols, "{session:?} {extra:?} at {cols}: {line:?}");
                    assert!(!plain.contains(|c: char| c.is_control()), "{plain:?}");
                    assert_eq!(line.matches('\x1b').count(), line.matches("\x1b[").count(), "only our own escapes: {line:?}");
                    assert_eq!(line.matches("\x1b[0m").count(), 1, "the background is not wiped: {line:?}");
                    assert!(line.starts_with(&bg(PANEL)));
                }
            }
        }
        // Bar の描画（バッジは Incoming で届く）も、幅を超えない
        let mut bar = Bar::default();
        bar.handle(Event::Mode { session: Some("a\x1b[0mb\n".into()), keymap: prefix_keymap() });
        bar.handle(Event::Ext(Incoming::Badges(Badges { source: "x".into(), bar: "1\x1b[0m\n2".into(), ..Badges::default() })));
        for cols in 0..=80 {
            assert!(bar.draw(1, cols).iter().all(|line| strip_ansi(line).width() <= cols && !strip_ansi(line).contains('\n')));
        }
    }

    #[test]
    fn every_row_of_a_taller_bar_is_painted_and_only_the_last_has_the_content() {
        let bar = Bar::default();
        let drawn = bar.draw(3, 40);
        assert_eq!(drawn.len(), 3);
        assert!(drawn.iter().all(|row| row.starts_with(&bg(PANEL)) && strip_ansi(row).width() == 40));
        assert_eq!(strip_ansi(&drawn[0]).trim(), "");
        assert_eq!(strip_ansi(&drawn[1]).trim(), "");
    }
}
