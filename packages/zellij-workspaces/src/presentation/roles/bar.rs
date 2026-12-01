use anodized::spec;
use unicode_width::UnicodeWidthStr;

use zellij_plugin_kit::core::event::Keymap;
use zellij_plugin_kit::presentation::text::{strip_ansi, truncate_width};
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

const PREFIX_GROUPS: [&[Hint]; 3] = [
    &[hint(&["N"], "new ws", "NewTab"), hint(&["W"], "rename", "SwitchToMode:RenameTab"), hint(&["D"], "close", "CloseTab")],
    &[
        hint(&["v", "-"], "split", "NewPane"),
        hint(&["h", "j", "k", "l"], "move", "MoveFocus"),
        hint(&["z"], "zoom", "ToggleFocusFullscreen"),
        hint(&["x"], "close", "CloseFocus"),
    ],
    &[
        hint(&["w"], "groups", "LaunchOrFocusPlugin"),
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

/// rose-pine のパレット（zellij.nix のテーマと同じ値）
type Rgb = (u8, u8, u8);
const LOVE: Rgb = (235, 111, 146);
const GOLD: Rgb = (246, 193, 119);
const ROSE: Rgb = (235, 188, 186);
const PINE: Rgb = (49, 116, 143);
const FOAM: Rgb = (156, 207, 216);
const IRIS: Rgb = (196, 167, 231);
const MUTED: Rgb = (110, 106, 134);
const TEXT: Rgb = (224, 222, 244);
const BASE: Rgb = (25, 23, 36);

fn fg((r, g, b): Rgb) -> String {
    format!("\x1b[38;2;{r};{g};{b}m")
}

fn bg((r, g, b): Rgb) -> String {
    format!("\x1b[48;2;{r};{g};{b}m")
}

fn mode_color(mode: &str) -> Rgb {
    match mode {
        "Normal" => PINE,
        "Tmux" => GOLD,
        "Locked" => LOVE,
        "RenameTab" | "RenamePane" => ROSE,
        _ => IRIS,
    }
}

/// 狭いときはヒントを右から切り詰める。
#[spec(
    requires: cols >= mode_label(&keymap.mode).width() + 4 + if extra.is_empty() { 0 } else { extra.width() + 1 },
    ensures: |ref line| [
        strip_ansi(line).width() <= cols,
        extra.trim().is_empty() || strip_ansi(line).trim_end().ends_with(extra.trim()),
    ],
)]
pub fn render(keymap: &Keymap, session: Option<&str>, extra: &str, cols: usize) -> String {
    let left = format!(" {} ", mode_label(&keymap.mode));
    let extra = if extra.is_empty() { String::new() } else { format!(" {extra}") };
    let left_w = left.width();
    let extra_w = extra.width();
    // 左と外から受け取った文字だけで幅を超えるときはセッション名を切る
    let name = truncate_width(session.unwrap_or(""), cols.saturating_sub(left_w + 2 + extra_w));
    let right_w = name.width() + extra_w;
    let hint_text = truncate_width(&hints(keymap), cols.saturating_sub(left_w + 1 + right_w + 1));
    let gap = cols.saturating_sub(left_w + 1 + hint_text.width() + right_w + 1);

    let mut out = format!("{}{}\x1b[1m{left}\x1b[0m ", bg(mode_color(&keymap.mode)), fg(BASE));
    for (i, piece) in hint_text.split(" │ ").enumerate() {
        if i > 0 {
            out.push_str(&format!("{} │ ", fg(MUTED)));
        }
        out.push_str(&format!("{}{piece}", fg(TEXT)));
    }
    out.push_str("\x1b[0m");
    out.push_str(&" ".repeat(gap));
    out.push_str(&format!("{}{name}\x1b[0m", fg(IRIS)));
    if !extra.is_empty() {
        out.push_str(&format!("{}{extra}\x1b[0m", fg(FOAM)));
    }
    out.push(' ');
    out
}

impl Draw for Bar {
    fn draw(&self, rows: usize, cols: usize) -> Vec<String> {
        let line = render(self.keymap(), self.session(), &self.extra(), cols);
        // 2 行以上あるときは最下行に描く
        let mut lines = vec![String::new(); rows.saturating_sub(1)];
        lines.push(line);
        lines
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use zellij_plugin_kit::core::event::Binding;

    fn bind(key: &str, actions: &[&str]) -> Binding {
        Binding { key: key.into(), actions: actions.iter().map(|a| a.to_string()).collect() }
    }

    fn prefix_keymap() -> Keymap {
        let bindings = [
            ("Esc", "SwitchToMode:Normal"),
            ("N", "NewTab"),
            ("W", "SwitchToMode:RenameTab"),
            ("D", "CloseTab"),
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
            "N new ws  W rename  D close │ v/- split  hjkl move  z zoom  x close │ w groups  q detach  [ scroll  r resize"
        );
        let mut keymap = prefix_keymap();
        keymap.bindings.retain(|b| b.key != "z" && b.key != "D" && b.key != "N" && b.key != "W");
        let text = hints(&keymap);
        assert!(!text.contains("zoom") && !text.contains("D close") && !text.starts_with("N "), "{text}");
        assert!(text.starts_with("v/- split") && text.contains("x close"), "{text}");
        keymap.bindings.retain(|b| b.key != "h" && b.key != "j");
        assert!(hints(&keymap).contains("kl move"), "only the bound keys are listed");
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
        assert!(line.trim_start().starts_with("PREFIX") && line.trim_end().ends_with("g1 2● 1!"), "{line:?}");
        assert_eq!(line.width(), 160);
        let narrow = strip_ansi(&render(&prefix_keymap(), Some("a-long-session-name"), "2●", 40));
        assert!(narrow.width() <= 40 && narrow.trim_end().ends_with("2●") && narrow.contains('…'), "{narrow:?}");
        let tiny = strip_ansi(&render(&prefix_keymap(), Some("日本語のセッション"), "", 24));
        assert!(tiny.width() <= 24, "{tiny:?}");
    }
}
