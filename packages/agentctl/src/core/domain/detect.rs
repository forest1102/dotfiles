//! Zellij のペインから Claude を見つけ、画面とタイトルから状態を決める。純粋な関数だけを置く。

use std::str::FromStr;

use agentctl_types::AgentState;
use anodized::spec;
use regex::Regex;
use serde::Deserialize;

use super::pane::PaneInfo;

const DEFAULT_MANIFEST: &str = include_str!("detect.toml");

/// 画面を読む対象: 端末ペインで、終わっておらず、前面のコマンドが Claude のもの。
pub fn is_running_claude(pane: &PaneInfo, names: &[String]) -> bool {
    !pane.is_plugin && !pane.exited && pane.pane_command.as_deref().is_some_and(|command| is_claude_pane(command, names))
}

/// グループを消す前の確認に使う。前面のコマンドが取れなかった端末ペインも、Claude かもしれないので数える。
pub fn may_be_claude(pane: &PaneInfo, names: &[String]) -> bool {
    !pane.is_plugin && !pane.exited && pane.pane_command.as_deref().is_none_or(|command| is_claude_pane(command, names))
}

/// `pane_command`（前面のプロセスの argv を空白でつないだ文字列）の先頭の語の basename が、
/// `names` のどれかなら Claude のペイン。引数は見ない（`vim claude.txt` を誤認しない）。
pub fn is_claude_pane(pane_command: &str, names: &[String]) -> bool {
    let program = pane_command.split_whitespace().next().unwrap_or("");
    let name = program.rsplit('/').next().unwrap_or("");
    names.iter().any(|candidate| candidate == name)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Region {
    OscTitle,
    AfterLastHorizontalRule,
    BottomNonEmptyLines(usize),
    PromptBoxBody,
    LastNonEmptyAbovePromptBox,
    /// herdr と同じく、画面の下の 24 行（それより上の古い出力に当たらないため）。
    WholeRecent,
}

const WHOLE_RECENT_LINES: usize = 24;

impl FromStr for Region {
    type Err = String;

    fn from_str(text: &str) -> Result<Self, String> {
        let bottom = text.strip_prefix("bottom_non_empty_lines(").and_then(|rest| rest.strip_suffix(')'));
        match (text, bottom) {
            ("osc_title", _) => Ok(Self::OscTitle),
            ("after_last_horizontal_rule", _) => Ok(Self::AfterLastHorizontalRule),
            ("prompt_box_body", _) => Ok(Self::PromptBoxBody),
            ("last_non_empty_above_prompt_box", _) => Ok(Self::LastNonEmptyAbovePromptBox),
            ("whole_recent", _) => Ok(Self::WholeRecent),
            (_, Some(n)) => n.parse().map(Self::BottomNonEmptyLines).map_err(|_| format!("invalid line count in region: {text}")),
            _ => Err(format!("unknown region: {text}")),
        }
    }
}

/// herdr と同じく、`─` だけの行か、`─` が 3 つ以上続く行（名前付きの区切りを含む）。
fn is_horizontal_rule(line: &str) -> bool {
    let trimmed = line.trim();
    let run = trimmed.chars().take_while(|&c| c == '─').count();
    run > 0 && (run >= 3 || trimmed.chars().skip(run).all(char::is_whitespace))
}

#[spec(
    ensures: |ref out| match region {
        // 古い出力に当たらないよう、下の 24 行まで。下の n 行は、空でない行が n 以下
        Region::WholeRecent => out.lines().count() <= WHOLE_RECENT_LINES,
        Region::BottomNonEmptyLines(n) => out.lines().filter(|line| !line.trim().is_empty()).count() <= n,
        _ => true,
    },
)]
pub fn region_text(region: Region, title: &str, screen: &str) -> String {
    let lines: Vec<&str> = screen.lines().collect();
    let rules: Vec<usize> = lines.iter().enumerate().filter(|(_, line)| is_horizontal_rule(line)).map(|(index, _)| index).collect();
    match region {
        Region::OscTitle => title.to_string(),
        Region::WholeRecent => lines[lines.len().saturating_sub(WHOLE_RECENT_LINES)..].join("\n"),
        Region::AfterLastHorizontalRule => rules.last().map_or(screen.to_string(), |&last| lines[last + 1..].join("\n")),
        Region::PromptBoxBody => match rules.as_slice() {
            [.., open, close] => lines[open + 1..*close].join("\n"),
            _ => String::new(),
        },
        Region::LastNonEmptyAbovePromptBox => {
            let above = match rules.as_slice() {
                [.., open, _] => &lines[..*open],
                _ => &lines[..],
            };
            above.iter().rev().find(|line| !line.trim().is_empty()).map_or(String::new(), |line| line.to_string())
        }
        Region::BottomNonEmptyLines(n) => {
            let start = lines.iter().enumerate().rev().filter(|(_, line)| !line.trim().is_empty()).take(n).last().map(|(index, _)| index);
            start.map_or(String::new(), |start| lines[start..].join("\n"))
        }
    }
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct RawCond {
    contains: Vec<String>,
    line_regex: Vec<String>,
    regex: Vec<String>,
    any: Vec<RawCond>,
    all: Vec<RawCond>,
    not: Vec<RawCond>,
}

#[derive(Deserialize)]
struct RawRule {
    id: String,
    state: AgentState,
    priority: i64,
    region: String,
    #[serde(flatten)]
    cond: RawCond,
}

#[derive(Deserialize)]
struct RawManifest {
    rules: Vec<RawRule>,
}

#[derive(Debug)]
struct Cond {
    contains: Vec<String>,
    line_regex: Vec<Regex>,
    regex: Vec<Regex>,
    any: Vec<Cond>,
    all: Vec<Cond>,
    not: Vec<Cond>,
}

fn compile(patterns: Vec<String>) -> Result<Vec<Regex>, String> {
    patterns.iter().map(|pattern| Regex::new(pattern).map_err(|error| format!("invalid regex {pattern}: {error}"))).collect()
}

fn compile_all(conds: Vec<RawCond>) -> Result<Vec<Cond>, String> {
    conds.into_iter().map(Cond::try_from).collect()
}

impl TryFrom<RawCond> for Cond {
    type Error = String;

    fn try_from(raw: RawCond) -> Result<Self, String> {
        Ok(Self {
            contains: raw.contains.iter().map(|word| word.to_lowercase()).collect(),
            line_regex: compile(raw.line_regex)?,
            regex: compile(raw.regex)?,
            any: compile_all(raw.any)?,
            all: compile_all(raw.all)?,
            not: compile_all(raw.not)?,
        })
    }
}

impl Cond {
    fn holds(&self, text: &str, lowercase: &str) -> bool {
        self.contains.iter().all(|word| lowercase.contains(word.as_str()))
            && self.regex.iter().all(|re| re.is_match(text))
            && self.line_regex.iter().all(|re| text.lines().any(|line| re.is_match(line)))
            && (self.any.is_empty() || self.any.iter().any(|cond| cond.holds(text, lowercase)))
            && self.all.iter().all(|cond| cond.holds(text, lowercase))
            && !self.not.iter().any(|cond| cond.holds(text, lowercase))
    }
}

#[derive(Debug)]
struct Rule {
    state: AgentState,
    priority: i64,
    region: Region,
    cond: Cond,
}

#[derive(Debug, Deserialize)]
#[serde(try_from = "RawManifest")]
pub struct Manifest {
    rules: Vec<Rule>,
}

impl TryFrom<RawManifest> for Manifest {
    type Error = String;

    fn try_from(raw: RawManifest) -> Result<Self, String> {
        let rules = raw
            .rules
            .into_iter()
            .map(|rule| {
                let region = rule.region.parse().map_err(|error| format!("rule {}: {error}", rule.id))?;
                let cond = Cond::try_from(rule.cond).map_err(|error| format!("rule {}: {error}", rule.id))?;
                Ok(Rule { state: rule.state, priority: rule.priority, region, cond })
            })
            .collect::<Result<_, String>>()?;
        Ok(Self { rules })
    }
}

impl Default for Manifest {
    fn default() -> Self {
        Self::parse(DEFAULT_MANIFEST).expect("the bundled detect.toml is valid")
    }
}

impl Manifest {
    pub fn parse(text: &str) -> Result<Self, String> {
        toml::from_str(text).map_err(|error| error.to_string())
    }

    /// 優先度が最も高い規則に当たった状態。同じ優先度なら先に書いた規則。どれにも当たらなければ `Unknown`。
    pub fn classify(&self, title: &str, screen: &str) -> AgentState {
        let mut best: Option<&Rule> = None;
        for rule in &self.rules {
            let text = region_text(rule.region, title, screen);
            let matched = rule.cond.holds(&text, &text.to_lowercase());
            if matched && best.is_none_or(|current| rule.priority > current.priority) {
                best = Some(rule);
            }
        }
        best.map_or(AgentState::Unknown, |rule| rule.state)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const WORKING_LINE: &str = "✻ Pondering… (3s · esc to interrupt)";
    const FOOTER_LINE: &str = "⏵⏵ accept edits on · esc to interrupt";

    fn names() -> Vec<String> {
        vec!["claude".into()]
    }

    #[test]
    fn classification_never_fails_on_odd_screens() {
        let manifest = Manifest::default();
        for screen in ["", "\n\n\n", "──────", "──────\n──────", "❯", "─", "\u{0}", &"x\n".repeat(200)]
        {
            for title in ["", "⠋", "✳ x"] {
                let _ = manifest.classify(title, screen);
            }
        }
    }

    #[test]
    fn lines_above_the_bottom_twelve_do_not_change_a_rule_that_reads_only_the_bottom() {
        let manifest = Manifest::parse(
            r#"
            [[rules]]
            id = "bottom"
            state = "working"
            priority = 1
            region = "bottom_non_empty_lines(12)"
            any = [{ line_regex = ['esc to interrupt'] }, { line_regex = ['…\s*$'] }]
        "#,
        )
        .unwrap();
        let filler: Vec<String> = (0..12).map(|i| format!("row {i}")).collect();
        let quiet = filler.join("\n");
        let busy = format!("{}\n{WORKING_LINE}", filler[1..].join("\n"));
        for above in ["", "esc to interrupt", "thinking…\nmore\n"] {
            assert_eq!(manifest.classify("", &format!("{above}\n{quiet}")), AgentState::Unknown, "{above:?}");
            assert_eq!(manifest.classify("", &format!("{above}\n{busy}")), AgentState::Working, "{above:?}");
        }
    }

    #[test]
    fn the_rule_with_the_higher_priority_wins_and_at_equal_priority_the_one_written_first() {
        let rule = |id: &str, state: &str, priority: i64| {
            format!("[[rules]]\nid = \"{id}\"\nstate = \"{state}\"\npriority = {priority}\nregion = \"whole_recent\"\ncontains = [\"x\"]\n")
        };
        let classify = |first: (&str, i64), second: (&str, i64)| {
            Manifest::parse(&format!("{}{}", rule("a", first.0, first.1), rule("b", second.0, second.1))).unwrap().classify("", "x")
        };

        assert_eq!(classify(("blocked", 10), ("idle", 5)), AgentState::Blocked);
        assert_eq!(classify(("blocked", 5), ("idle", 10)), AgentState::Idle);
        assert_eq!(classify(("blocked", 5), ("idle", 5)), AgentState::Blocked, "the first one at a tie");
        assert_eq!(classify(("idle", 5), ("blocked", 5)), AgentState::Idle);
        assert_eq!(classify(("working", 0), ("idle", 1999)), AgentState::Idle);
    }

    #[test]
    fn only_the_first_word_of_the_command_decides_whether_it_is_claude() {
        assert!(is_claude_pane("/a/b/claude --x", &names()));
        assert!(is_claude_pane("claude", &names()));
        assert!(!is_claude_pane("vim claude.txt", &names()));
        assert!(!is_claude_pane("sleep 200", &names()));
        assert!(!is_claude_pane("", &names()));
        assert!(is_claude_pane("sleep 200", &["sleep".to_string()]));
    }

    #[test]
    fn only_the_bottom_24_lines_count_and_the_ported_herdr_rules_are_present() {
        let manifest = Manifest::default();
        let filler: Vec<String> = (0..30).map(|i| format!("row {i}")).collect();
        // 24 行より上にある許可の確認は、見ない
        let old = format!("Do you want to proceed?\n❯ 1. Yes\n{}", filler.join("\n"));
        assert_eq!(manifest.classify("", &old), AgentState::Unknown);
        assert_eq!(manifest.classify("", &format!("{}\nDo you want to proceed?\n❯ 1. Yes", filler.join("\n"))), AgentState::Blocked);

        let box_with = |above: &str| format!("{above}\n──────────\n❯ \n──────────");
        assert_eq!(manifest.classify("", &box_with("* Waiting for 2 background agents to finish")), AgentState::Working);
        let elicitation = "MCP server \"tool\" requests your input\n❯ Accept\n  Decline\nEsc to cancel";
        assert_eq!(manifest.classify("", elicitation), AgentState::Blocked);
        assert_eq!(manifest.classify("", "Run a dynamic workflow?\nEsc to cancel"), AgentState::Blocked);
    }

    #[test]
    fn the_bundled_manifest_loads_and_a_broken_one_is_rejected_with_the_rule_name() {
        Manifest::default();
        let broken = Manifest::parse("[[rules]]\nid = \"x\"\nstate = \"idle\"\npriority = 1\nregion = \"nowhere\"\n").unwrap_err();
        assert!(broken.contains("rule x") && broken.contains("nowhere"), "{broken}");
        let bad_regex =
            Manifest::parse("[[rules]]\nid = \"y\"\nstate = \"idle\"\npriority = 1\nregion = \"osc_title\"\nregex = ['(']\n").unwrap_err();
        assert!(bad_regex.contains("rule y"), "{bad_regex}");
    }

    // 以下は、実物ではなく規則から作った短い画面で、条件の組み合わせを確かめる。

    #[test]
    fn only_a_line_of_three_or_more_rule_characters_or_a_lone_one_is_a_horizontal_rule() {
        // 空行や、`─` で始まるだけの行は区切りではない
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "", "a\n\nb"), "a\n\nb");
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "", "a\n─x\nb\n──x\nc"), "a\n─x\nb\n──x\nc");
        // 1 つだけでも、その行に他の文字がなければ区切り
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "", "a\n─  \nb"), "b");
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "", "a\n───x\nb"), "b");
    }

    #[test]
    fn each_region_picks_the_lines_the_rules_name() {
        let screen = "top\n──────\nbody 1\nbody 2\n──────\nfooter";
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "t", screen), "footer");
        assert_eq!(region_text(Region::PromptBoxBody, "t", screen), "body 1\nbody 2");
        assert_eq!(region_text(Region::BottomNonEmptyLines(2), "t", "x\na\n\nb\n\n"), "a\n\nb\n");
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "t", "no rule\nhere"), "no rule\nhere");
        // 名前付きの区切りも区切りで、文の途中の `─` は区切りではない
        assert_eq!(region_text(Region::AfterLastHorizontalRule, "t", "a\n─── name ───\nb\nx ─── y\nc"), "b\nx ─── y\nc");
        assert_eq!(region_text(Region::OscTitle, "t", screen), "t");
        assert_eq!(region_text(Region::PromptBoxBody, "", "──────\nonly one rule"), "");
    }

    #[test]
    fn each_state_is_reachable_and_the_transcript_viewer_is_unknown() {
        let manifest = Manifest::default();
        let box_with = |body: &str| format!("old output\n──────────\n{body}\n──────────\n  ? for shortcuts");
        let cases = [
            ("", box_with("❯ hello"), AgentState::Idle),
            ("", format!("{WORKING_LINE}\n{}", box_with("❯")), AgentState::Working),
            ("", format!("{}\n{FOOTER_LINE}", box_with("❯")), AgentState::Working),
            ("⠋ task", box_with("❯ hello"), AgentState::Working),
            ("✳ task", "nothing here".to_string(), AgentState::Idle),
            ("", "Do you want to proceed?\n❯ 1. Yes\n  2. No".to_string(), AgentState::Blocked),
            ("", "Enter to select · ↑/↓ to navigate · Esc to cancel".replace("Enter", "──────\nEnter"), AgentState::Blocked),
            ("", "Showing detailed transcript · ctrl+o to toggle".to_string(), AgentState::Unknown),
            ("", "just a shell $ ".to_string(), AgentState::Unknown),
        ];
        for (title, screen, expected) in cases {
            assert_eq!(manifest.classify(title, &screen), expected, "{title:?} {screen:?}");
        }
    }

    #[test]
    fn the_idle_prompt_box_outranks_a_permission_prompt_and_a_working_title_outranks_both() {
        let manifest = Manifest::default();
        // 入力欄の `❯`（待機、950）と許可の確認（blocked、850）が同時にあれば、優先度の高い待機になる
        let screen = "Do you want to proceed?\n❯ 1. Yes\n  2. No\n──────────\n❯ \n──────────";
        assert_eq!(manifest.classify("", screen), AgentState::Idle);
        // 作業中のタイトルはどちらにも勝つ
        assert_eq!(manifest.classify("◐ busy", screen), AgentState::Working);
    }

    // ---- 実物の画面 ----

    const IDLE: &str = include_str!("../../../tests/fixtures/screens/idle.txt");

    #[test]
    fn a_real_idle_claude_screen_is_idle_whatever_the_pane_title_says() {
        let manifest = Manifest::default();
        // 画面だけで決まること。コマンドのペインではタイトルが起動のコマンドになり、タイトルの規則は当たらない
        for title in ["", "agentctl run-claude --cwd /x", "zsh", "✳ Claude Code"] {
            assert_eq!(manifest.classify(title, IDLE), AgentState::Idle, "title {title:?}");
        }
    }

    #[test]
    fn the_idle_screen_stays_idle_when_only_the_bottom_of_it_is_visible_and_a_shell_is_not_idle() {
        let manifest = Manifest::default();
        let lines: Vec<&str> = IDLE.lines().collect();
        // 下の 5 行（入力欄と、その上下）が残っていれば、上が消えても待機中
        let bottom = lines[lines.len() - 5..].join("\n");
        assert_eq!(manifest.classify("", &bottom), AgentState::Idle);
        // 入力欄が見えなければ、判定しない（シェルの画面などを待機中にしない）
        assert_eq!(manifest.classify("", "user@host ~ % ls\nREADME.md"), AgentState::Unknown);
    }
}
