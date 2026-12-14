//! Claude の一覧の問い合わせ（Zellij に 2 段で問い、答えがそろったら `Observation` の一覧にする）。純粋な状態の遷移だけを置く。
//!
//! 1 段目は、生きているセッションごとの `list-panes`。その答えから Claude のペインを選び、2 段目はそのペインごとの `dump-screen`。
//! 読めなかったセッションやペインは外し、全体は失敗にしない。1 段目がすべて失敗したときだけ、失敗として返す。
//! 答えは `Cmd` の世代（`generation`）で今の問い合わせのものと突き合わせ、古い世代の答えは捨てる。
//! 1 つの問いの時間切れは、問いのプロセスそのものに付ける（`Cmd` の argv が `timeout` で包む）。時間切れは失敗として届く。
//! それでも答えが来ないままの問い合わせは、最後の保険として `expire` で締める（答えのない問いを失敗とみなし、答えのあった分で先へ進む）。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use super::agents::Observation;
use super::cmd::Cmd;
use super::detect::Manifest;
use super::pane::{is_running_claude, PaneInfo};

/// 組み込みの規則。正規表現の組み立てを問い合わせごとにやり直さない。
static MANIFEST: LazyLock<Manifest> = LazyLock::new(Manifest::default);

/// 時間切れで打ち切られた問いの終了コード（`timeout` の 124、`-k` で kill した 137）。
/// kit は失敗の理由を、stderr があれば `exit <code>: <stderr の最初の行>`、なければ `failed (exit <code>)` にする。`timeout` は、どちらの場合も stderr に何も出さない。
const TIMEOUT_CODES: [&str; 4] = ["failed (exit 124)", "failed (exit 137)", "exit 124:", "exit 137:"];

/// `timeout` が PATH に無いときの理由（Zellij が、見つからない命令を `exit 2: failed to start command: No such file or directory` にする）。
/// 権限など、ほかの理由で起動できなかったときは、`timeout` が無いとは限らないので、元の理由を残す。
const NOT_FOUND: &str = "exit 2: failed to start command: No such file or directory";

/// 失敗の理由。時間切れで打ち切られたときは `timed out`、`timeout` が PATH に無いときは `timeout not found`。
/// 終了コードだけで見分けるので、Zellij 自身が 124 を返した場合も `timed out` と読まれる。
fn reason(error: String) -> String {
    if TIMEOUT_CODES.iter().any(|code| error.starts_with(code)) {
        "timed out".to_string()
    } else if error.starts_with(NOT_FOUND) {
        "timeout not found".to_string()
    } else {
        error
    }
}

#[derive(Debug)]
enum Stage {
    /// 1 段目。まだ答えのないセッションと、答えのあったセッションごとの結果。
    Panes { waiting: BTreeSet<String>, listed: BTreeMap<String, Result<Vec<PaneInfo>, String>> },
    /// 2 段目。まだ答えのない Claude のペインと、選んだペイン、画面を読めたペイン。
    Screens { waiting: BTreeSet<(String, u32)>, panes: BTreeMap<(String, u32), PaneInfo>, seen: Vec<Observation> },
}

/// 答え待ちの問い合わせ 1 回分。
#[derive(Debug)]
pub struct Survey {
    generation: u64,
    /// 今の段（1 段目か 2 段目）を始めた時刻（UNIX ミリ秒）。段ごとの上限（`IN_FLIGHT_SECS`）の起点。
    started_ms: u64,
    stage: Stage,
}

/// `Survey::start` の結果。
#[derive(Debug)]
pub enum Started {
    /// 1 段目の問いを出す。
    Asking(Survey, Vec<Cmd>),
    /// 問うセッションがない。空の一覧で終わる。
    Done(Vec<Observation>),
}

/// 答えを 1 つ受け取った結果。
#[derive(Debug, PartialEq, Eq)]
pub enum Answer {
    /// まだ答えを待っている（今の問い合わせのものでない答えも、ここ）。
    Waiting,
    /// 次の段の問い。
    Ask(Vec<Cmd>),
    /// 答えがそろった。`Err` は 1 段目がすべて失敗したときの理由。
    Done(Result<Vec<Observation>, String>),
}

impl Survey {
    /// `sessions`（生きているセッション）の 1 段目を始める。
    pub fn start(generation: u64, started_ms: u64, sessions: impl IntoIterator<Item = String>) -> Started {
        let waiting: BTreeSet<String> = sessions.into_iter().collect();
        if waiting.is_empty() {
            return Started::Done(Vec::new());
        }
        let survey = Self { generation, started_ms, stage: Stage::Panes { waiting, listed: BTreeMap::new() } };
        let asks = survey.outstanding();
        Started::Asking(survey, asks)
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// 今の段を始めた時刻（UNIX ミリ秒）。2 段目へ進んだときは、そのときの時刻になる。
    pub fn started_ms(&self) -> u64 {
        self.started_ms
    }

    /// まだ答えのない問い。
    pub fn outstanding(&self) -> Vec<Cmd> {
        let generation = self.generation;
        match &self.stage {
            Stage::Panes { waiting, .. } => waiting.iter().map(|session| Cmd::ListPanes { session: session.clone(), generation }).collect(),
            Stage::Screens { waiting, .. } => {
                waiting.iter().map(|(session, pane_id)| Cmd::DumpScreen { session: session.clone(), pane_id: *pane_id, generation }).collect()
            }
        }
    }

    /// 上限を過ぎた。答えのない問いを失敗とみなして締める。返すのは、そのあとの答え（1 段目なら答えのあったセッションで 2 段目の問い、
    /// 2 段目ならそろった分の一覧）。2 段目へ進んだときは、上限を `now_ms` から数え直す。
    pub fn expire(&mut self, now_ms: u64) -> Answer {
        self.started_ms = now_ms;
        let in_first_stage = matches!(self.stage, Stage::Panes { .. });
        if in_first_stage {
            if let Stage::Panes { waiting, listed } = &mut self.stage {
                for session in std::mem::take(waiting) {
                    listed.insert(session, Err("timed out".to_string()));
                }
            }
            self.panes_listed(now_ms)
        } else if let Stage::Screens { waiting, seen, .. } = &mut self.stage {
            waiting.clear();
            Answer::Done(Ok(Self::sorted(std::mem::take(seen))))
        } else {
            Answer::Waiting
        }
    }

    fn sorted(mut seen: Vec<Observation>) -> Vec<Observation> {
        seen.sort_by(|a, b| (&a.zellij_session, a.tab_id, a.pane_id).cmp(&(&b.zellij_session, b.tab_id, b.pane_id)));
        seen
    }

    /// `cmd` の答えを取り込む。
    /// 2 段目へ進むときは、段ごとの上限の起点を `now_ms` にする。
    pub fn answer(&mut self, cmd: &Cmd, result: Result<String, String>, now_ms: u64) -> Answer {
        match (cmd, &mut self.stage) {
            (Cmd::ListPanes { session, generation }, Stage::Panes { waiting, listed }) if *generation == self.generation => {
                if !waiting.remove(session) {
                    return Answer::Waiting;
                }
                let panes = result.map_err(reason).and_then(|json| {
                    serde_json::from_str::<Vec<PaneInfo>>(&json).map_err(|error| format!("failed to read the panes of {session}: {error}"))
                });
                listed.insert(session.clone(), panes);
                if waiting.is_empty() {
                    return self.panes_listed(now_ms);
                }
                Answer::Waiting
            }
            (Cmd::DumpScreen { session, pane_id, generation }, Stage::Screens { waiting, panes, seen }) if *generation == self.generation => {
                let key = (session.clone(), *pane_id);
                if !waiting.remove(&key) {
                    return Answer::Waiting;
                }
                if let (Ok(screen), Some(pane)) = (result, panes.get(&key)) {
                    let detection = MANIFEST.detect(&pane.title, &screen);
                    seen.push(Observation {
                        zellij_session: session.clone(),
                        tab_id: pane.tab_id,
                        tab_name: pane.tab_name.clone(),
                        pane_id: pane.id,
                        cwd: pane.pane_cwd.clone().unwrap_or_default(),
                        state: detection.state,
                        title: pane.title.clone(),
                        evidence: detection.evidence,
                        held: false,
                    });
                }
                if waiting.is_empty() {
                    return Answer::Done(Ok(Self::sorted(std::mem::take(seen))));
                }
                Answer::Waiting
            }
            _ => Answer::Waiting,
        }
    }

    /// 1 段目がそろった。Claude のペインがあれば、画面を問う 2 段目へ進む。
    fn panes_listed(&mut self, now_ms: u64) -> Answer {
        let Stage::Panes { listed, .. } = &mut self.stage else { return Answer::Waiting };
        let listed = std::mem::take(listed);
        let first_error = listed.iter().find_map(|(session, panes)| panes.as_ref().err().map(|reason| (session, reason)));
        if let Some((session, reason)) = first_error.filter(|_| listed.values().all(Result::is_err)) {
            return Answer::Done(Err(format!("zellij list-panes in {session}: {reason}")));
        }
        let panes: BTreeMap<(String, u32), PaneInfo> = listed
            .into_iter()
            .filter_map(|(session, panes)| panes.ok().map(|panes| (session, panes)))
            .flat_map(|(session, panes)| panes.into_iter().filter(is_running_claude).map(move |pane| ((session.clone(), pane.id), pane)))
            .collect();
        if panes.is_empty() {
            return Answer::Done(Ok(Vec::new()));
        }
        self.started_ms = now_ms;
        self.stage = Stage::Screens { waiting: panes.keys().cloned().collect(), panes, seen: Vec::new() };
        Answer::Ask(self.outstanding())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::agents::AgentState;

    const IDLE: &str = "old\n──────────\n❯ \n──────────\n  ? for shortcuts";
    const WORKING: &str = "✻ Pondering… (3s · esc to interrupt)\n──────────\n❯ \n──────────\n";
    const BLOCKED: &str = "Do you want to proceed?\n❯ 1. Yes\n  2. No\n";

    /// 答えが届いた時刻は、テストごとに決める必要がなければ 6 秒。
    fn answer(survey: &mut Survey, cmd: &Cmd, result: Result<String, String>) -> Answer {
        survey.answer(cmd, result, 6_000)
    }

    fn start(sessions: &[&str]) -> (Survey, Vec<Cmd>) {
        match Survey::start(1, 5_000, sessions.iter().map(|s| s.to_string())) {
            Started::Asking(survey, asks) => (survey, asks),
            Started::Done(_) => panic!("asks"),
        }
    }

    fn list_panes(session: &str) -> Cmd {
        Cmd::ListPanes { session: session.into(), generation: 1 }
    }

    fn dump(session: &str, pane_id: u32) -> Cmd {
        Cmd::DumpScreen { session: session.into(), pane_id, generation: 1 }
    }

    /// `zellij action list-panes --all --json` の出力。`(id, tab_id, command)` が端末ペイン。
    fn panes_json(panes: &[(u32, u64, &str)]) -> String {
        let items: Vec<String> = panes
            .iter()
            .map(|(id, tab, command)| {
                format!(
                    r#"{{"id":{id},"is_plugin":false,"title":"t{id}","pane_command":"{command}","pane_cwd":"/w/p{id}","tab_id":{tab},"tab_name":"tab{tab}","exited":false}}"#
                )
            })
            .collect();
        format!("[{}]", items.join(","))
    }

    #[test]
    fn the_first_stage_asks_every_live_session_for_its_panes_once_in_the_order_of_the_names() {
        let (survey, asks) = start(&["work", "alpha", "work"]);
        assert_eq!(asks, [list_panes("alpha"), list_panes("work")]);
        assert_eq!((survey.generation(), survey.started_ms()), (1, 5_000));
        assert_eq!(survey.outstanding(), asks);
    }

    #[test]
    fn the_second_stage_asks_for_the_screen_of_each_claude_pane_only() {
        let (mut survey, _) = start(&["a", "b"]);
        let json = panes_json(&[(1, 1, "zsh"), (2, 1, "/nix/store/x/bin/claude --continue"), (3, 2, "vim claude.txt")]);
        assert_eq!(answer(&mut survey, &list_panes("a"), Ok(json)), Answer::Waiting, "b has not answered yet");
        let plugin = r#"[{"id":9,"is_plugin":true,"pane_command":"claude"},{"id":8,"exited":true,"pane_command":"claude"},{"id":7,"pane_command":"claude"}]"#;
        let asked = answer(&mut survey, &list_panes("b"), Ok(plugin.into()));
        assert_eq!(asked, Answer::Ask(vec![dump("a", 2), dump("b", 7)]), "a terminal that has not finished, whose first word is claude");
        assert_eq!(survey.outstanding(), [dump("a", 2), dump("b", 7)]);
    }

    #[test]
    fn once_every_answer_is_in_the_list_has_the_state_title_and_place_of_each_pane_ordered_by_session_tab_and_pane() {
        let (mut survey, _) = start(&["work", "alpha"]);
        answer(&mut survey, &list_panes("work"), Ok(panes_json(&[(5, 1, "claude"), (1, 2, "claude"), (2, 1, "claude")])));
        answer(&mut survey, &list_panes("alpha"), Ok(panes_json(&[(9, 3, "claude")])));

        // 答えは、問いの順とは関係なく、どの順で届いてもよい
        assert_eq!(answer(&mut survey, &dump("work", 2), Ok(BLOCKED.into())), Answer::Waiting);
        assert_eq!(answer(&mut survey, &dump("alpha", 9), Ok(IDLE.into())), Answer::Waiting);
        assert_eq!(answer(&mut survey, &dump("work", 1), Ok(WORKING.into())), Answer::Waiting);
        let Answer::Done(Ok(found)) = answer(&mut survey, &dump("work", 5), Ok("$ ".into())) else { panic!("done") };

        let order: Vec<(&str, u64, u32, AgentState)> =
            found.iter().map(|o| (o.zellij_session.as_str(), o.tab_id, o.pane_id, o.state)).collect();
        assert_eq!(
            order,
            [
                ("alpha", 3, 9, AgentState::Idle),
                ("work", 1, 2, AgentState::Blocked),
                // どの規則にも当たらない Claude のペインは、herdr と同じく待機中（画面の証拠はない）
                ("work", 1, 5, AgentState::Idle),
                ("work", 2, 1, AgentState::Working)
            ]
        );
        assert_eq!(found[2].evidence, crate::core::detect::Evidence::Plain);
        assert_eq!((found[0].tab_name.as_str(), found[0].title.as_str(), found[0].cwd.as_path()), ("tab3", "t9", "/w/p9".as_ref()));
    }

    #[test]
    fn a_session_whose_panes_cannot_be_read_or_parsed_is_left_out_and_the_rest_is_listed() {
        let (mut survey, _) = start(&["a", "b", "c"]);
        answer(&mut survey, &list_panes("a"), Err("exit 1: no such session".into()));
        answer(&mut survey, &list_panes("b"), Ok("not json".into()));
        let asked = answer(&mut survey, &list_panes("c"), Ok(panes_json(&[(1, 1, "claude")])));
        assert_eq!(asked, Answer::Ask(vec![dump("c", 1)]));
        let Answer::Done(Ok(found)) = answer(&mut survey, &dump("c", 1), Ok(IDLE.into())) else { panic!("done") };
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn a_pane_whose_screen_cannot_be_read_is_left_out_and_the_rest_is_listed() {
        let (mut survey, _) = start(&["a"]);
        answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude"), (2, 1, "claude")])));
        assert_eq!(answer(&mut survey, &dump("a", 1), Err("exit 1: gone".into())), Answer::Waiting);
        let Answer::Done(Ok(found)) = answer(&mut survey, &dump("a", 2), Ok(IDLE.into())) else { panic!("done") };
        assert_eq!(found.iter().map(|o| o.pane_id).collect::<Vec<_>>(), [2]);

        let (mut survey, _) = start(&["a"]);
        answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude")])));
        assert_eq!(answer(&mut survey, &dump("a", 1), Err("exit 1: gone".into())), Answer::Done(Ok(Vec::new())), "no pane read is an empty list, not a failure");
    }

    #[test]
    fn with_no_claude_pane_the_list_is_empty_at_once_without_asking_for_a_screen() {
        let (mut survey, _) = start(&["a"]);
        assert_eq!(answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "zsh")]))), Answer::Done(Ok(Vec::new())));
    }

    #[test]
    fn when_every_session_fails_the_survey_fails_with_the_first_reason_naming_zellij_and_the_session() {
        let (mut survey, _) = start(&["b", "a"]);
        assert_eq!(answer(&mut survey, &list_panes("b"), Err("exit 1: second".into())), Answer::Waiting);
        assert_eq!(
            answer(&mut survey, &list_panes("a"), Err("exit 1: first".into())),
            Answer::Done(Err("zellij list-panes in a: exit 1: first".into())),
            "the first session by name, naming the session, whatever order the answers came in"
        );
    }

    #[test]
    fn an_answer_of_another_generation_or_for_a_question_not_asked_is_dropped() {
        let (mut survey, _) = start(&["a"]);
        let stale = Cmd::ListPanes { session: "a".into(), generation: 0 };
        assert_eq!(answer(&mut survey, &stale, Ok(panes_json(&[(1, 1, "claude")]))), Answer::Waiting);
        assert_eq!(survey.outstanding(), [list_panes("a")], "the question is still open");
        assert_eq!(answer(&mut survey, &list_panes("zzz"), Ok("[]".into())), Answer::Waiting, "a session that was not asked");
        // 2 段目の問いを、1 段目のうちに答えても取り込まない
        assert_eq!(answer(&mut survey, &dump("a", 1), Ok(IDLE.into())), Answer::Waiting);

        assert_eq!(answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude")]))), Answer::Ask(vec![dump("a", 1)]));
        let late = Cmd::DumpScreen { session: "a".into(), pane_id: 1, generation: 2 };
        assert_eq!(answer(&mut survey, &late, Ok(IDLE.into())), Answer::Waiting);
        assert_eq!(answer(&mut survey, &list_panes("a"), Ok("[]".into())), Answer::Waiting, "a first-stage answer after the second stage began");
        assert_eq!(survey.outstanding(), [dump("a", 1)]);
        let Answer::Done(Ok(found)) = answer(&mut survey, &dump("a", 1), Ok(IDLE.into())) else { panic!("done") };
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn the_second_stage_has_its_own_limit_counted_from_the_moment_it_began() {
        let (mut survey, _) = start(&["a", "b"]);
        assert_eq!(survey.started_ms(), 5_000);
        survey.answer(&list_panes("a"), Ok(panes_json(&[(1, 1, "claude")])), 6_000);
        assert_eq!(survey.started_ms(), 5_000, "still the first stage");
        survey.answer(&list_panes("b"), Err("failed (exit 137)".into()), 10_900);
        assert_eq!(survey.started_ms(), 10_900, "the second stage began when the last answer came");
    }

    #[test]
    fn no_session_to_ask_is_an_empty_list_at_once() {
        assert!(matches!(Survey::start(1, 0, Vec::new()), Started::Done(list) if list.is_empty()));
    }

    #[test]
    fn a_failure_from_the_timeout_wrapper_is_read_as_timed_out_and_any_other_failure_keeps_its_reason() {
        // `timeout` は stderr に何も出さないので、kit は `failed (exit <code>)` にする。stderr があれば `exit <code>: …`
        for code in ["failed (exit 124)", "failed (exit 137)", "exit 124: ", "exit 137: Killed"] {
            let (mut survey, _) = start(&["a"]);
            assert_eq!(answer(&mut survey, &list_panes("a"), Err(code.into())), Answer::Done(Err("zellij list-panes in a: timed out".into())), "{code}");
        }
        let (mut survey, _) = start(&["a"]);
        assert_eq!(
            answer(&mut survey, &list_panes("a"), Err("exit 1: exit 124: nope".into())),
            Answer::Done(Err("zellij list-panes in a: exit 1: exit 124: nope".into()))
        );
    }

    #[test]
    fn only_a_timeout_that_is_not_found_is_read_as_a_missing_timeout() {
        let (mut survey, _) = start(&["a"]);
        let error = "exit 2: failed to start command: No such file or directory";
        assert_eq!(answer(&mut survey, &list_panes("a"), Err(error.into())), Answer::Done(Err("zellij list-panes in a: timeout not found".into())));
    }

    #[test]
    fn a_failure_next_to_the_timeout_ones_keeps_its_reason() {
        // 終了コードが違うもの、シグナルで終わったもの、起動できなかったが見つからないのではないものは、元の理由のまま
        for error in ["failed (exit 1)", "failed (exit signal)", "exit 2: failed to start command: Permission denied", "exit 2: usage"] {
            let (mut survey, _) = start(&["a"]);
            assert_eq!(answer(&mut survey, &list_panes("a"), Err(error.into())), Answer::Done(Err(format!("zellij list-panes in a: {error}"))), "{error}");
        }
    }

    #[test]
    fn when_the_first_stage_runs_out_of_time_the_sessions_that_answered_go_on_and_the_others_are_given_up() {
        let (mut survey, _) = start(&["a", "b"]);
        answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude")])));
        let expired = survey.expire(20_000);
        assert_eq!(expired, Answer::Ask(vec![dump("a", 1)]));
        assert_eq!(survey.started_ms(), 20_000, "the second stage has its own limit");
        // 締めたセッションの遅れた答えは、1 段目が終わっているので取り込まない
        assert_eq!(answer(&mut survey, &list_panes("b"), Ok(panes_json(&[(9, 1, "claude")]))), Answer::Waiting);
        let Answer::Done(Ok(found)) = answer(&mut survey, &dump("a", 1), Ok(IDLE.into())) else { panic!("done") };
        assert_eq!(found.len(), 1);
    }

    #[test]
    fn when_nothing_answers_in_time_the_survey_fails_naming_the_first_session() {
        let (mut survey, _) = start(&["a", "b"]);
        assert_eq!(survey.expire(20_000), Answer::Done(Err("zellij list-panes in a: timed out".into())));
    }

    #[test]
    fn when_the_second_stage_runs_out_of_time_the_screens_that_were_read_make_the_list() {
        let (mut survey, _) = start(&["a"]);
        answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude"), (2, 1, "claude"), (3, 1, "claude")])));
        answer(&mut survey, &dump("a", 2), Ok(IDLE.into()));
        let Answer::Done(Ok(found)) = survey.expire(20_000) else { panic!("done") };
        assert_eq!(found.iter().map(|o| o.pane_id).collect::<Vec<_>>(), [2]);
        assert!(survey.outstanding().is_empty());
    }

    #[test]
    fn a_second_answer_to_the_same_question_changes_nothing() {
        let (mut survey, _) = start(&["a", "b"]);
        answer(&mut survey, &list_panes("a"), Ok(panes_json(&[(1, 1, "claude")])));
        assert_eq!(answer(&mut survey, &list_panes("a"), Err("exit 1: again".into())), Answer::Waiting);
        assert_eq!(survey.outstanding(), [list_panes("b")]);
        let asked = answer(&mut survey, &list_panes("b"), Ok("[]".into()));
        assert_eq!(asked, Answer::Ask(vec![dump("a", 1)]), "the first answer of a still counts");
    }
}
